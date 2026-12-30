# Contributing to WinFlow

Contributions of bug fixes, latency optimizations, and Windows 11 UI refinements are welcome.

## Development Setup (Native Rust)

```powershell
git clone https://github.com/piyushmaurya6/winflow.git
cd winflow
```

Requires Rust stable (`1.80+`) on Windows 10/11 x64 (`x86_64-pc-windows-msvc` or `x86_64-pc-windows-gnu`).

## Run, Test & Package

```powershell
# Run Win32 hook, 3D glass orb, Hinglish cleaner, Gemini Live, and updater unit tests
cargo test

# Launch Settings UI or tray daemon from source
cargo run --release -- --settings
cargo run --release

# Build standalone WinFlow.exe + WinFlow-Setup.exe (~9 MB) + WinFlow-Portable-x64.zip
powershell -ExecutionPolicy Bypass -File scripts\build_release.ps1
```

## Guidelines
- **Never commit secrets:** Keep API keys strictly inside local `%LOCALAPPDATA%\WinFlow\config.json` (excluded via `.gitignore`).
- **Win32 x64 safety:** Verify 64-bit `ULONG_PTR` / `LRESULT` / `WPARAM` / `LPARAM` widths (`size_of::<INPUT>() == 40` on x64).
- **Zero focus stealing & sub-millisecond overlay:** Overlay changes must preserve `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` and `< 1 ms` frame rendering.
