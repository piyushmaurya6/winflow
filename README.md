<div align="center">

<img src="docs/images/hero-banner.png" alt="WinFlow v2.0.0 — Native Rust AI Voice Dictation for Windows 10 & 11" width="100%" />

<br />

# WinFlow

**100% Native Rust AI voice dictation for Windows 10 & 11 — licensed by Piyush Maurya.**  
Press **`Alt + X`** in any app to speak and paste clean text in ~0.8s with **`< 30 ms`** cold startup and a **`~9 MB`** standalone installer, while keeping native Windows Voice Typing (**`Win + H`**) untouched.

<p>
  <a href="https://github.com/piyushmaurya6/winflow/releases/latest/download/WinFlow-Setup.exe"><img src="https://img.shields.io/badge/Download-WinFlow--Setup.exe-4F7CFF?style=for-the-badge&logo=windows" alt="Download WinFlow-Setup.exe" /></a>
  <a href="https://piyushmaurya6.github.io/winflow/"><img src="https://img.shields.io/badge/Website-Live%20Showcase-22C584?style=for-the-badge&logo=googlechrome&logoColor=white" alt="Live Website" /></a>
  <a href="https://github.com/piyushmaurya6/winflow/releases/latest"><img src="https://img.shields.io/github/v/release/piyushmaurya6/winflow?style=for-the-badge&label=Version&color=22C584" alt="Latest Release" /></a>
  <a href="https://github.com/piyushmaurya6/winflow/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/piyushmaurya6/winflow/ci.yml?branch=main&style=for-the-badge&label=Windows%20CI" alt="Windows CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Piyush%20Maurya%20(MIT)-F59E0B?style=for-the-badge" alt="License" /></a>
</p>

<p>
  <a href="https://piyushmaurya6.github.io/winflow/"><b>Live Showcase Site</b></a> •
  <a href="#-launch-video"><b>Launch Video</b></a> •
  <a href="#-download--install"><b>Download &amp; Install</b></a> •
  <a href="#-features"><b>Features</b></a> •
  <a href="#-screenshots"><b>Screenshots</b></a> •
  <a href="#-shortcuts"><b>Shortcuts</b></a> •
  <a href="#-supported-providers"><b>Providers</b></a>
</p>

</div>

---

## 🎬 Launch Video

<div align="center">
  <a href="https://piyushmaurya6.github.io/winflow/#film">
    <img src="docs/media/winflow-demo.gif" alt="WinFlow Launch Film Preview" width="92%" />
  </a>
  <p>
    <sub><b>Full Launch Film (1080p with Studio Audio):</b> <a href="https://piyushmaurya6.github.io/winflow/#film">Watch on Live Website</a> • <a href="https://github.com/piyushmaurya6/winflow/releases/latest/download/winflow-launch.mp4">Download MP4 (`winflow-launch.mp4`)</a></sub>
  </p>
</div>

---

## 📥 Download & Install

