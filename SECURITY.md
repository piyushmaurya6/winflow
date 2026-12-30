# Security Policy

## Local Data & API Key Privacy

- **Local-only credential storage:** API keys entered in WinFlow are stored strictly on your device (`%LOCALAPPDATA%\WinFlow\config.json`) and are never transmitted anywhere except the provider you explicitly select over Windows OS Schannel TLS. WinFlow collects **zero telemetry or analytics**.
- **100% Offline ONNX Mode:** Audio is processed locally in memory via quantized ONNX Runtime (`NVIDIA Parakeet TDT 0.6B v3` or `Whisper` ONNX) with zero network requests and discarded immediately after transcription.
- **Native Compiled Rust & SHA-256 Verified Updates:** WinFlow distributes a compiled 64-bit standalone Rust executable (`WinFlow.exe`) and native installer (`WinFlow-Setup.exe`) with SHA-256 checksum verification and zero `.bat`, `.vbs`, or Python scripts.

## Reporting a Vulnerability

Please report security issues privately via GitHub Security Advisories:
https://github.com/piyushmaurya6/winflow/security/advisories/new
