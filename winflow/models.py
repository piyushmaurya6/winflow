"""
Offline model manager for WinFlow (faster-whisper + NVIDIA Parakeet TDT ONNX INT8).
Handles canonical cache-dir resolution, accurate disk-usage reporting,
background Hugging Face downloads with live progress, and safe deletion
with daemon unload notification so CTranslate2 / ONNX Runtime release handles first.
"""

from __future__ import annotations

import logging
import shutil
import threading
import time
from pathlib import Path
from typing import Any, Callable

from .config import MODELS_DIR

log = logging.getLogger("winflow.models")

_WHISPER_ALLOW_PATTERNS = [
    "config.json",
    "preprocessor_config.json",
    "model.bin",
    "tokenizer.json",
    "vocabulary.*",
]

_PARAKEET_ALLOW_PATTERNS = [
    "config.json",
    "vocab.txt",
    "nemo128.onnx",
    "encoder-model.int8.onnx",
    "decoder_joint-model.int8.onnx",
]

OFFLINE_MODEL_SPECS: dict[str, dict[str, Any]] = {
    "tiny": {
        "label": "Tiny",
        "engine": "whisper",
        "repo_id": "Systran/faster-whisper-tiny",
        "cache_dir_name": "models--Systran--faster-whisper-tiny",
        "approx_mb": 75,
        "approx_bytes": 78_200_000,
        "allow_patterns": _WHISPER_ALLOW_PATTERNS,
        "required_files": ("model.bin",),
    },
    "base": {
        "label": "Base",
        "engine": "whisper",
        "repo_id": "Systran/faster-whisper-base",
        "cache_dir_name": "models--Systran--faster-whisper-base",
        "approx_mb": 141,
        "approx_bytes": 147_900_000,
        "allow_patterns": _WHISPER_ALLOW_PATTERNS,
        "required_files": ("model.bin",),
    },
    "small": {
        "label": "Small",
        "engine": "whisper",
        "repo_id": "Systran/faster-whisper-small",
        "cache_dir_name": "models--Systran--faster-whisper-small",
        "approx_mb": 464,
        "approx_bytes": 486_200_000,
        "allow_patterns": _WHISPER_ALLOW_PATTERNS,
        "required_files": ("model.bin",),
    },
    "distil-large-v3": {
        "label": "Large",
        "engine": "whisper",
        "repo_id": "Systran/faster-distil-whisper-large-v3",
        "cache_dir_name": "models--Systran--faster-distil-whisper-large-v3",
        "approx_mb": 1446,
        "approx_bytes": 1_516_500_000,
        "allow_patterns": _WHISPER_ALLOW_PATTERNS,
        "required_files": ("model.bin",),
    },
    "parakeet-tdt-0.6b-v3": {
        "label": "Parakeet TDT v3",
        "engine": "parakeet",
        "repo_id": "istupakov/parakeet-tdt-0.6b-v3-onnx",
        "cache_dir_name": "models--istupakov--parakeet-tdt-0.6b-v3-onnx",
        "approx_mb": 630,
        "approx_bytes": 660_000_000,
        "allow_patterns": _PARAKEET_ALLOW_PATTERNS,
        "required_files": (
            "encoder-model.int8.onnx",
            "decoder_joint-model.int8.onnx",
            "vocab.txt",
        ),
    },
}

OFFLINE_MODEL_ORDER: tuple[str, ...] = (
    "tiny",
    "base",
    "small",
    "distil-large-v3",
    "parakeet-tdt-0.6b-v3",
)


def get_model_cache_dir(model_id: str, models_dir: Path = MODELS_DIR) -> Path:
    """Return the exact Hugging Face cache folder for a WinFlow model ID."""
    spec = OFFLINE_MODEL_SPECS.get(model_id)
    if spec is not None:
        return models_dir / spec["cache_dir_name"]
    return models_dir / f"models--Systran--faster-whisper-{model_id}"


def get_model_lock_dir(model_id: str, models_dir: Path = MODELS_DIR) -> Path:
    """Return the Hugging Face `.locks` folder matching a WinFlow model ID."""
    spec = OFFLINE_MODEL_SPECS.get(model_id)
    name = spec["cache_dir_name"] if spec is not None else f"models--Systran--faster-whisper-{model_id}"
    return models_dir / ".locks" / name


def get_model_snapshot_dir(model_id: str, models_dir: Path = MODELS_DIR) -> Path | None:
    """Return the local snapshot folder containing every required file for `model_id`, or None."""
    cache_dir = get_model_cache_dir(model_id, models_dir)
    if not cache_dir.exists():
        return None
    spec = OFFLINE_MODEL_SPECS.get(model_id)
    req_files: tuple[str, ...] = tuple(spec.get("required_files", ("model.bin",))) if spec else ("model.bin",)

    def _has_all(directory: Path) -> bool:
        try:
            return all((directory / name).exists() for name in req_files)
        except OSError:
            return False

    snapshots_root = cache_dir / "snapshots"
    if snapshots_root.exists():
        try:
            candidates = sorted(
                (p for p in snapshots_root.iterdir() if p.is_dir()),
                key=lambda p: p.stat().st_mtime,
                reverse=True,
            )
            for cand in candidates:
                if _has_all(cand):
                    return cand
        except OSError:
            pass

    if _has_all(cache_dir):
        return cache_dir

    try:
        for match in cache_dir.rglob(req_files[0]):
            parent = match.parent
            if _has_all(parent):
                return parent
    except OSError:
        pass
    return None


