"""
Pure Win32 DXGI hardware GPU detector and priority selector for WinFlow.
Strictly enforces: Dedicated GPU (dGPU) -> Integrated GPU (iGPU) -> CPU last resort.
Microsoft Basic Render Driver / software adapters are never treated as hardware GPUs.
"""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import logging
import os
import re
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

log = logging.getLogger("winflow.gpu")

_DXGI_ADAPTER_FLAG_SOFTWARE = 0x2
_VENDOR_MICROSOFT = 0x1414
_DEDICATED_VRAM_THRESHOLD_MB = 1024


class _LUID(ctypes.Structure):
    _fields_ = [("LowPart", wt.DWORD), ("HighPart", wt.LONG)]


class _DXGI_ADAPTER_DESC1(ctypes.Structure):
    _fields_ = [
        ("Description", wt.WCHAR * 128),
        ("VendorId", wt.UINT),
        ("DeviceId", wt.UINT),
        ("SubSysId", wt.UINT),
        ("Revision", wt.UINT),
        ("DedicatedVideoMemory", ctypes.c_size_t),
        ("DedicatedSystemMemory", ctypes.c_size_t),
        ("SharedSystemMemory", ctypes.c_size_t),
        ("AdapterLuid", _LUID),
        ("Flags", wt.UINT),
    ]


class _GUID(ctypes.Structure):
    _fields_ = [
        ("Data1", wt.DWORD),
        ("Data2", wt.WORD),
        ("Data3", wt.WORD),
        ("Data4", ctypes.c_ubyte * 8),
    ]


# IID_IDXGIFactory1 = {770aae78-f26f-4dba-a829-253c83d1b387}
_IID_IDXGIFACTORY1 = _GUID(
    0x770AAE78,
    0xF26F,
    0x4DBA,
    (ctypes.c_ubyte * 8)(0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87),
)


@dataclass(frozen=True)
class GpuAdapter:
    device_id: int
    name: str
    vendor_id: int
    dedicated_vram_mb: int
    shared_mem_mb: int
    tier: str  # "dedicated", "integrated", or "software"