| Package | Platform | Direct Download |
| :--- | :--- | :--- |
| **`WinFlow-Setup.exe`** *(Recommended — ~9 MB)* | Windows 10 / 11 (64-bit) | [**⬇ Download Standalone Installer (`WinFlow-Setup.exe`)**](https://github.com/piyushmaurya6/winflow/releases/latest/download/WinFlow-Setup.exe) |
| **`WinFlow-Portable-x64.zip`** | Windows 10 / 11 (64-bit) | [**⬇ Download Portable App (`.zip`)**](https://github.com/piyushmaurya6/winflow/releases/latest/download/WinFlow-Portable-x64.zip) |

1. Download and run **`WinFlow-Setup.exe`**.
2. Click **Accept & Install** — a single clean progress bar installs native Rust `WinFlow.exe`, Desktop & Start Menu shortcuts, and uninstaller automatically (zero Python, PowerShell, or `.bat` scripts).
3. Click **Open WinFlow** and press **`Alt + X`** in any app to dictate.

<div align="center">
  <img src="docs/images/installer.png" alt="WinFlow Standalone Installer" width="88%" />
</div>

---

## ✨ Features

- **100% Native Rust + Tauri/Wry Architecture (`src/`)** — Rebuilt completely in native Rust (`WinFlow.exe`) with **zero Python runtime**, **`< 30 ms` cold startup**, **`~7.3 MB` idle private RAM** (spawning the Edge WebView2 process only while Settings is open and freeing it completely on close), and an **~12× smaller installer** (`9.04 MB` down from `107 MB`).
- **Windows 11 DWM Mica + Machined Dark Glass UI** — Native Windows 11 Mica backdrop (`DWMWA_SYSTEMBACKDROP_TYPE`), rounded window geometry, live 3D Liquid-Glass Siri Orb header emblem, tactile push-buttons with micro-acoustic feedback, and zero visual clutter.
- **Google Gemini Live Streaming (`Live` Mode)** — Stream speech directly through Google's Gemini Live WebSocket API (`gemini-3.5-transcribe-live`) via native Windows `schannel` TLS so words type live at your cursor **while you speak** with zero clipboard churn.
- **Native Rust 3D Liquid-Glass Circular Orb (`< 0.35 ms` Frame Time, 0% GPU)** — Compact (~2 cm) Siri-inspired refractive 3D liquid-glass sphere (`src/overlay.rs`) that appears in **`0.05 ms`** on `Alt + X`, loops seamlessly above the taskbar, and subtly glows and resizes with your voice.
- **Offline ONNX Model Manager (Download & Delete)** — Manage quantized local ONNX models (`Tiny` 40 MB, `Base` 75 MB, `Small` 239 MB, `Large` / `distil-large-v3` 732 MB, and **NVIDIA Parakeet TDT 0.6B v3 INT8** 630 MB) directly in the **`Models`** tab with lazy-loaded `onnxruntime.dll` (`0 ms` startup cost), live download progress bars, and one-click **`Delete` / `Delete All`**.
- **Hotplug-Resilient WinMM Audio Capture** — Instant `< 1 ms` microphone & Bluetooth earbud hotplug detection with a 4.5-second Bluetooth HFP connection grace window and automatic sample-rate adaptation to 16 kHz.
- **Automatic SHA-256 GitHub Updates** — Checks GitHub Releases non-blockingly on startup, exposes manual **`Check Update`** in Settings & System Tray, verifies SHA-256 checksums, and updates cleanly in one click (automatically cleaning up legacy v1 `_internal` folders to reclaim ~250 MB on upgrade).
- **Hinglish + English + Hindi** — Speak Hindi in **`Hinglish`** mode to type clean Romanized English letters (like `"Apna"`), or switch to **`English`**, **`Hindi`**, or **`Auto`**.
- **8 Cloud Providers + 100% Offline Mode** — Connect **Groq**, **Gemini**, **GPT**, **Claude**, **Grok**, **NVIDIA**, **Kimi**, or any **Custom** OpenAI-compatible endpoint — or run **100% Offline** locally with no API key.
- **Coexists with Native Windows Dictation** — WinFlow uses **`Alt + X`** (tap to toggle, hold for push-to-talk, `Esc` to cancel) and leaves **`Win + H`** untouched.

---

## 📸 Screenshots

### 3D Liquid-Glass Circular Orb
<img src="docs/images/floating-pills-showcase.png" alt="WinFlow 3D Liquid-Glass Circular Orb" width="100%" />

### Windows 11 Mica + Machined Dark Glass Interface
<table>
  <tr>
    <td width="50%">
      <img src="docs/images/settings-engine.png" alt="Engine Tab" width="100%" />
      <p align="center"><sub><b>Engine, Language & Provider</b></sub></p>
    </td>
    <td width="50%">
      <img src="docs/images/settings-models.png" alt="Offline Models Tab" width="100%" />
      <p align="center"><sub><b>Offline ONNX Models (Download & Delete)</b></sub></p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/images/settings-cleanup.png" alt="Settings Tab" width="100%" />
      <p align="center"><sub><b>Settings & Shortcut</b></sub></p>
    </td>
    <td width="50%">
      <img src="docs/images/settings-history.png" alt="History Tab" width="100%" />
      <p align="center"><sub><b>Dictation History</b></sub></p>
    </td>
  </tr>
</table>

---

## ⌨️ Shortcuts

| Shortcut | Action |
| :--- | :--- |
| **Tap `Alt + X`** | Start / stop hands-free dictation |
| **Hold `Alt + X`** | Push-to-talk (pastes on release) |
| **`Esc`** *(while recording)* | Cancel active dictation |
| **`Win + H`** | Native Windows Voice Typing (untouched) |

---

## ☁️ Supported Providers

| Mode / Provider | Key Portal |
| :--- | :--- |
| **Offline** *(No key needed)* | Quantized ONNX Whisper (`Tiny` / `Base` / `Small` / `Large`) & **NVIDIA Parakeet TDT 0.6B v3** |
| **Gemini Live** | Real-time WebSocket cursor streaming via [aistudio.google.com/apikey](https://aistudio.google.com/apikey) |
| **Groq** | [console.groq.com/keys](https://console.groq.com/keys) |
| **Gemini** | [aistudio.google.com/apikey](https://aistudio.google.com/apikey) |
| **GPT (OpenAI)** | [platform.openai.com/api-keys](https://platform.openai.com/api-keys) |
| **Claude (Anthropic)** | [console.anthropic.com/settings/keys](https://console.anthropic.com/settings/keys) |
| **Grok (xAI)** | [console.x.ai](https://console.x.ai/) |
| **NVIDIA** | [build.nvidia.com](https://build.nvidia.com/explore/discover) |
| **Kimi (Moonshot)** | [platform.moonshot.ai](https://platform.moonshot.ai/console/api-keys) |
| **Custom** | OpenRouter, DeepSeek, Together, Ollama, or any OpenAI-compatible URL |

---

## 🛠️ Build From Source (Developers)

```powershell
git clone https://github.com/piyushmaurya6/winflow.git
cd winflow
cargo test
powershell -ExecutionPolicy Bypass -File scripts\build_release.ps1
```

Outputs `release_artifacts\WinFlow-Setup.exe` and `release_artifacts\WinFlow-Portable-x64.zip`.

---

## 📄 License

Copyright © 2026 **[Piyush Maurya](https://github.com/piyushmaurya6)**. Released under the [MIT License](LICENSE).
