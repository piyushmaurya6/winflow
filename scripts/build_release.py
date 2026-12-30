"""
Builds 100% native standalone Rust WinFlow.exe (x64, PerMonitorV2 DPI manifest, Windows 11 Mica + Wry WebView2,
lazy-loaded onnxruntime.dll) and WinFlow-Setup.exe (native C# x64 installer licensed by Piyush Maurya).
"""

from __future__ import annotations

import os
import shutil
import subprocess
import urllib.request
import zipfile
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parent.parent
RUST_DIR = PROJECT_ROOT / "rust"
BUILD_DIR = PROJECT_ROOT / "build"
DIST_DIR = PROJECT_ROOT / "dist"
RELEASE_DIR = PROJECT_ROOT / "release_artifacts"
CSC_EXE = Path(r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe")
ORT_WIN_X64_ZIP_URL = (
    "https://github.com/microsoft/onnxruntime/releases/download/v1.22.0/onnxruntime-win-x64-1.22.0.zip"
)


def _augmented_env() -> dict[str, str]:
    env = os.environ.copy()
    home = Path.home()
    extra_bins = [
        home / ".cargo" / "bin",
        home / ".w64devkit" / "w64devkit" / "bin",
    ]
    prepend = [str(p) for p in extra_bins if p.exists()]
    if prepend:
        env["PATH"] = os.pathsep.join(prepend + [env.get("PATH", "")])
    return env


def _find_webview2_loader_dll(release_target_dir: Path) -> Path:
    candidates = sorted(
        (release_target_dir / "build").rglob("x64/WebView2Loader.dll"),
        key=lambda p: p.stat().st_mtime,
        reverse=True,
    )
    if not candidates:
        raise RuntimeError("WebView2Loader.dll (x64) not found under rust/target/release/build/**/x64/WebView2Loader.dll")
    return candidates[0]


def _resolve_onnxruntime_dll() -> Path:
    env_override = os.environ.get("ORT_DYLIB_PATH")
    if env_override and Path(env_override).is_file():
        return Path(env_override)

    venv_dll = PROJECT_ROOT / ".venv" / "Lib" / "site-packages" / "onnxruntime" / "capi" / "onnxruntime.dll"
    if venv_dll.is_file():
        return venv_dll

    cached_dll = PROJECT_ROOT / "assets" / "onnxruntime" / "onnxruntime.dll"
    if cached_dll.is_file():
        return cached_dll

    print("      Downloading official Microsoft onnxruntime-win-x64 DLL...")
    cached_dll.parent.mkdir(parents=True, exist_ok=True)
    zip_tmp = cached_dll.parent / "ort.zip"
    urllib.request.urlretrieve(ORT_WIN_X64_ZIP_URL, zip_tmp)
    try:
        with zipfile.ZipFile(zip_tmp, "r") as zf:
            for member in zf.namelist():
                if member.endswith("/lib/onnxruntime.dll"):
                    with zf.open(member) as src, cached_dll.open("wb") as dst:
                        shutil.copyfileobj(src, dst)
                    break
    finally:
        zip_tmp.unlink(missing_ok=True)

    if not cached_dll.is_file():
        raise RuntimeError("Failed to locate or download onnxruntime.dll")
    return cached_dll


def main() -> None:
    if not CSC_EXE.exists():
        raise RuntimeError(f"64-bit C# compiler not found at {CSC_EXE}")

    for d in (BUILD_DIR, DIST_DIR, RELEASE_DIR):
        if d.exists():
            shutil.rmtree(d)
        d.mkdir(parents=True, exist_ok=True)

    ico_path = PROJECT_ROOT / "assets" / "winflow.ico"
    env = _augmented_env()

    print("[1/5] Building native Rust WinFlow.exe (cargo build --release)...")
    subprocess.run(
        ["cargo", "build", "--release", "--manifest-path", str(RUST_DIR / "Cargo.toml")],
        cwd=str(PROJECT_ROOT),
        env=env,
        check=True,
    )

    rust_release_dir = RUST_DIR / "target" / "release"
    built_exe = rust_release_dir / "WinFlow.exe"
    assert built_exe.is_file(), f"Native Rust WinFlow.exe missing at {built_exe}!"

    wv2_dll = _find_webview2_loader_dll(rust_release_dir)
    ort_dll = _resolve_onnxruntime_dll()

    app_dist = DIST_DIR / "WinFlow"
    app_dist.mkdir(parents=True, exist_ok=True)
    shutil.copy2(built_exe, app_dist / "WinFlow.exe")
    shutil.copy2(wv2_dll, app_dist / "WebView2Loader.dll")
    shutil.copy2(ort_dll, app_dist / "onnxruntime.dll")

    top_assets = app_dist / "assets"
    top_assets.mkdir(exist_ok=True)
    shutil.copy2(ico_path, top_assets / "winflow.ico")
    shutil.copy2(PROJECT_ROOT / "LICENSE", app_dist / "LICENSE.txt")

    # Normalize timestamps (Cargo registry files like WebView2Loader.dll use epoch 1970 mtime)
    for p in app_dist.rglob("*"):
        if p.is_file():
            os.utime(p, None)

    print(
        f"      WinFlow.exe: {(app_dist / 'WinFlow.exe').stat().st_size / (1024 * 1024):.2f} MB | "
        f"WebView2Loader.dll: {(app_dist / 'WebView2Loader.dll').stat().st_size / 1024:.1f} KB | "
        f"onnxruntime.dll: {(app_dist / 'onnxruntime.dll').stat().st_size / (1024 * 1024):.2f} MB"
    )

    for forbidden in (
        list(app_dist.rglob("config.json"))
        + list(app_dist.rglob("*.log"))
        + list(app_dist.rglob("*.bat"))
        + list(app_dist.rglob("*.vbs"))
    ):
        raise RuntimeError(f"Forbidden file inside bundle: {forbidden}")

    print("[2/5] Compiling native 64-bit Uninstall-WinFlow.exe...")
    uninstall_exe = app_dist / "Uninstall-WinFlow.exe"
    subprocess.run(
        [
            str(CSC_EXE),
            "/nologo",
            "/optimize+",
            "/target:winexe",
            "/platform:x64",
            f"/win32icon:{ico_path}",
            f"/out:{uninstall_exe}",
            "/r:System.dll",
            "/r:System.Drawing.dll",
            "/r:System.Windows.Forms.dll",
            str(PROJECT_ROOT / "installer" / "WinFlowUninstall.cs"),
        ],
        cwd=str(PROJECT_ROOT),
        check=True,
    )
    assert uninstall_exe.exists(), "Uninstall-WinFlow.exe failed to build!"

    print("[3/5] Compressing embedded installer payload...")
    payload_zip = BUILD_DIR / "payload.zip"
    all_files = sorted(p for p in app_dist.rglob("*") if p.is_file())
    with zipfile.ZipFile(payload_zip, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for file_path in all_files:
            arcname = file_path.relative_to(app_dist).as_posix()
            zf.write(file_path, arcname)
    print(f"      Payload size: {payload_zip.stat().st_size / (1024 * 1024):.2f} MB ({len(all_files)} files)")

    print("[4/5] Compiling standalone WinFlow-Setup.exe (Licensed by Piyush Maurya)...")
    setup_exe = RELEASE_DIR / "WinFlow-Setup.exe"
    subprocess.run(
        [
            str(CSC_EXE),
            "/nologo",
            "/optimize+",
            "/target:winexe",
            "/platform:x64",
            f"/win32icon:{ico_path}",
            f"/out:{setup_exe}",
            "/r:System.dll",
            "/r:System.Drawing.dll",
            "/r:System.Windows.Forms.dll",
            "/r:System.IO.Compression.dll",
            "/r:System.IO.Compression.FileSystem.dll",
            f"/resource:{payload_zip},WinFlowPayload.zip",
            str(PROJECT_ROOT / "installer" / "WinFlowSetup.cs"),
        ],
        cwd=str(PROJECT_ROOT),
        check=True,
    )
    assert setup_exe.exists(), "WinFlow-Setup.exe failed to build!"
    print(f"      WinFlow-Setup.exe size: {setup_exe.stat().st_size / (1024 * 1024):.2f} MB")

    print("[5/5] Creating WinFlow-Portable-x64.zip...")
    portable_zip = RELEASE_DIR / "WinFlow-Portable-x64.zip"
    with zipfile.ZipFile(portable_zip, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for file_path in all_files:
            arcname = f"WinFlow/{file_path.relative_to(app_dist).as_posix()}"
            zf.write(file_path, arcname)
    print(f"      WinFlow-Portable-x64.zip size: {portable_zip.stat().st_size / (1024 * 1024):.2f} MB")
    print("BUILD COMPLETE!")


if __name__ == "__main__":
    main()