def is_model_downloaded(model_id: str, models_dir: Path = MODELS_DIR) -> bool:
    """True only when the model cache exists and contains every required file."""
    return get_model_snapshot_dir(model_id, models_dir) is not None


def get_dir_size_bytes(path: Path) -> int:
    """Recursively compute total file bytes under `path`, ignoring inaccessible entries."""
    if not path.exists():
        return 0
    total = 0
    try:
        for item in path.rglob("*"):
            try:
                if item.is_file():
                    total += item.stat().st_size
            except OSError:
                pass
    except OSError:
        pass
    return total


def format_bytes(num_bytes: int) -> str:
    """Format byte counts cleanly for UI storage badges."""
    if num_bytes <= 0:
        return "0 MB"
    mb = num_bytes / (1024.0 * 1024.0)
    if mb >= 1000.0:
        return f"{num_bytes / (1024.0 ** 3):.2f} GB"
    if mb >= 100.0:
        return f"{mb:.0f} MB"
    return f"{mb:.1f} MB"


def _format_approx_mb(approx_mb: int) -> str:
    if approx_mb >= 1000:
        return f"~{approx_mb / 1024.0:.1f} GB"
    return f"~{approx_mb} MB"


def _remove_dir_with_retries(target: Path, attempts: int = 8, delay_s: float = 0.15) -> bool:
    if not target.exists():
        return True
    last_err: Exception | None = None
    for idx in range(attempts):
        try:
            shutil.rmtree(target)
            return True
        except (PermissionError, OSError) as exc:
            last_err = exc
            if idx < attempts - 1:
                time.sleep(delay_s)
    if last_err is not None:
        log.warning("Failed deleting %s after %d attempts: %s", target, attempts, last_err)
    return not target.exists()