def enumerate_dxgi_adapters() -> list[GpuAdapter]:
    """Enumerate DXGI adapters in exact DirectML `device_id` order (<2 ms, zero subprocesses)."""
    adapters: list[GpuAdapter] = []
    factory = ctypes.c_void_p()
    release_factory = None
    try:
        dxgi = ctypes.WinDLL("dxgi")
        dxgi.CreateDXGIFactory1.argtypes = [ctypes.POINTER(_GUID), ctypes.POINTER(ctypes.c_void_p)]
        dxgi.CreateDXGIFactory1.restype = ctypes.c_long

        hr = dxgi.CreateDXGIFactory1(ctypes.byref(_IID_IDXGIFACTORY1), ctypes.byref(factory))
        if hr != 0 or not factory.value:
            return adapters

        vtbl = ctypes.cast(factory.value, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
        enum_adapters1 = ctypes.WINFUNCTYPE(
            ctypes.c_long, ctypes.c_void_p, wt.UINT, ctypes.POINTER(ctypes.c_void_p)
        )(vtbl[12])
        release_factory = ctypes.WINFUNCTYPE(wt.ULONG, ctypes.c_void_p)(vtbl[2])

        idx = 0
        while idx < 32:
            adapter = ctypes.c_void_p()
            hr_a = enum_adapters1(factory, idx, ctypes.byref(adapter))
            if hr_a != 0 or not adapter.value:
                break
            a_vtbl = ctypes.cast(adapter.value, ctypes.POINTER(ctypes.POINTER(ctypes.c_void_p))).contents
            get_desc1 = ctypes.WINFUNCTYPE(
                ctypes.c_long, ctypes.c_void_p, ctypes.POINTER(_DXGI_ADAPTER_DESC1)
            )(a_vtbl[10])
            release_adapter = ctypes.WINFUNCTYPE(wt.ULONG, ctypes.c_void_p)(a_vtbl[2])
            try:
                desc = _DXGI_ADAPTER_DESC1()
                if get_desc1(adapter, ctypes.byref(desc)) == 0:
                    vram_mb = int(desc.DedicatedVideoMemory // (1024 * 1024))
                    shared_mb = int(desc.SharedSystemMemory // (1024 * 1024))
                    is_sw = bool(desc.Flags & _DXGI_ADAPTER_FLAG_SOFTWARE) or int(desc.VendorId) == _VENDOR_MICROSOFT
                    tier = (
                        "software"
                        if is_sw
                        else ("dedicated" if vram_mb >= _DEDICATED_VRAM_THRESHOLD_MB else "integrated")
                    )
                    adapters.append(
                        GpuAdapter(
                            device_id=idx,
                            name=(desc.Description or "").strip(),
                            vendor_id=int(desc.VendorId),
                            dedicated_vram_mb=vram_mb,
                            shared_mem_mb=shared_mb,
                            tier=tier,
                        )
                    )
            finally:
                release_adapter(adapter)
            idx += 1
    except Exception as exc:
        log.warning("DXGI GPU enumeration failed: %s", exc)
    finally:
        if release_factory is not None and factory.value:
            try:
                release_factory(factory)
            except Exception:
                pass
    return adapters


def get_ordered_hardware_gpus(adapters: list[GpuAdapter] | None = None) -> list[GpuAdapter]:
    """Return hardware GPUs ordered strictly: Dedicated first (highest VRAM), then Integrated."""
    source = enumerate_dxgi_adapters() if adapters is None else adapters
    hw = [a for a in source if a.tier in ("dedicated", "integrated")]
    return sorted(
        hw,
        key=lambda a: (
            0 if a.tier == "dedicated" else 1,
            -(a.dedicated_vram_mb if a.tier == "dedicated" else (a.dedicated_vram_mb + a.shared_mem_mb)),
            a.device_id,
        ),
    )


def select_priority_gpu(adapters: list[GpuAdapter] | None = None) -> GpuAdapter | None:
    """Return the highest-priority hardware GPU (dGPU -> iGPU), or None on CPU-only machines."""
    ordered = get_ordered_hardware_gpus(adapters)
    return ordered[0] if ordered else None


def short_gpu_name(name: str) -> str:
    """Compact GPU name for UI status badges (e.g. 'RTX 3050', 'Radeon', 'Iris Xe')."""
    s = (name or "").strip()
    if not s:
        return "GPU"
    for pat in (
        r"\bNVIDIA\s+GeForce\s+",
        r"\bNVIDIA\s+",
        r"\bAMD\s+",
        r"\bIntel\(R\)\s+",
        r"\bIntel\s+",
        r"\(TM\)",
        r"\(R\)",
        r"\s+Laptop\s+GPU\b",
        r"\s+Graphics\b",
        r"\s+Processor\b",
    ):
        s = re.sub(pat, " ", s, flags=re.IGNORECASE)
    s = re.sub(r"\s+", " ", s).strip()
    if not s:
        return "GPU"
    return s if len(s) <= 20 else s[:19].rstrip() + "…"


def is_dml_provider_available() -> bool:
    """Return True if ONNX Runtime has Windows DirectML (`DmlExecutionProvider`)."""
    try:
        import onnxruntime as ort

        return "DmlExecutionProvider" in ort.get_available_providers()
    except Exception:
        return False


def detect_cuda12_runtime() -> bool:
    """Verify CUDA 12 cuBLAS DLL is loadable AND CTranslate2 sees >=1 CUDA device."""
    candidate_dirs: list[Path] = []
    cuda_env = os.environ.get("CUDA_PATH", "").strip()
    if cuda_env:
        candidate_dirs.append(Path(cuda_env) / "bin")
    toolkit_root = Path(r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA")
    if toolkit_root.exists():
        try:
            for d in sorted(toolkit_root.glob("v12.*"), reverse=True):
                bin_dir = d / "bin"
                if bin_dir.exists():
                    candidate_dirs.append(bin_dir)
        except OSError:
            pass

    for bdir in candidate_dirs:
        if bdir.exists() and hasattr(os, "add_dll_directory"):
            try:
                os.add_dll_directory(str(bdir))
            except OSError:
                pass

    try:
        ctypes.WinDLL("cublas64_12.dll")
    except OSError:
        return False

    try:
        import ctranslate2

        return int(ctranslate2.get_cuda_device_count()) > 0
    except Exception:
        return False


def get_accelerator_summary(
    requested_device: str = "auto",
    adapters: list[GpuAdapter] | None = None,
) -> dict[str, Any]:
    """Return structured accelerator status for Settings UI badges."""
    ordered = get_ordered_hardware_gpus(adapters)
    dml_ok = is_dml_provider_available()
    cuda_ok = detect_cuda12_runtime()

    if requested_device == "cpu" or not ordered:
        return {
            "tier": "cpu",
            "badge": "CPU",
            "name": "CPU",
            "short_name": "CPU",
            "device_id": None,
            "dml_available": dml_ok,
            "cuda_available": cuda_ok,
            "gpus": [asdict(g) for g in ordered],
        }

    top = ordered[0]
    badge = "dGPU" if top.tier == "dedicated" else "iGPU"
    return {
        "tier": top.tier,
        "badge": badge,
        "name": top.name,
        "short_name": short_gpu_name(top.name),
        "device_id": top.device_id,
        "dml_available": dml_ok,
        "cuda_available": cuda_ok,
        "gpus": [asdict(g) for g in ordered],
    }


def patch_onnx_for_directml(model_dir: Path) -> int:
    """
    Byte-length-preserving protobuf patch for ONNX Runtime DirectML Issue #33720:
    flips Reshape AttributeProto(name="allowzero", i=1, type=INT) -> i=0 so
    DirectML runs Parakeet FastConformer on NVIDIA, AMD, and Intel GPUs without crashing.
    """
    marker = model_dir / ".dml_allowzero_patched"
    if marker.exists():
        return 0

    needle = b"\x0a\x09allowzero"
    total_patched = 0
    for onnx_file in sorted(model_dir.glob("*.onnx")):
        try:
            target = onnx_file.resolve()
            if not target.is_file():
                continue
            data = bytearray(target.read_bytes())
        except OSError:
            continue

        pos = 0
        file_patched = 0
        while True:
            idx = data.find(needle, pos)
            if idx == -1:
                break
            window = data[idx : idx + 24]
            i_pos = window.find(b"\x18\x01")
            t_pos = window.find(b"\xa0\x01\x02")
            if i_pos != -1 and t_pos != -1:
                data[idx + i_pos + 1] = 0x00
                file_patched += 1
            pos = idx + len(needle)

        if file_patched > 0:
            try:
                target.write_bytes(data)
                total_patched += file_patched
                log.info(
                    "Patched %d Reshape allowzero=1 -> 0 attribute(s) in %s for DirectML",
                    file_patched,
                    onnx_file.name,
                )
            except OSError as exc:
                log.warning("Could not write DirectML patch for %s: %s", onnx_file.name, exc)

    try:
        marker.write_text(str(total_patched), encoding="utf-8")
    except OSError:
        pass
    return total_patched
