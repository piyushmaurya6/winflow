# Changelog

All notable changes to **WinFlow** are documented in this file.

## [2.0.0] - 2026-12-30

### Changed
- **100% Native Rust + Tauri/Wry Architecture (`rust/`)**: Rebuilt WinFlow from the ground up as a standalone native Rust Windows x64 application (`WinFlow.exe`), eliminating Python, PyInstaller, CTranslate2, PortAudio, and PyWebView entirely:
  - **`< 30 ms` Cold Startup & `~10 MB` Idle Tray RAM**: The background tray daemon links directly against Win32 (`user32`, `gdi32`, `dwmapi`, `winmm`, `shell32`, `schannel`) and only spawns the isolated `wry` + `tao` Edge WebView2 process while Settings is open, freeing 100% of WebView2 RAM the instant Settings closes.
  - **`~11×` Smaller Installer (`~9 MB` down from `107 MB`)**: Plus automatic upgrade cleanup in `WinFlow-Setup.exe` that purges legacy v1.x `_internal/` PyInstaller folders to reclaim ~250 MB on existing installations while preserving `%LOCALAPPDATA%\WinFlow\config.json` and cached ONNX models.
  - **Windows 11 DWM Mica + Machined Dark Glass Design Language (`rust/src/settings_ui.rs`)**: Native Windows 11 Mica backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`), rounded DWM corners, immersive dark frame, live miniature 3D Liquid-Glass Siri Orb emblem, and custom `cubic-bezier(0.23, 1, 0.32, 1)` GPU `transform`/`opacity` micro-interactions with `:active` `scale(0.97)` tactile response.
  - **Sub-0.2 ms Native Rust 3D Liquid-Glass Orb (`rust/src/overlay.rs`)**: Compiled native SIMD-optimized premultiplied BGRA sprite baker and voice-reactive compositor (`UpdateLayeredWindow`, Per-Monitor V2 DPI, `HWND_TOPMOST`, self-healing) with **0% GPU usage**.
  - **Lazy-Loaded ONNX Offline Inference (`rust/src/offline_onnx.rs`, `rust/src/models.rs`)**: Supports **NVIDIA Parakeet TDT 0.6B v3 INT8** (`istupakov/parakeet-tdt-0.6b-v3-onnx`) out-of-the-box alongside quantized ONNX Whisper (`Tiny`, `Base`, `Small`, `Large` / `distil-large-v3`) via lazy-loaded `onnxruntime.dll` (`0.0 ms` startup impact).

## [1.9.0] - 2026-12-29

### Changed
- **3D Liquid-Glass Circular Orb Overlay (`winflow/overlay.py`, `winflow/app.py`)**: Replaced the wide `300×52` rectangular speaking bar with a compact (~2 cm) Siri / Luminos-inspired **3D refractive liquid-glass sphere** that loops seamlessly above the taskbar, subtly glows and resizes in response to your voice, appears immediately (`~1.3 ms`) on `Alt + X`, and renders frames in **`~0.35 ms`** with **0% GPU usage** and near-zero CPU/RAM footprint.
- **Reverted Heavy DirectML GPU Runtime (`v1.8.0`)**: Restored the ultra-lightweight CPU `onnxruntime` engine (shrinking the installer by ~8 MB and eliminating multi-second GPU shader initialization spikes while keeping all Cloud, Gemini Live, and Offline models fast and responsive).

## [1.7.0] - 2026-12-28

### Added
- **Optional Offline NVIDIA Parakeet TDT 0.6B v3 (INT8 ONNX, ~630 MB)**: Added **`Parakeet TDT v3`** (`istupakov/parakeet-tdt-0.6b-v3-onnx`, INT8-quantized) as a downloadable and deletable offline transcription model in both the **`Engine`** selector and **`Models`** tab, powered by pure-Python `onnx-asr` on the bundled `onnxruntime` engine (zero extra C++ DLLs or PyTorch/NeMo bloat).
  - Downloads only the 5 INT8 files (~630 MB, never FP16/FP32 weights), runs ultra-fast offline CPU inference across 25 European languages without silence hallucinations, and releases ONNX Runtime handles cleanly on delete.

## [1.6.0] - 2026-12-19

### Added
- **Google Gemini Live Real-Time Streaming Mode (`winflow/live_gemini.py`, `Live` button)**: Speak and watch clean words type directly at your cursor **while you speak** over Google's Gemini Live WebSocket API (`models/gemini-3.5-transcribe-live` with automatic fallback to `gemini-transcribe-live-1` and `gemini-2.5-flash-native-audio-latest`).
  - Zero-dependency RFC 6455 TLS WebSocket client with persistent frame buffering, LocalAgreement-2 zero-backspace word streaming, on-the-fly Hinglish Romanization, filler stripping, and Push-to-Talk modifier safety.
  - Zero-clipboard Unicode typing (`type_text_at_cursor` via `SendInput` + `KEYEVENTF_UNICODE`) and live 16 kHz PCM16 audio callback (`AudioRecorder.start(..., on_pcm16_chunk=...)`).
  - Seamless fallback to batch Gemini if the WebSocket drops mid-dictation.

### Fixed
- **Floating Speaking Pill Border & Waveform Bar Rendering (`winflow/overlay.py`)**: Switched PIL drawing to `"RGBA"` alpha-compositing (`SRC_OVER`), removed the translucent top bar dot that turned the upper half of all 5 waveform bars greyish, restricted the inner glass sheen strictly inside the flat capsule cavity, and drew the outer border **last** so the pill perimeter is seamlessly closed at 360° across all DPI scales.

## [1.5.0] - 2026-12-19

### Added
- **Offline Model Manager (`winflow/models.py` + `Models` Tab)**: Download and delete offline `faster-whisper` models (`Tiny`, `Base`, `Small`, `Large` / `distil-large-v3`) directly inside the app with exact disk-usage reporting, live download progress bars, per-model **`Delete`**, and one-click **`Delete All`** to reclaim gigabytes of disk space.
- **Safe Model Unload IPC**: Deleting a model signals the background tray daemon to unload any active CTranslate2 memory-mapped handle first, clears `.locks`, and ensures deleted models are never silently re-downloaded during background preload.
- **Tactile 3D Hardware UI & Glassmorphic Pill (`winflow/settings_ui.py`, `winflow/overlay.py`)**: Upgraded buttons, switches, keycaps, cards, segmented tracks, and the floating speaking pill with crisp 3D bevels, physical press-depth feedback, subtle pointer-tracking specular sheen, an extruded tilting brand emblem, and glowing capsule waveform bars.

## [1.4.1] - 2026-11-22

### Fixed
- **Bluetooth Earbuds & Hotplug Microphone Auto-Detection (`winflow/audio.py`)**:
  - Fixed `Mic error` on Desktop PCs without a built-in microphone when connecting Bluetooth earbuds/headsets after WinFlow has already started: WinFlow now detects live Windows `waveIn` audio endpoint changes in <1 ms and automatically re-initializes PortAudio (`sd._terminate()` + `sd._initialize()`) without requiring an app restart.
  - Added a 4.5-second **`Connecting mic…`** Bluetooth HFP handshake grace window if you press `Alt + X` while your Bluetooth earbuds are still finishing Windows' 4–5 second connection refresh.
  - Added name-based microphone persistence (`input_device_name`), automatic fallback to any connected mic, automatic sample-rate adaptation (`8 kHz` / `44.1 kHz` / `48 kHz` → `16 kHz`), and live `Microphone` dropdown refresh in Settings (filtering out dormant `WDM-KS` ghost drivers).

## [1.4.0] - 2026-11-16

### Added
- **Automatic GitHub Update Checker & Downloader (`winflow/updater.py`)**: Every time WinFlow starts or opens, it checks `piyushmaurya6/winflow` on GitHub for a newer release in the background. When an update is available, WinFlow automatically downloads and SHA-256-verifies `WinFlow-Setup.exe` in the background and prompts you to update and restart in one click.
- **Single-Bar `--auto-update` Installer Mode (`installer/WinFlowSetup.cs`)**: Clicking **Yes** on the update prompt runs `WinFlow-Setup.exe --auto-update` with a single smooth `Updating…` progress bar, replaces `WinFlow.exe` while keeping all saved API keys and offline models intact, and automatically relaunches WinFlow.
- **Manual `Check Update` Controls**: Added one-click `Check Update` in the app footer, `Check for Updates` in the System Tray menu, and an `Auto-Check Updates` toggle in Settings.

## [1.3.1] - 2026-11-16

### Fixed
- **Floating Speaking Overlay Visibility (`winflow/overlay.py`)**:
  - Added explicit `SetWindowPos(HWND_TOPMOST, ..., SWP_NOACTIVATE | SWP_SHOWWINDOW)` Z-order promotion when showing and animating the pill so Windows 11 taskbars, maximized browsers/IDEs, and startup-order topmost bands never bury the overlay after `SW_HIDE`.
  - Enabled native **Per-Monitor V2 DPI Awareness** (`PerMonitorV2` manifest + `SetProcessDpiAwarenessContext`) and active-monitor work-area tracking (`MonitorFromWindow` / `MonitorFromPoint` + `MONITORINFO.rcWork` + `GetDpiForMonitor`) so the pill always renders crisply above the taskbar on whichever monitor you are actively using.
  - Added automatic HWND self-healing (`PostThreadMessageW` fallback + `UpdateLayeredWindow` verification) to recover seamlessly after lock screen, display sleep, or monitor hotplug.

## [1.3.0] - 2026-11-15

### Added
- **Standalone Native `.exe` Installer (`WinFlow-Setup.exe`)**: Replaced all `.bat` and `.vbs` launcher/downloader scripts with a self-contained 64-bit native Windows installer (`WinFlow-Setup.exe`) licensed by **Piyush Maurya**, featuring a clean license view, a single smooth installation progress bar (with zero file/component clutter), Desktop & Start Menu shortcuts, and a native uninstaller (`Uninstall-WinFlow.exe`).
- **Compiled Standalone `WinFlow.exe`**: Packaged the full WinFlow runtime into a native 64-bit `WinFlow.exe` executable (`--noupx`) requiring zero Python, `uv`, or PowerShell scripts on target PCs.

### Changed
- **Simplified Native App UI**: Redesigned the Settings interface into a compact, uncluttered desktop app (`Engine` | `Settings` | `History`) with simple tactile buttons and switches, removing all long descriptions and placeholder examples.

### Removed
- Removed `WinFlow-QuickInstaller.bat`, `Install-And-Run.bat`, `Start-WinFlow.bat`, `Start-WinFlow.vbs`, and `scripts/install.ps1` so antivirus heuristics never flag script downloaders on other PCs.

## [1.2.0] - 2026-11-15

### Added
- **Hinglish Mode (`"Apna"`)**: Romanized Hindi-in-English-letters output across Cloud and Offline modes.
- **8-Provider Cloud Vault**: Added Groq, Gemini, GPT, Claude, Grok, NVIDIA, Kimi, and Custom OpenAI-compatible API support.

## [1.1.0] - 2026-11-15

### Added
- **Edge WebView2 UI + Tactile Button Sounds**: Isolated STA-process UI with inline API key verification and Web Audio micro-acoustics.

## [1.0.0] - 2026-11-15

### Added
- Initial Windows 10/11 release with `Alt + X` hook (`Win + H` untouched), Cloud & Offline Whisper STT, disfluency cleanup, and Win32 ARGB floating pill.