class OfflineModelManager:
    """Thread-safe download, inspection, and deletion manager for offline Whisper models."""

    def __init__(
        self,
        models_dir: Path = MODELS_DIR,
        on_unload_requested: Callable[[], None] | None = None,
    ) -> None:
        self.models_dir = models_dir
        self.on_unload_requested = on_unload_requested
        self._lock = threading.RLock()
        self._downloads: dict[str, dict[str, Any]] = {
            mid: {"active": False, "progress": 0, "error": ""} for mid in OFFLINE_MODEL_ORDER
        }

    def _get_dl_state(self, model_id: str) -> dict[str, Any]:
        with self._lock:
            st = self._downloads.get(model_id)
            if st is None:
                return {"active": False, "progress": 0, "error": ""}
            return dict(st)

    def _set_dl_state(
        self,
        model_id: str,
        *,
        active: bool | None = None,
        progress: int | None = None,
        error: str | None = None,
    ) -> None:
        with self._lock:
            st = self._downloads.setdefault(model_id, {"active": False, "progress": 0, "error": ""})
            if active is not None:
                st["active"] = active
            if progress is not None:
                st["progress"] = max(0, min(100, int(progress)))
            if error is not None:
                st["error"] = error

    def get_models_snapshot(self, active_model_id: str = "") -> dict[str, Any]:
        """Return live disk sizes, download states, and aggregate storage summary."""
        models_out: list[dict[str, Any]] = []
        total_bytes = 0
        downloaded_count = 0

        for mid in OFFLINE_MODEL_ORDER:
            spec = OFFLINE_MODEL_SPECS[mid]
            cache_dir = get_model_cache_dir(mid, self.models_dir)
            downloaded = is_model_downloaded(mid, self.models_dir)
            size_bytes = get_dir_size_bytes(cache_dir)
            dl_state = self._get_dl_state(mid)

            total_bytes += size_bytes
            if downloaded:
                downloaded_count += 1

            size_label = format_bytes(size_bytes) if size_bytes > 0 else _format_approx_mb(spec["approx_mb"])
            models_out.append(
                {
                    "id": mid,
                    "label": spec["label"],
                    "downloaded": downloaded,
                    "size_bytes": size_bytes,
                    "size_label": size_label,
                    "has_files": size_bytes > 0 or cache_dir.exists(),
                    "active": mid == active_model_id,
                    "downloading": bool(dl_state["active"]),
                    "progress": int(dl_state["progress"]),
                    "error": str(dl_state["error"]),
                }
            )

        return {
            "models": models_out,
            "total_bytes": total_bytes,
            "total_label": format_bytes(total_bytes),
            "downloaded_count": downloaded_count,
        }

    def start_download(self, model_id: str) -> dict[str, Any]:
        """Kick off a non-blocking Hugging Face download for `model_id`."""
        spec = OFFLINE_MODEL_SPECS.get(model_id)
        if spec is None:
            return {"ok": False, "message": "Unknown model"}

        with self._lock:
            st = self._downloads.setdefault(model_id, {"active": False, "progress": 0, "error": ""})
            if st["active"]:
                return {"ok": True, "message": "Downloading"}
            if is_model_downloaded(model_id, self.models_dir):
                st["progress"] = 100
                st["error"] = ""
                return {"ok": True, "message": "Already downloaded"}
            st["active"] = True
            st["progress"] = 2
            st["error"] = ""

        worker = threading.Thread(
            target=self._download_worker,
            args=(model_id, spec),
            name=f"WinFlow-DL-{model_id}",
            daemon=True,
        )
        worker.start()
        return {"ok": True, "message": "Downloading"}

    def _download_worker(self, model_id: str, spec: dict[str, Any]) -> None:
        cache_dir = get_model_cache_dir(model_id, self.models_dir)
        approx_bytes = max(1, int(spec["approx_bytes"]))
        done_evt = threading.Event()

        def _watch_progress() -> None:
            while not done_evt.wait(0.25):
                cur = get_dir_size_bytes(cache_dir)
                pct = int(round((cur / approx_bytes) * 100))
                pct = max(3, min(97, pct))
                self._set_dl_state(model_id, progress=pct)

        watcher = threading.Thread(
            target=_watch_progress,
            name=f"WinFlow-DLWatch-{model_id}",
            daemon=True,
        )
        watcher.start()

        try:
            from huggingface_hub import snapshot_download

            self.models_dir.mkdir(parents=True, exist_ok=True)
            snapshot_download(
                repo_id=spec["repo_id"],
                cache_dir=str(self.models_dir),
                allow_patterns=spec.get("allow_patterns", _WHISPER_ALLOW_PATTERNS),
            )
            if spec.get("engine") == "parakeet":
                snap_dir = get_model_snapshot_dir(model_id, self.models_dir)
                if snap_dir is not None:
                    from .gpu import patch_onnx_for_directml

                    patch_onnx_for_directml(snap_dir)
            self._set_dl_state(model_id, active=False, progress=100, error="")
            log.info("Downloaded offline model %s (%s)", model_id, spec["repo_id"])
        except Exception as exc:
            log.warning("Failed downloading offline model %s: %s", model_id, exc)
            self._set_dl_state(model_id, active=False, progress=0, error="Download failed")
        finally:
            done_evt.set()

    def _request_unload(self) -> None:
        if self.on_unload_requested is not None:
            try:
                self.on_unload_requested()
            except Exception:
                pass
            time.sleep(0.18)

    def _delete_single_unlocked(self, model_id: str) -> tuple[bool, int]:
        cache_dir = get_model_cache_dir(model_id, self.models_dir)
        lock_dir = get_model_lock_dir(model_id, self.models_dir)
        before = get_dir_size_bytes(cache_dir)

        ok_cache = _remove_dir_with_retries(cache_dir, attempts=8, delay_s=0.15)
        ok_lock = _remove_dir_with_retries(lock_dir, attempts=4, delay_s=0.10)

        after = get_dir_size_bytes(cache_dir)
        freed = max(0, before - after)
        if ok_cache and ok_lock:
            self._set_dl_state(model_id, active=False, progress=0, error="")
            return True, freed
        return False, freed

    def delete_model(self, model_id: str) -> dict[str, Any]:
        """Safely unload and remove a single offline model from disk."""
        if model_id not in OFFLINE_MODEL_SPECS:
            return {"ok": False, "message": "Unknown model", "freed_bytes": 0, "freed_label": "0 MB"}

        if self._get_dl_state(model_id)["active"]:
            return {
                "ok": False,
                "message": "Download in progress",
                "freed_bytes": 0,
                "freed_label": "0 MB",
            }

        self._request_unload()
        with self._lock:
            ok, freed = self._delete_single_unlocked(model_id)

        if not ok:
            return {
                "ok": False,
                "message": "Files in use — try again",
                "freed_bytes": freed,
                "freed_label": format_bytes(freed),
            }
        log.info("Deleted offline model %s (freed %s)", model_id, format_bytes(freed))
        return {
            "ok": True,
            "freed_bytes": freed,
            "freed_label": format_bytes(freed),
        }

    def delete_all_models(self) -> dict[str, Any]:
        """Safely unload and delete every cached offline model not currently downloading."""
        self._request_unload()
        total_freed = 0
        any_failed = False

        with self._lock:
            for mid in OFFLINE_MODEL_ORDER:
                if self._downloads.get(mid, {}).get("active"):
                    continue
                cache_dir = get_model_cache_dir(mid, self.models_dir)
                lock_dir = get_model_lock_dir(mid, self.models_dir)
                if cache_dir.exists() or lock_dir.exists():
                    ok, freed = self._delete_single_unlocked(mid)
                    total_freed += freed
                    if not ok:
                        any_failed = True

        if any_failed:
            return {
                "ok": False,
                "message": "Some files in use",
                "freed_bytes": total_freed,
                "freed_label": format_bytes(total_freed),
            }
        log.info("Deleted all offline models (freed %s)", format_bytes(total_freed))
        return {
            "ok": True,
            "freed_bytes": total_freed,
            "freed_label": format_bytes(total_freed),
        }
