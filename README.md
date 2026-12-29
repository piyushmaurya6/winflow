<div align="center">

<img src="docs/images/hero-banner.png" alt="WinFlow — AI Voice Dictation for Windows 10 & 11" width="100%" />

<br />

# WinFlow

**Fast, clean AI voice dictation for Windows 10 & 11 — licensed by Piyush Maurya.**  
Press **`Alt + X`** in any app to speak and paste clean text in ~0.8s, while keeping native Windows Voice Typing (**`Win + H`**) untouched.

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
| **`WinFlow-Setup.exe`** *(Recommended)* | Windows 10 / 11 (64-bit) | [**⬇ Download Standalone Installer (`WinFlow-Setup.exe`)**](https://github.com/piyushmaurya6/winflow/releases/latest/download/WinFlow-Setup.exe) |
| **`WinFlow-Portable-x64.zip`** | Windows 10 / 11 (64-bit) | [**⬇ Download Portable App (`.zip`)**](https://github.com/piyushmaurya6/winflow/releases/latest/download/WinFlow-Portable-x64.zip) |

1. Download and run **`WinFlow-Setup.exe`**.
2. Click **Accept & Install** — a single clean progress bar installs `WinFlow.exe`, Desktop & Start Menu shortcuts, and uninstaller automatically (zero Python, PowerShell, or `.bat` scripts needed).
3. Click **Open WinFlow** and press **`Alt + X`** in any app to dictate.

<div align="center">
  <img src="docs/images/installer.png" alt="WinFlow Standalone Installer" width="88%" />
</div>

---

## ✨ Features

- **Google Gemini Live Streaming (`Live` Mode)** — Stream speech directly through Google's Gemini Live API (`gemini-3.5-transcribe-live`) so words type live at your cursor **while you speak** with zero clipboard churn.
- **Offline Model Manager (Download & Delete)** — Manage local `faster-whisper` models (`Tiny`, `Base`, `Small`, `Large`) plus optional **NVIDIA Parakeet TDT 0.6B v3 (INT8 ONNX, ~630 MB)** directly in the **`Models`** tab with exact storage usage, live progress bars, and one-click **`Delete` / `Delete All`** to free disk space.
- **3D Liquid-Glass Circular Orb Overlay (`< 1 ms` Frame Time, 0% GPU)** — Compact (~2 cm) Siri-inspired refractive 3D liquid-glass sphere (`winflow/overlay.py`) that appears in **`< 2 ms`** on `Alt + X`, animates in a silky seamless loop, and subtly glows and resizes with your voice without impacting CPU or GPU.
- **Tactile 3D Native App UI** — Machined dark 3D interface with beveled push-buttons, sound feedback, and pointer-tracking card sheen.
- **Automatic GitHub Updates** — Checks GitHub for new releases automatically whenever WinFlow opens, downloads and SHA-256-verifies the update in the background, and prompts you to update and restart in one click.
- **Standalone Native `.exe` App & Installer** — Self-contained 64-bit `WinFlow-Setup.exe` and `WinFlow.exe` licensed by **Piyush Maurya**, with clean Desktop/Start Menu shortcuts and Windows Installed Apps (`Uninstall-WinFlow.exe`) support.
- **Simple, Clean Native App UI** — Minimalist dark Windows 11 interface with tactile button sounds, zero clutter, and instant `Paste` + `Apply` API key setup.
- **Hinglish + English + Hindi** — Speak Hindi in **`Hinglish`** mode to type clean Romanized English letters (like `"Apna"`), or switch to **`English`**, **`Hindi`**, or **`Auto`**.
- **8 Cloud Providers + 100% Offline Mode** — Connect **Groq**, **Gemini**, **GPT**, **Claude**, **Grok**, **NVIDIA**, **Kimi**, or any **Custom** OpenAI-compatible endpoint — or run **Offline** locally via `faster-whisper` with no API key.
- **Smart Disfluency Cleanup** — Strips filler words, collapses repeated stutters, and pastes straight at your cursor without stealing window focus.
- **Coexists with Native Windows Dictation** — WinFlow uses **`Alt + X`** (tap to toggle, hold for push-to-talk, `Esc` to cancel) and leaves **`Win + H`** untouched.

---

## 📸 Screenshots

### 3D Liquid-Glass Circular Orb
<img src="docs/images/floating-pills-showcase.png" alt="WinFlow 3D Liquid-Glass Circular Orb" width="100%" />

### App Interface
<table>
  <tr>
    <td width="50%">
      <img src="docs/images/settings-engine.png" alt="Engine Tab" width="100%" />
      <p align="center"><sub><b>Engine, Language & Provider</b></sub></p>
    </td>
    <td width="50%">
      <img src="docs/images/settings-models.png" alt="Offline Models Tab" width="100%" />
      <p align="center"><sub><b>Offline Models (Download & Delete)</b></sub></p>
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
| **Offline** *(No key needed)* | Built-in `faster-whisper` (`Tiny` / `Base` / `Small`) |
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
uv venv --python 3.12 .venv
uv pip install --python .venv\Scripts\python.exe -r pyproject.toml pyinstaller
.\.venv\Scripts\python.exe tests\unit_test.py
.\.venv\Scripts\python.exe scripts\build_release.py
```

Outputs `release_artifacts\WinFlow-Setup.exe` and `release_artifacts\WinFlow-Portable-x64.zip`.

---

## 📄 License

Copyright © 2026 **[Piyush Maurya](https://github.com/piyushmaurya6)**. Released under the [MIT License](LICENSE).
