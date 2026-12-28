"""
Clean, tactile 3D native Windows Edge WebView2 UI for WinFlow.
Runs in an isolated STA process so clipboard paste, microphone lookup, model downloads,
and UI rendering never contend with the background Alt+X keyboard hook.
"""

from __future__ import annotations

import argparse
import ctypes
import ctypes.wintypes as wintypes
import os
import subprocess
import sys
import threading
import time
import webbrowser
from pathlib import Path
from typing import Any

import httpx

from . import __version__
from .audio import list_input_devices
from .config import (
    ASSET_ROOT,
    CONFIG_PATH,
    IS_FROZEN,
    MODELS_DIR,
    PROJECT_ROOT,
    PROVIDER_SPECS,
    UPDATES_DIR,
    ConfigManager,
    is_startup_enabled,
    set_startup_enabled,
)
from .gpu import get_accelerator_summary
from .injector import get_clipboard_text, set_clipboard_text
from .models import OFFLINE_MODEL_ORDER, OfflineModelManager, is_model_downloaded
from .updater import UpdateInfo, UpdateManager, launch_update_installer, prompt_user_to_install

_INSTANCE_SUFFIX = os.environ.get("WINFLOW_INSTANCE_ID", "")
RELOAD_EVENT_NAME = f"Local\\WinFlowReloadConfigEvent{_INSTANCE_SUFFIX}"
FOCUS_SETTINGS_EVENT_NAME = f"Local\\WinFlowFocusSettingsEvent{_INSTANCE_SUFFIX}"
SETTINGS_MUTEX_NAME = f"Local\\WinFlowSettingsWindowMutex{_INSTANCE_SUFFIX}"
SHUTDOWN_EVENT_NAME = f"Local\\WinFlowShutdownEvent{_INSTANCE_SUFFIX}"
CHECK_UPDATE_EVENT_NAME = f"Local\\WinFlowCheckUpdateEvent{_INSTANCE_SUFFIX}"
UNLOAD_MODEL_EVENT_NAME = f"Local\\WinFlowUnloadModelEvent{_INSTANCE_SUFFIX}"

CREATE_NO_WINDOW = 0x08000000
EVENT_MODIFY_STATE = 0x0002

kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
user32 = ctypes.WinDLL("user32", use_last_error=True)

kernel32.CreateEventW.argtypes = [ctypes.c_void_p, wintypes.BOOL, wintypes.BOOL, wintypes.LPCWSTR]
kernel32.CreateEventW.restype = wintypes.HANDLE
kernel32.OpenEventW.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.LPCWSTR]
kernel32.OpenEventW.restype = wintypes.HANDLE
kernel32.SetEvent.argtypes = [wintypes.HANDLE]
kernel32.SetEvent.restype = wintypes.BOOL
kernel32.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
kernel32.WaitForSingleObject.restype = wintypes.DWORD
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.CloseHandle.restype = wintypes.BOOL


def signal_named_event(name: str) -> None:
    h = kernel32.OpenEventW(EVENT_MODIFY_STATE, False, name)
    if h:
        kernel32.SetEvent(h)
        kernel32.CloseHandle(h)


class SettingsWindowController:
    """Spawns or focuses the isolated Settings UI process from the system tray daemon."""

    def __init__(self, config_mgr: ConfigManager, on_config_saved=None) -> None:
        self.config_mgr = config_mgr
        self.on_config_saved = on_config_saved
        self._running = False
        self._reload_event = kernel32.CreateEventW(None, False, False, RELOAD_EVENT_NAME)
        self._watch_thread: threading.Thread | None = None

    def start(self) -> None:
        if self._running:
            return
        self._running = True
        self._watch_thread = threading.Thread(
            target=self._watch_reload_loop, name="WinFlow-ConfigWatch", daemon=True
        )
        self._watch_thread.start()

    def _watch_reload_loop(self) -> None:
        while self._running and self._reload_event:
            res = kernel32.WaitForSingleObject(self._reload_event, 500)
            if res == 0:
                self.config_mgr.load()
                if self.on_config_saved:
                    try:
                        self.on_config_saved()
                    except Exception:
                        pass

    def open_settings(self, tab_index: int = 0) -> None:
        signal_named_event(CHECK_UPDATE_EVENT_NAME)
        h_focus = kernel32.OpenEventW(EVENT_MODIFY_STATE, False, FOCUS_SETTINGS_EVENT_NAME)
        if h_focus:
            kernel32.SetEvent(h_focus)
            kernel32.CloseHandle(h_focus)
            return

        if IS_FROZEN:
            subprocess.Popen(
                [sys.executable, "--settings", f"--tab={tab_index}"],
                cwd=str(Path(sys.executable).parent),
                creationflags=CREATE_NO_WINDOW,
            )
            return

        python_exe = Path(sys.executable)
        pythonw_exe = python_exe.with_name("pythonw.exe")
        exe = str(pythonw_exe if pythonw_exe.exists() else python_exe)
        subprocess.Popen(
            [exe, str(PROJECT_ROOT / "run_winflow.py"), "--settings", f"--tab={tab_index}"],
            cwd=str(PROJECT_ROOT),
            creationflags=CREATE_NO_WINDOW,
        )

    def stop(self) -> None:
        self._running = False
        if self._reload_event:
            kernel32.CloseHandle(self._reload_event)
            self._reload_event = None


MINIMALIST_HTML = r"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>WinFlow</title>
<style>
  :root {
    --bg: #080a0f;
    --bg-top: #0f131c;
    --surface: #13161f;
    --surface-top: #181c27;
    --surface-2: #202534;
    --well: #090b10;
    --border: rgba(255, 255, 255, 0.085);
    --border-strong: rgba(255, 255, 255, 0.17);
    --bevel: rgba(255, 255, 255, 0.09);
    --text: #f4f6fb;
    --text-secondary: #98a0b8;
    --text-muted: #656e86;
    --accent: #f3f6fc;
    --accent-lip: #b6c0d4;
    --accent-fg: #090b10;
    --blue: #5a8dff;
    --blue-lip: #2b54c4;
    --green: #34d399;
    --green-lip: #167a56;
    --red: #fb7185;
    --red-lip: #9f2d42;
    --ease-out: cubic-bezier(0.23, 1, 0.32, 1);
  }

  * {
    box-sizing: border-box;
    margin: 0;
    padding: 0;
    user-select: none;
    -webkit-font-smoothing: antialiased;
  }

  input { user-select: text; }

  html, body {
    height: 100%;
    background:
      radial-gradient(620px circle at 18% -10%, rgba(90, 141, 255, 0.12), transparent 56%),
      radial-gradient(500px circle at 92% 4%, rgba(52, 211, 153, 0.07), transparent 52%),
      linear-gradient(180deg, var(--bg-top) 0%, var(--bg) 54%);
    color: var(--text);
    font-family: "Segoe UI Variable Text", "Segoe UI", -apple-system, BlinkMacSystemFont, sans-serif;
    font-size: 13px;
    line-height: 1.4;
    overflow: hidden;
  }

  .app {
    display: flex;
    flex-direction: column;
    height: 100vh;
  }

  /* Header */
  .header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 15px 20px 12px;
    flex-shrink: 0;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  /* 3D Extruded Brand Emblem */
  .logo-mark {
    width: 30px;
    height: 30px;
    border-radius: 9px;
    background: linear-gradient(160deg, #74a0ff 0%, #3d6cf4 62%, #294ec2 100%);
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 2.2px;
    box-shadow:
      inset 0 1.5px 0 rgba(255, 255, 255, 0.45),
      inset 0 -1px 0 rgba(0, 0, 0, 0.25),
      0 3px 0 #1f3c99,
      0 8px 18px rgba(59, 104, 242, 0.36);
    transform: perspective(260px) rotateX(0deg) rotateY(0deg);
    transition: transform 220ms var(--ease-out), box-shadow 220ms var(--ease-out);
    cursor: default;
  }

  .logo-mark:hover {
    transform: perspective(260px) rotateX(9deg) rotateY(-9deg) translateY(-1px);
    box-shadow:
      inset 0 1.5px 0 rgba(255, 255, 255, 0.55),
      0 4px 0 #1f3c99,
      0 12px 24px rgba(59, 104, 242, 0.46);
  }

  .logo-mark span {
    display: block;
    width: 2.3px;
    border-radius: 2px;
    background: linear-gradient(180deg, #ffffff 0%, #dce7ff 100%);
    box-shadow: 0 1px 2px rgba(10, 20, 60, 0.45);
    animation: waveBreath 2.6s ease-in-out infinite;
  }
  .logo-mark span:nth-child(2) { animation-delay: 0.22s; }
  .logo-mark span:nth-child(3) { animation-delay: 0.44s; }
  .logo-mark span:nth-child(4) { animation-delay: 0.66s; }

  @keyframes waveBreath {
    0%, 100% { transform: scaleY(1); }
    50% { transform: scaleY(0.76); }
  }

  .brand-title {
    font-size: 15px;
    font-weight: 700;
    letter-spacing: -0.02em;
    text-shadow: 0 1px 0 rgba(0, 0, 0, 0.45);
  }

  .status-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3.5px 10px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 600;
    background: linear-gradient(180deg, #161a24 0%, #10131a 100%);
    border: 1px solid rgba(255, 255, 255, 0.09);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.07),
      0 2px 6px rgba(0, 0, 0, 0.35);
    color: var(--text-secondary);
  }

  .status-dot {
    width: 6.5px;
    height: 6.5px;
    border-radius: 50%;
    background: var(--green);
    box-shadow: 0 0 8px rgba(52, 211, 153, 0.72);
  }
  .status-dot.cloud {
    background: var(--blue);
    box-shadow: 0 0 8px rgba(90, 141, 255, 0.76);
  }
  .status-dot.live {
    background: #38bdf8;
    box-shadow: 0 0 9px rgba(56, 189, 248, 0.85);
  }

  /* 3D Raised Utility Buttons */
  .icon-btn {
    height: 30px;
    padding: 0 11px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.095);
    background: linear-gradient(180deg, #1f2432 0%, #151822 100%);
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 11.5px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.11),
      0 2px 0 #0a0c12,
      0 5px 12px rgba(0, 0, 0, 0.36);
    transition: transform 110ms var(--ease-out), box-shadow 110ms var(--ease-out), color 130ms ease, border-color 130ms ease;
  }
  .icon-btn:hover {
    color: var(--text);
    border-color: var(--border-strong);
    transform: translateY(-1px);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.15),
      0 3px 0 #0a0c12,
      0 7px 14px rgba(0, 0, 0, 0.42);
  }
  .icon-btn:active {
    transform: translateY(1.5px);
    box-shadow:
      inset 0 1px 2px rgba(0, 0, 0, 0.35),
      0 0.5px 0 #0a0c12;
  }
  .icon-btn:disabled {
    opacity: 0.45;
    cursor: default;
    transform: none;
  }

  .btn-danger-3d {
    color: #fda4af;
    border-color: rgba(251, 113, 133, 0.24);
    background: linear-gradient(180deg, rgba(127, 29, 48, 0.45) 0%, rgba(69, 17, 28, 0.55) 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 190, 200, 0.16),
      0 2px 0 rgba(48, 10, 19, 0.9),
      0 5px 12px rgba(0, 0, 0, 0.35);
  }
  .btn-danger-3d:hover {
    color: #ffe4e6;
    border-color: rgba(251, 113, 133, 0.48);
    box-shadow:
      inset 0 1px 0 rgba(255, 205, 212, 0.24),
      0 3px 0 rgba(48, 10, 19, 0.9),
      0 8px 16px rgba(244, 63, 94, 0.22);
  }

  .btn-accent-3d {
    color: #ffffff;
    border-color: rgba(125, 165, 255, 0.48);
    background: linear-gradient(180deg, #5d90ff 0%, #3766e3 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.32),
      0 2px 0 var(--blue-lip),
      0 6px 14px rgba(59, 104, 242, 0.32);
  }
  .btn-accent-3d:hover {
    color: #ffffff;
    border-color: rgba(165, 195, 255, 0.72);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.42),
      0 3px 0 var(--blue-lip),
      0 8px 18px rgba(59, 104, 242, 0.42);
  }

  .btn-active-3d {
    color: #6ee7b7;
    border-color: rgba(52, 211, 153, 0.45);
    background: linear-gradient(180deg, rgba(20, 83, 62, 0.65) 0%, rgba(12, 52, 39, 0.75) 100%);
    box-shadow:
      inset 0 1px 0 rgba(167, 243, 208, 0.22),
      0 2px 0 #092c21,
      0 5px 12px rgba(16, 185, 129, 0.18);
  }

  /* Recessed 3D Segmented Tab Track */
  .nav-wrap {
    padding: 0 20px 12px;
    flex-shrink: 0;
  }

  .segmented-nav {
    position: relative;
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.065);
    border-radius: 11px;
    padding: 3.5px;
    box-shadow:
      inset 0 2px 6px rgba(0, 0, 0, 0.68),
      0 1px 0 rgba(255, 255, 255, 0.05);
  }

  .nav-pill-bg {
    position: absolute;
    top: 3.5px;
    bottom: 3.5px;
    left: 3.5px;
    width: calc((100% - 7px) / 4);
    background: linear-gradient(180deg, #272d3e 0%, #191d28 100%);
    border: 1px solid rgba(255, 255, 255, 0.13);
    border-radius: 7.5px;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.16),
      0 2px 0 #0b0d14,
      0 5px 12px rgba(0, 0, 0, 0.45);
    transition: transform 190ms var(--ease-out);
    pointer-events: none;
  }

  .nav-tab {
    position: relative;
    z-index: 1;
    background: transparent;
    border: none;
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 12px;
    font-weight: 600;
    padding: 6.5px 0;
    cursor: pointer;
    border-radius: 7.5px;
    transition: color 130ms ease, transform 110ms var(--ease-out);
  }
  .nav-tab:hover { color: var(--text); }
  .nav-tab:active { transform: translateY(1px); }
  .nav-tab.active {
    color: var(--text);
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.45);
  }

  /* Content */
  .content {
    flex: 1;
    overflow-y: auto;
    padding: 2px 20px 12px;
  }
  .content::-webkit-scrollbar { width: 5px; }
  .content::-webkit-scrollbar-thumb { background: rgba(255,255,255,0.14); border-radius: 99px; }

  .pane {
    display: none;
    flex-direction: column;
    gap: 11px;
    animation: paneEnter 160ms var(--ease-out);
  }
  .pane.active { display: flex; }

  @keyframes paneEnter {
    from { opacity: 0; transform: translateY(4px) scale(0.992); }
    to { opacity: 1; transform: translateY(0) scale(1); }
  }

  /* 3D Anodized Beveled Cards with subtle pointer spotlight */
  .card {
    position: relative;
    overflow: hidden;
    background:
      radial-gradient(280px circle at var(--mx, 50%) var(--my, 0%), rgba(120, 160, 255, 0.065), transparent 65%),
      linear-gradient(180deg, var(--surface-top) 0%, var(--surface) 100%);
    border: 1px solid var(--border);
    border-radius: 13px;
    padding: 12px 14px;
    box-shadow:
      inset 0 1px 0 var(--bevel),
      inset 0 -1px 0 rgba(0, 0, 0, 0.35),
      0 3px 0 rgba(5, 6, 10, 0.72),
      0 10px 26px rgba(0, 0, 0, 0.40);
  }

  .card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 9px;
  }

  .card-label {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  .text-link {
    background: none;
    border: none;
    color: #7ea6ff;
    font-family: inherit;
    font-size: 11.5px;
    font-weight: 600;
    cursor: pointer;
    padding: 2px 5px;
    border-radius: 5px;
    transition: opacity 120ms ease, transform 110ms var(--ease-out);
  }
  .text-link:hover { opacity: 0.88; text-decoration: underline; }
  .text-link:active { transform: translateY(1px); }

  /* 3D Mode Push-Buttons */
  .mode-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
  }

  .live-dot {
    width: 6.5px;
    height: 6.5px;
    border-radius: 50%;
    background: #38bdf8;
    box-shadow: 0 0 7px rgba(56, 189, 248, 0.82);
    flex-shrink: 0;
  }

  .mode-btn {
    height: 38px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.085);
    background: linear-gradient(180deg, #1b202c 0%, #12151e 100%);
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.09),
      0 3px 0 #090b10,
      0 6px 12px rgba(0, 0, 0, 0.34);
    transition: transform 110ms var(--ease-out), box-shadow 110ms var(--ease-out), border-color 140ms ease, color 140ms ease;
  }
  .mode-btn:hover {
    color: var(--text);
    border-color: var(--border-strong);
    transform: translateY(-1px);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.14),
      0 4px 0 #090b10,
      0 8px 16px rgba(0, 0, 0, 0.40);
  }
  .mode-btn:active {
    transform: translateY(2px);
    box-shadow:
      inset 0 1px 2px rgba(0, 0, 0, 0.4),
      0 1px 0 #090b10;
  }
  .mode-btn.selected {
    color: #ffffff;
    background: linear-gradient(180deg, rgba(90, 141, 255, 0.34) 0%, rgba(45, 86, 198, 0.28) 100%);
    border-color: rgba(110, 156, 255, 0.65);
    box-shadow:
      inset 0 1px 0 rgba(205, 224, 255, 0.30),
      0 3px 0 rgba(24, 46, 108, 0.95),
      0 8px 20px rgba(72, 120, 255, 0.24);
  }
  .mode-btn.selected.live-sel {
    color: #e0f2fe;
    background: linear-gradient(180deg, rgba(56, 189, 248, 0.34) 0%, rgba(14, 116, 174, 0.30) 100%);
    border-color: rgba(82, 200, 255, 0.72);
    box-shadow:
      inset 0 1px 0 rgba(205, 242, 255, 0.34),
      0 3px 0 #0c4a6e,
      0 8px 20px rgba(56, 189, 248, 0.25);
  }
  .mode-btn.selected.local-sel {
    color: #ecfdf5;
    background: linear-gradient(180deg, rgba(52, 211, 153, 0.30) 0%, rgba(20, 118, 84, 0.28) 100%);
    border-color: rgba(52, 211, 153, 0.62);
    box-shadow:
      inset 0 1px 0 rgba(190, 250, 226, 0.28),
      0 3px 0 rgba(10, 62, 44, 0.95),
      0 8px 20px rgba(52, 211, 153, 0.20);
  }

  /* Recessed 3D Pill Tracks */
  .pill-group {
    display: inline-flex;
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.065);
    border-radius: 9px;
    padding: 2.5px;
    gap: 2px;
    box-shadow:
      inset 0 2px 4px rgba(0, 0, 0, 0.65),
      0 1px 0 rgba(255, 255, 255, 0.045);
  }

  .pill-opt {
    background: transparent;
    border: 1px solid transparent;
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 11.5px;
    font-weight: 500;
    padding: 4.5px 9.5px;
    border-radius: 6.5px;
    cursor: pointer;
    transition: transform 110ms var(--ease-out), background-color 130ms ease, color 130ms ease, box-shadow 130ms ease;
  }
  .pill-opt:hover { color: var(--text); }
  .pill-opt:active { transform: translateY(1px); }
  .pill-opt.active {
    background: linear-gradient(180deg, #2b3246 0%, #1c212e 100%);
    border-color: rgba(255, 255, 255, 0.14);
    color: var(--text);
    font-weight: 600;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.16),
      0 2px 0 #0a0c12,
      0 3px 8px rgba(0, 0, 0, 0.36);
  }

  /* 8-Provider 3D Keycap Grid */
  .provider-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 7px;
  }

  .prov-chip {
    height: 32px;
    padding: 0 8px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.085);
    background: linear-gradient(180deg, #1b202b 0%, #12161f 100%);
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 12px;
    font-weight: 500;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    cursor: pointer;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.085),
      0 2.5px 0 #090b10,
      0 4px 10px rgba(0, 0, 0, 0.32);
    transition: transform 105ms var(--ease-out), box-shadow 105ms var(--ease-out), border-color 130ms ease, color 130ms ease;
  }
  .prov-chip:hover {
    color: var(--text);
    border-color: var(--border-strong);
    transform: translateY(-1px);
  }
  .prov-chip:active {
    transform: translateY(1.8px);
    box-shadow:
      inset 0 1px 2px rgba(0, 0, 0, 0.42),
      0 0.5px 0 #090b10;
  }
  .prov-chip.active {
    background: linear-gradient(180deg, rgba(90, 141, 255, 0.30) 0%, rgba(44, 82, 186, 0.25) 100%);
    border-color: rgba(112, 158, 255, 0.65);
    color: #fff;
    font-weight: 600;
    box-shadow:
      inset 0 1px 0 rgba(210, 228, 255, 0.28),
      0 2.5px 0 rgba(24, 46, 108, 0.95),
      0 6px 14px rgba(72, 120, 255, 0.22);
  }

  .prov-dot {
    width: 5.5px;
    height: 5.5px;
    border-radius: 50%;
    background: var(--green);
    box-shadow: 0 0 6px rgba(52, 211, 153, 0.78);
    display: none;
    flex-shrink: 0;
  }
  .prov-chip.has-key .prov-dot { display: inline-block; }

  .custom-endpoint-row {
    display: none;
    grid-template-columns: 1.4fr 1fr;
    gap: 7px;
    margin-top: 9px;
  }
  .custom-endpoint-row.visible { display: grid; }

  /* Recessed 3D Inputs + Mechanical Primary Button */
  .key-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 10px;
  }

  .input-box {
    flex: 1;
    display: flex;
    align-items: center;
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 9px;
    padding: 0 5px 0 11px;
    height: 36px;
    box-shadow:
      inset 0 2px 5px rgba(0, 0, 0, 0.62),
      0 1px 0 rgba(255, 255, 255, 0.045);
    transition: border-color 140ms ease, box-shadow 140ms ease;
  }
  .input-box:focus-within {
    border-color: rgba(96, 148, 255, 0.72);
    box-shadow:
      inset 0 2px 5px rgba(0, 0, 0, 0.62),
      0 0 0 2px rgba(90, 141, 255, 0.18);
  }

  .input-box input {
    flex: 1;
    background: transparent;
    border: none;
    outline: none;
    color: var(--text);
    font-family: "Cascadia Mono", Consolas, monospace;
    font-size: 12px;
    min-width: 0;
  }
  .input-box input::placeholder {
    color: var(--text-muted);
    font-family: "Segoe UI", sans-serif;
  }

  .mini-btn {
    background: linear-gradient(180deg, #252b3b 0%, #191d28 100%);
    border: 1px solid rgba(255, 255, 255, 0.09);
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 11px;
    font-weight: 600;
    height: 24px;
    padding: 0 8.5px;
    border-radius: 6px;
    cursor: pointer;
    margin-left: 4px;
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.12), 0 1.5px 0 #090b10;
    transition: transform 100ms var(--ease-out), color 120ms ease;
  }
  .mini-btn:hover { color: var(--text); }
  .mini-btn:active { transform: translateY(1.2px); box-shadow: 0 0 0 #090b10; }

  .btn-primary {
    height: 36px;
    padding: 0 16px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.65);
    background: linear-gradient(180deg, #ffffff 0%, #dde4f2 100%);
    color: var(--accent-fg);
    font-family: inherit;
    font-size: 12.5px;
    font-weight: 700;
    cursor: pointer;
    white-space: nowrap;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.95),
      0 3px 0 #9aa6be,
      0 8px 18px rgba(0, 0, 0, 0.36);
    transition: transform 105ms var(--ease-out), box-shadow 105ms var(--ease-out);
  }
  .btn-primary:hover {
    transform: translateY(-1px);
    box-shadow:
      inset 0 1px 0 #fff,
      0 4px 0 #9aa6be,
      0 10px 22px rgba(255, 255, 255, 0.14);
  }
  .btn-primary:active {
    transform: translateY(2px);
    box-shadow:
      inset 0 1px 2px rgba(0, 0, 0, 0.14),
      0 1px 0 #9aa6be;
  }
  .btn-primary:disabled { opacity: 0.55; cursor: default; transform: none; }

  .key-feedback {
    margin-top: 7px;
    font-size: 11.5px;
    font-weight: 500;
    min-height: 15px;
    color: var(--text-muted);
  }
  .key-feedback:empty { display: none; }
  .key-feedback.ok { color: var(--green); }
  .key-feedback.err { color: var(--red); }

  /* Rows */
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 6.5px 0;
  }
  .row + .row { border-top: 1px solid rgba(255, 255, 255, 0.055); }
  .row:first-child { padding-top: 2px; }
  .row:last-child { padding-bottom: 2px; }

  .row-title {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text);
  }

  /* 3D Recessed Toggle Switch with glossy raised thumb */
  .switch {
    position: relative;
    width: 40px;
    height: 23px;
    border-radius: 999px;
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.09);
    cursor: pointer;
    flex-shrink: 0;
    box-shadow: inset 0 2px 5px rgba(0, 0, 0, 0.72), 0 1px 0 rgba(255, 255, 255, 0.05);
    transition: background 160ms ease, border-color 160ms ease, box-shadow 160ms ease;
  }
  .switch.on {
    background: linear-gradient(180deg, #4b82ff 0%, #3160db 100%);
    border-color: rgba(135, 175, 255, 0.65);
    box-shadow:
      inset 0 2px 4px rgba(15, 34, 90, 0.45),
      0 0 12px rgba(90, 141, 255, 0.34);
  }
  .switch::after {
    content: "";
    position: absolute;
    top: 2.5px;
    left: 2.5px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: linear-gradient(180deg, #ffffff 0%, #d9e0ee 100%);
    box-shadow:
      0 2px 4px rgba(0, 0, 0, 0.50),
      inset 0 1px 0 #ffffff;
    transition: transform 160ms var(--ease-out);
  }
  .switch:active::after { transform: scale(0.92); }
  .switch.on::after { transform: translateX(17px); }
  .switch.on:active::after { transform: translateX(17px) scale(0.92); }

  /* Recessed 3D Select */
  select.clean-select {
    background: var(--well);
    color: var(--text);
    border: 1px solid rgba(255, 255, 255, 0.09);
    border-radius: 8px;
    height: 32px;
    padding: 0 10px;
    font-family: inherit;
    font-size: 12px;
    outline: none;
    cursor: pointer;
    max-width: 230px;
    box-shadow: inset 0 2px 4px rgba(0, 0, 0, 0.58);
  }
  select.clean-select:focus { border-color: rgba(96, 148, 255, 0.65); }

  /* Offline Models Tab */
  .storage-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 10px;
    border-radius: 999px;
    font-size: 11.5px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.08);
    color: var(--text-secondary);
    box-shadow: inset 0 1px 3px rgba(0, 0, 0, 0.55);
  }

  .model-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 11px 13px;
    border-radius: 12px;
    background:
      radial-gradient(240px circle at var(--mx, 50%) var(--my, 0%), rgba(120, 160, 255, 0.06), transparent 65%),
      linear-gradient(180deg, var(--surface-top) 0%, var(--surface) 100%);
    border: 1px solid var(--border);
    box-shadow:
      inset 0 1px 0 var(--bevel),
      0 3px 0 rgba(5, 6, 10, 0.72),
      0 8px 20px rgba(0, 0, 0, 0.36);
  }
  .model-row.is-active {
    border-color: rgba(52, 211, 153, 0.42);
  }

  .model-left {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .model-orb {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.16);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.55);
    flex-shrink: 0;
  }
  .model-orb.ready {
    background: var(--green);
    box-shadow: 0 0 9px rgba(52, 211, 153, 0.72);
  }
  .model-orb.busy {
    background: var(--blue);
    box-shadow: 0 0 10px rgba(90, 141, 255, 0.85);
    animation: orbPulse 1.1s ease-in-out infinite;
  }
  @keyframes orbPulse {
    0%, 100% { transform: scale(1); opacity: 1; }
    50% { transform: scale(1.26); opacity: 0.75; }
  }

  .model-name {
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
  }

  .size-badge {
    font-size: 11px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    padding: 2px 7.5px;
    border-radius: 6px;
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.07);
    color: var(--text-secondary);
  }

  .model-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .model-err {
    font-size: 11px;
    color: var(--red);
    font-weight: 500;
    margin-right: 2px;
  }

  .dl-wrap {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .dl-track {
    width: 108px;
    height: 8px;
    border-radius: 999px;
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.08);
    overflow: hidden;
    box-shadow: inset 0 2px 4px rgba(0, 0, 0, 0.72);
  }
  .dl-fill {
    height: 100%;
    border-radius: 999px;
    background: linear-gradient(90deg, #4b82ff 0%, #6ea8ff 100%);
    box-shadow: 0 0 10px rgba(90, 141, 255, 0.55);
    transition: width 220ms linear;
  }
  .dl-pct {
    font-size: 11.5px;
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    color: #93b5ff;
    min-width: 32px;
    text-align: right;
  }

  /* History */
  .hist-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 2px 2px;
  }
  .hist-count {
    font-size: 11.5px;
    color: var(--text-muted);
    font-weight: 500;
  }
  .hist-item {
    background: linear-gradient(180deg, var(--surface-top) 0%, var(--surface) 100%);
    border: 1px solid var(--border);
    border-radius: 11px;
    padding: 10px 13px;
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    box-shadow: inset 0 1px 0 var(--bevel), 0 3px 0 rgba(5, 6, 10, 0.65);
  }
  .hist-meta {
    font-size: 11px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    margin-bottom: 3px;
  }
  .hist-text {
    font-size: 12.5px;
    color: var(--text);
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }
  .empty-state {
    text-align: center;
    padding: 56px 20px;
    color: var(--text-muted);
    font-size: 12.5px;
  }

  /* Footer */
  .footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 11px 20px 14px;
    border-top: 1px solid rgba(255, 255, 255, 0.07);
    background: linear-gradient(180deg, rgba(10, 12, 18, 0.92) 0%, rgba(7, 9, 13, 0.98) 100%);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.03);
    flex-shrink: 0;
  }

  .kbd-hint {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: 11.5px;
    color: var(--text-muted);
  }

  /* 3D Physical Keycaps */
  kbd {
    font-family: "Cascadia Mono", Consolas, monospace;
    font-size: 10.5px;
    font-weight: 600;
    padding: 2.5px 6.5px;
    border-radius: 5.5px;
    background: linear-gradient(180deg, #252b3b 0%, #171b26 100%);
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #dbe3f4;
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.16), 0 2px 0 #090b10;
  }
</style>
</head>
<body>
<div class="app">
  <header class="header">
    <div class="brand">
      <div class="logo-mark">
        <span style="height:8px"></span>
        <span style="height:15px"></span>
        <span style="height:11px"></span>
        <span style="height:6px"></span>
      </div>
      <span class="brand-title">WinFlow</span>
      <span class="status-chip" id="headerStatus">
        <span class="status-dot" id="headerDot"></span>
        <span id="headerModeText">Offline</span>
      </span>
    </div>
    <button class="icon-btn" id="btnSoundToggle" onclick="toggleUiSounds()">
      <svg id="soundSvgOn" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"></polygon><path d="M15.54 8.46a5 5 0 0 1 0 7.07"></path><path d="M19.07 4.93a10 10 0 0 1 0 14.14"></path></svg>
      <svg id="soundSvgOff" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" style="display:none"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"></polygon><line x1="23" y1="9" x2="17" y2="15"></line><line x1="17" y1="9" x2="23" y2="15"></line></svg>
      <span id="soundLabel">Sound</span>
    </button>
  </header>

  <div class="nav-wrap">
    <div class="segmented-nav">
      <div class="nav-pill-bg" id="navIndicator"></div>
      <button class="nav-tab active" onclick="switchTab(0)">Engine</button>
      <button class="nav-tab" onclick="switchTab(1)">Models</button>
      <button class="nav-tab" onclick="switchTab(2)">Settings</button>
      <button class="nav-tab" onclick="switchTab(3)">History</button>
    </div>
  </div>

  <main class="content">
    <!-- TAB 0: ENGINE -->
    <section class="pane active" id="pane-0">
      <div class="card">
        <div class="mode-grid">
          <button class="mode-btn live-sel" id="cardLive" onclick="selectEngineMode('live')"><span class="live-dot"></span>Live</button>
          <button class="mode-btn" id="cardCloud" onclick="selectEngineMode('cloud')">Cloud</button>
          <button class="mode-btn local-sel" id="cardLocal" onclick="selectEngineMode('local')">Offline</button>
        </div>

        <div class="row" style="margin-top:10px;padding-top:10px;padding-bottom:0;border-top:1px solid rgba(255,255,255,0.06)">
          <span class="row-title">Language</span>
          <div class="pill-group">
            <button class="pill-opt" data-lang="en" onclick="setLanguage('en')">English</button>
            <button class="pill-opt" data-lang="hinglish" onclick="setLanguage('hinglish')">Hinglish</button>
            <button class="pill-opt" data-lang="hi" onclick="setLanguage('hi')">Hindi</button>
            <button class="pill-opt" data-lang="auto" onclick="setLanguage('auto')">Auto</button>
          </div>
        </div>
      </div>

      <div class="card">
        <div class="card-head">
          <span class="card-label">Provider</span>
          <button class="text-link" id="btnGetKey" onclick="openKeyPortal()">Get Key ↗</button>
        </div>

        <div class="provider-grid">
          <button class="prov-chip" data-prov="groq" onclick="selectProvider('groq')"><span class="prov-dot"></span><span>Groq</span></button>
          <button class="prov-chip" data-prov="gemini" onclick="selectProvider('gemini')"><span class="prov-dot"></span><span>Gemini</span></button>
          <button class="prov-chip" data-prov="openai" onclick="selectProvider('openai')"><span class="prov-dot"></span><span>GPT</span></button>
          <button class="prov-chip" data-prov="anthropic" onclick="selectProvider('anthropic')"><span class="prov-dot"></span><span>Claude</span></button>
          <button class="prov-chip" data-prov="xai" onclick="selectProvider('xai')"><span class="prov-dot"></span><span>Grok</span></button>
          <button class="prov-chip" data-prov="nvidia" onclick="selectProvider('nvidia')"><span class="prov-dot"></span><span>NVIDIA</span></button>
          <button class="prov-chip" data-prov="kimi" onclick="selectProvider('kimi')"><span class="prov-dot"></span><span>Kimi</span></button>
          <button class="prov-chip" data-prov="custom" onclick="selectProvider('custom')"><span class="prov-dot"></span><span>Custom</span></button>
        </div>

        <div class="custom-endpoint-row" id="customEndpointRow">
          <div class="input-box" style="height:33px">
            <input
              type="text"
              id="customBaseUrlInput"
              placeholder="Base URL"
              spellcheck="false"
              oninput="state.custom_base_url = this.value.trim()"
            />
          </div>
          <div class="input-box" style="height:33px">
            <input
              type="text"
              id="customModelInput"
              placeholder="Model"
              spellcheck="false"
              oninput="state.custom_model = this.value.trim()"
            />
          </div>
        </div>

        <div class="key-row">
          <div class="input-box">
            <input
              type="password"
              id="apiKeyInput"
              placeholder="API Key"
              autocomplete="off"
              spellcheck="false"
              oninput="onKeyInputChanged()"
              onkeydown="if(event.key==='Enter'){applyApiKey();}"
            />
            <button class="mini-btn" onclick="pasteFromClipboard()">Paste</button>
            <button class="mini-btn" id="btnReveal" onclick="toggleRevealKey()">Show</button>
          </div>
          <button class="btn-primary" id="btnApplyKey" onclick="applyApiKey()">Apply</button>
        </div>

        <div class="key-feedback" id="keyFeedback"><span id="keyStatusMsg"></span></div>
      </div>

      <div class="card">
        <div class="card-head">
          <span class="row-title">Offline Model</span>
          <button class="text-link" onclick="switchTab(1)">Manage →</button>
        </div>
        <div class="pill-group" style="display:grid;grid-template-columns:repeat(5,1fr);width:100%">
          <button class="pill-opt" data-model="tiny" onclick="setLocalModel('tiny')">Tiny</button>
          <button class="pill-opt" data-model="base" onclick="setLocalModel('base')">Base</button>
          <button class="pill-opt" data-model="small" onclick="setLocalModel('small')">Small</button>
          <button class="pill-opt" data-model="distil-large-v3" onclick="setLocalModel('distil-large-v3')">Large</button>
          <button class="pill-opt" data-model="parakeet-tdt-0.6b-v3" onclick="setLocalModel('parakeet-tdt-0.6b-v3')">Parakeet</button>
        </div>
      </div>
    </section>

    <!-- TAB 1: OFFLINE MODELS -->
    <section class="pane" id="pane-1">
      <div class="card">
        <div class="row" style="padding:0">
          <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
            <span class="row-title">Storage</span>
            <span class="storage-pill" id="modelsTotalBadge">0 MB used</span>
            <span class="storage-pill" id="gpuAccelBadge" style="color:#7dd3fc;border-color:rgba(56,189,248,0.28)">GPU</span>
          </div>
          <button class="icon-btn btn-danger-3d" id="btnDeleteAllModels" style="display:none" onclick="deleteAllModels()">Delete All</button>
        </div>
      </div>

      <div id="modelsList" style="display:flex;flex-direction:column;gap:9px"></div>
    </section>

    <!-- TAB 2: SETTINGS -->
    <section class="pane" id="pane-2">
      <div class="card">
        <div class="row">
          <span class="row-title">Remove Filler Words</span>
          <button class="switch" id="swFillers" onclick="toggleBool('remove_fillers', 'swFillers')"></button>
        </div>

        <div class="row">
          <span class="row-title">Smart Punctuation</span>
          <button class="switch" id="swSmartFmt" onclick="toggleBool('smart_formatting', 'swSmartFmt')"></button>
        </div>

        <div class="row">
          <span class="row-title">Style</span>
          <div class="pill-group">
            <button class="pill-opt" data-style="clean" onclick="setStyleMode('clean')">Natural</button>
            <button class="pill-opt" data-style="polished" onclick="setStyleMode('polished')">Polished</button>
            <button class="pill-opt" data-style="raw" onclick="setStyleMode('raw')">Raw</button>
          </div>
        </div>

        <div class="row">
          <span class="row-title">Custom Words</span>
          <div class="input-box" style="max-width:220px;height:32px">
            <input
              type="text"
              id="dictInput"
              style="font-family:inherit"
              placeholder="Add words"
              oninput="state.custom_dictionary = this.value"
              onkeydown="if(event.key==='Enter'){saveAllSettings(true);}"
            />
          </div>
        </div>
      </div>

      <div class="card">
        <div class="row">
          <span class="row-title">Shortcut</span>
          <div class="pill-group">
            <button class="pill-opt" data-hk="hybrid" onclick="setHotkeyMode('hybrid')">Hybrid</button>
            <button class="pill-opt" data-hk="toggle" onclick="setHotkeyMode('toggle')">Toggle</button>
            <button class="pill-opt" data-hk="hold" onclick="setHotkeyMode('hold')">Hold</button>
          </div>
        </div>

        <div class="row">
          <span class="row-title">Compute</span>
          <div class="pill-group">
            <button class="pill-opt" data-dev="auto" onclick="setLocalDevice('auto')">GPU</button>
            <button class="pill-opt" data-dev="cpu" onclick="setLocalDevice('cpu')">CPU</button>
          </div>
        </div>

        <div class="row">
          <span class="row-title">Microphone</span>
          <select class="clean-select" id="micSelect" onfocus="refreshMicrophones()" onchange="onMicChanged()"></select>
        </div>

        <div class="row">
          <span class="row-title">Restore Clipboard</span>
          <button class="switch" id="swClipboard" onclick="toggleBool('restore_clipboard', 'swClipboard')"></button>
        </div>

        <div class="row">
          <span class="row-title">Dictation Sounds</span>
          <button class="switch" id="swCues" onclick="toggleBool('sound_cues', 'swCues')"></button>
        </div>

        <div class="row">
          <span class="row-title">Launch at Startup</span>
          <button class="switch" id="swStartup" onclick="toggleStartup()"></button>
        </div>

        <div class="row">
          <span class="row-title">Auto-Check Updates</span>
          <button class="switch" id="swAutoUpdate" onclick="toggleBool('auto_check_updates', 'swAutoUpdate')"></button>
        </div>
      </div>
    </section>

    <!-- TAB 3: HISTORY -->
    <section class="pane" id="pane-3">
      <div id="historyContainer" style="display:flex;flex-direction:column;gap:8px"></div>
    </section>
  </main>

  <footer class="footer">
    <div class="kbd-hint">
      <kbd>Alt</kbd> + <kbd>X</kbd>
      <span style="opacity:0.35;margin:0 2px">•</span>
      <span id="appVerLabel">v1.8.0</span>
      <button class="text-link" id="btnCheckUpdate" style="margin-left:3px" onclick="handleUpdateClick()">Check Update</button>
    </div>
    <button class="btn-primary" id="btnSaveAll" style="height:33px;padding:0 17px" onclick="saveAllSettings(true)">Save</button>
  </footer>
</div>

<script>
  let audioCtx = null;
  let modelsPollTimer = null;
  let lastDownloadingIds = new Set();
  let pendingLiveAfterKey = false;

  const PROVIDERS = {
    groq: { badge: "Groq", portalUrl: "https://console.groq.com/keys" },
    gemini: { badge: "Gemini", portalUrl: "https://aistudio.google.com/apikey" },
    openai: { badge: "GPT", portalUrl: "https://platform.openai.com/api-keys" },
    anthropic: { badge: "Claude", portalUrl: "https://console.anthropic.com/settings/keys" },
    xai: { badge: "Grok", portalUrl: "https://console.x.ai/" },
    nvidia: { badge: "NVIDIA", portalUrl: "https://build.nvidia.com/explore/discover" },
    kimi: { badge: "Kimi", portalUrl: "https://platform.moonshot.ai/console/api-keys" },
    custom: { badge: "Custom", portalUrl: "https://openrouter.ai/keys" }
  };

  let state = {
    engine_mode: "local",
    cloud_provider: "groq",
    api_keys: {},
    custom_base_url: "https://openrouter.ai/api/v1",
    custom_model: "",
    local_model_size: "base",
    local_device: "auto",
    accelerator: null,
    language: "en",
    hotkey_mode: "hybrid",
    remove_fillers: true,
    smart_formatting: true,
    style_mode: "clean",
    custom_dictionary: "",
    restore_clipboard: true,
    sound_cues: true,
    ui_sounds: true,
    auto_check_updates: true,
    input_device: null,
    input_device_name: "",
    startup: false,
    version: "1.8.0",
    ready_update: null,
    models_info: null,
    history: []
  };

  // Subtle 3D specular spotlight tracking on cards
  document.addEventListener("pointermove", (e) => {
    const cards = document.querySelectorAll(".card, .model-row");
    for (const c of cards) {
      const r = c.getBoundingClientRect();
      if (r.width === 0) continue;
      c.style.setProperty("--mx", `${e.clientX - r.left}px`);
      c.style.setProperty("--my", `${e.clientY - r.top}px`);
    }
  });

  function getCtx() {
    if (!audioCtx) {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (AC) audioCtx = new AC();
    }
    if (audioCtx && audioCtx.state === "suspended") audioCtx.resume();
    return audioCtx;
  }

  function uiTone(kind) {
    if (!state.ui_sounds && kind !== "unmute") return;
    try {
      const ctx = getCtx();
      if (!ctx) return;
      const now = ctx.currentTime;

      if (kind === "press" || kind === "unmute") {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.type = "triangle";
        osc.frequency.setValueAtTime(1350, now);
        osc.frequency.exponentialRampToValueAtTime(340, now + 0.016);
        gain.gain.setValueAtTime(0.13, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.018);
        osc.connect(gain).connect(ctx.destination);
        osc.start(now);
        osc.stop(now + 0.02);
      } else if (kind === "tab") {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.type = "sine";
        osc.frequency.setValueAtTime(920, now);
        osc.frequency.exponentialRampToValueAtTime(560, now + 0.013);
        gain.gain.setValueAtTime(0.08, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.015);
        osc.connect(gain).connect(ctx.destination);
        osc.start(now);
        osc.stop(now + 0.016);
      } else if (kind === "toggleOn") {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.type = "sine";
        osc.frequency.setValueAtTime(540, now);
        osc.frequency.setValueAtTime(810, now + 0.016);
        gain.gain.setValueAtTime(0.09, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.042);
        osc.connect(gain).connect(ctx.destination);
        osc.start(now);
        osc.stop(now + 0.045);
      } else if (kind === "toggleOff") {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.type = "sine";
        osc.frequency.setValueAtTime(680, now);
        osc.frequency.setValueAtTime(460, now + 0.015);
        gain.gain.setValueAtTime(0.08, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.038);
        osc.connect(gain).connect(ctx.destination);
        osc.start(now);
        osc.stop(now + 0.04);
      } else if (kind === "apply") {
        [698.46, 1046.5].forEach((freq, idx) => {
          const osc = ctx.createOscillator();
          const gain = ctx.createGain();
          osc.type = "sine";
          osc.frequency.setValueAtTime(freq, now + idx * 0.018);
          gain.gain.setValueAtTime(0.09, now + idx * 0.018);
          gain.gain.exponentialRampToValueAtTime(0.001, now + 0.13);
          osc.connect(gain).connect(ctx.destination);
          osc.start(now + idx * 0.018);
          osc.stop(now + 0.135);
        });
      } else if (kind === "delete") {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.type = "triangle";
        osc.frequency.setValueAtTime(420, now);
        osc.frequency.exponentialRampToValueAtTime(170, now + 0.055);
        gain.gain.setValueAtTime(0.11, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.06);
        osc.connect(gain).connect(ctx.destination);
        osc.start(now);
        osc.stop(now + 0.065);
      } else if (kind === "error") {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.type = "sine";
        osc.frequency.setValueAtTime(240, now);
        osc.frequency.setValueAtTime(185, now + 0.035);
        gain.gain.setValueAtTime(0.11, now);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.085);
        osc.connect(gain).connect(ctx.destination);
        osc.start(now);
        osc.stop(now + 0.09);
      }
    } catch (e) {}
  }

  function switchTab(idx, silent = false) {
    if (!silent) uiTone("tab");
    document.getElementById("navIndicator").style.transform = `translateX(${idx * 100}%)`;
    document.querySelectorAll(".nav-tab").forEach((b, i) => b.classList.toggle("active", i === idx));
    document.querySelectorAll(".pane").forEach((p, i) => p.classList.toggle("active", i === idx));
    if (idx === 1 && window.pywebview && window.pywebview.api) {
      refreshModels();
    }
    if (idx === 3 && window.pywebview && window.pywebview.api) {
      window.pywebview.api.get_state().then(s => {
        state.history = s.history || [];
        renderHistory();
      });
    }
  }

  function getProviderKey(prov) {
    const p = prov || state.cloud_provider;
    return ((state.api_keys && state.api_keys[p]) || "").trim();
  }

  function syncKeyInputFromProvider() {
    const spec = PROVIDERS[state.cloud_provider] || PROVIDERS.groq;
    const inp = document.getElementById("apiKeyInput");
    inp.value = getProviderKey(state.cloud_provider);
    inp.placeholder = `${spec.badge} API Key`;
    document.getElementById("customBaseUrlInput").value = state.custom_base_url || "";
    document.getElementById("customModelInput").value = state.custom_model || "";
  }

  function renderUI() {
    const spec = PROVIDERS[state.cloud_provider] || PROVIDERS.groq;
    const dot = document.getElementById("headerDot");
    const txt = document.getElementById("headerModeText");
    const langSuffix = state.language === "hinglish" ? " • Hinglish" : "";
    if (state.engine_mode === "live") {
      dot.className = "status-dot live";
      txt.textContent = "Gemini Live" + langSuffix;
    } else if (state.engine_mode === "cloud") {
      dot.className = "status-dot cloud";
      txt.textContent = spec.badge + langSuffix;
    } else {
      dot.className = "status-dot";
      txt.textContent = "Offline" + langSuffix;
    }

    document.getElementById("soundSvgOn").style.display = state.ui_sounds ? "block" : "none";
    document.getElementById("soundSvgOff").style.display = state.ui_sounds ? "none" : "block";
    document.getElementById("soundLabel").textContent = state.ui_sounds ? "Sound" : "Muted";

    document.getElementById("cardLive").classList.toggle("selected", state.engine_mode === "live");
    document.getElementById("cardCloud").classList.toggle("selected", state.engine_mode === "cloud");
    document.getElementById("cardLocal").classList.toggle("selected", state.engine_mode === "local");

    document.querySelectorAll("[data-prov]").forEach(el => {
      const p = el.dataset.prov;
      el.classList.toggle("active", p === state.cloud_provider);
      el.classList.toggle("has-key", !!getProviderKey(p));
    });

    document.getElementById("customEndpointRow").classList.toggle("visible", state.cloud_provider === "custom");

    document.querySelectorAll("[data-model]").forEach(el =>
      el.classList.toggle("active", el.dataset.model === state.local_model_size)
    );
    document.querySelectorAll("[data-lang]").forEach(el =>
      el.classList.toggle("active", el.dataset.lang === state.language)
    );
    document.querySelectorAll("[data-style]").forEach(el =>
      el.classList.toggle("active", el.dataset.style === state.style_mode)
    );
    document.querySelectorAll("[data-hk]").forEach(el =>
      el.classList.toggle("active", el.dataset.hk === state.hotkey_mode)
    );
    document.querySelectorAll("[data-dev]").forEach(el => {
      const isCpu = state.local_device === "cpu";
      el.classList.toggle("active", isCpu ? el.dataset.dev === "cpu" : el.dataset.dev === "auto");
    });

    const gpuBadge = document.getElementById("gpuAccelBadge");
    if (gpuBadge) {
      const acc = state.accelerator;
      if (acc && acc.tier === "dedicated") {
        gpuBadge.textContent = `dGPU • ${acc.short_name}`;
        gpuBadge.style.color = "#6ee7b7";
        gpuBadge.style.borderColor = "rgba(52, 211, 153, 0.34)";
      } else if (acc && acc.tier === "integrated") {
        gpuBadge.textContent = `iGPU • ${acc.short_name}`;
        gpuBadge.style.color = "#7dd3fc";
        gpuBadge.style.borderColor = "rgba(56, 189, 248, 0.32)";
      } else {
        gpuBadge.textContent = "CPU";
        gpuBadge.style.color = "var(--text-secondary)";
        gpuBadge.style.borderColor = "rgba(255, 255, 255, 0.10)";
      }
    }

    document.getElementById("swFillers").classList.toggle("on", !!state.remove_fillers);
    document.getElementById("swSmartFmt").classList.toggle("on", !!state.smart_formatting);
    document.getElementById("swClipboard").classList.toggle("on", !!state.restore_clipboard);
    document.getElementById("swCues").classList.toggle("on", !!state.sound_cues);
    document.getElementById("swStartup").classList.toggle("on", !!state.startup);
    document.getElementById("swAutoUpdate").classList.toggle("on", state.auto_check_updates !== false);

    document.getElementById("appVerLabel").textContent = `v${state.version || "1.8.0"}`;
    const upBtn = document.getElementById("btnCheckUpdate");
    if (state.ready_update && state.ready_update.tag_name) {
      upBtn.textContent = `Update ${state.ready_update.tag_name}`;
      upBtn.style.color = "var(--green)";
      upBtn.style.fontWeight = "600";
    } else if (!upBtn.dataset.busy) {
      upBtn.textContent = "Check Update";
      upBtn.style.color = "";
      upBtn.style.fontWeight = "";
    }

    const dicEl = document.getElementById("dictInput");
    if (document.activeElement !== dicEl) {
      dicEl.value = state.custom_dictionary || "";
    }
    if (state.models_info) {
      renderModels(state.models_info);
    }
    renderHistory();
  }

  function renderModels(info) {
    if (!info || !Array.isArray(info.models)) return;
    document.getElementById("modelsTotalBadge").textContent = `${info.total_label || "0 MB"} used`;
    const delAllBtn = document.getElementById("btnDeleteAllModels");
    delAllBtn.style.display = (info.total_bytes > 0 || info.downloaded_count > 0) ? "inline-flex" : "none";

    const list = document.getElementById("modelsList");
    list.innerHTML = "";

    const activeDl = new Set();
    info.models.forEach(m => {
      if (m.downloading) activeDl.add(m.id);
      if (lastDownloadingIds.has(m.id) && !m.downloading) {
        if (m.downloaded) uiTone("apply");
        else if (m.error) uiTone("error");
      }

      const row = document.createElement("div");
      row.className = "model-row" + (m.active && m.downloaded ? " is-active" : "");

      const left = document.createElement("div");
      left.className = "model-left";
      const orb = document.createElement("span");
      orb.className = "model-orb" + (m.downloading ? " busy" : (m.downloaded ? " ready" : ""));
      const name = document.createElement("span");
      name.className = "model-name";
      name.textContent = m.label;
      const size = document.createElement("span");
      size.className = "size-badge";
      size.textContent = m.size_label;
      left.appendChild(orb);
      left.appendChild(name);
      left.appendChild(size);

      const actions = document.createElement("div");
      actions.className = "model-actions";

      if (m.downloading) {
        const wrap = document.createElement("div");
        wrap.className = "dl-wrap";
        const track = document.createElement("div");
        track.className = "dl-track";
        const fill = document.createElement("div");
        fill.className = "dl-fill";
        fill.style.width = `${Math.max(4, m.progress || 0)}%`;
        track.appendChild(fill);
        const pct = document.createElement("span");
        pct.className = "dl-pct";
        pct.textContent = `${m.progress || 0}%`;
        wrap.appendChild(track);
        wrap.appendChild(pct);
        actions.appendChild(wrap);
      } else {
        if (m.error) {
          const err = document.createElement("span");
          err.className = "model-err";
          err.textContent = m.error;
          actions.appendChild(err);
        }
        if (m.downloaded) {
          const useBtn = document.createElement("button");
          useBtn.className = "icon-btn " + (m.active ? "btn-active-3d" : "");
          useBtn.textContent = m.active ? "Active" : "Use";
          useBtn.onclick = () => {
            if (!m.active) setLocalModel(m.id);
          };
          actions.appendChild(useBtn);

          const delBtn = document.createElement("button");
          delBtn.className = "icon-btn btn-danger-3d";
          delBtn.textContent = "Delete";
          delBtn.onclick = () => deleteModel(m.id, delBtn);
          actions.appendChild(delBtn);
        } else {
          if (m.has_files) {
            const delBtn = document.createElement("button");
            delBtn.className = "icon-btn btn-danger-3d";
            delBtn.textContent = "Delete";
            delBtn.onclick = () => deleteModel(m.id, delBtn);
            actions.appendChild(delBtn);
          }
          const dlBtn = document.createElement("button");
          dlBtn.className = "icon-btn btn-accent-3d";
          dlBtn.textContent = "Download";
          dlBtn.onclick = () => downloadModel(m.id);
          actions.appendChild(dlBtn);
        }
      }

      row.appendChild(left);
      row.appendChild(actions);
      list.appendChild(row);
    });

    lastDownloadingIds = activeDl;
    if (activeDl.size > 0 && !modelsPollTimer) {
      modelsPollTimer = setInterval(refreshModels, 350);
    } else if (activeDl.size === 0 && modelsPollTimer) {
      clearInterval(modelsPollTimer);
      modelsPollTimer = null;
    }
  }

  async function refreshModels() {
    if (!window.pywebview || !window.pywebview.api) return;
    try {
      const info = await window.pywebview.api.get_offline_models();
      state.models_info = info;
      renderModels(info);
    } catch (e) {}
  }

  async function downloadModel(modelId) {
    uiTone("press");
    if (!window.pywebview || !window.pywebview.api) return;
    await window.pywebview.api.download_offline_model(modelId);
    await refreshModels();
  }

  async function deleteModel(modelId, btn) {
    uiTone("delete");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "…";
    }
    if (!window.pywebview || !window.pywebview.api) return;
    const res = await window.pywebview.api.delete_offline_model(modelId);
    if (res && res.state) {
      state.local_model_size = res.state.local_model_size;
      state.engine_mode = res.state.engine_mode;
    }
    state.models_info = res && res.models ? res.models : state.models_info;
    renderUI();
    if (res && !res.ok) uiTone("error");
  }

  async function deleteAllModels() {
    uiTone("delete");
    const btn = document.getElementById("btnDeleteAllModels");
    btn.disabled = true;
    btn.textContent = "…";
    try {
      const res = await window.pywebview.api.delete_all_offline_models();
      if (res && res.state) {
        state.local_model_size = res.state.local_model_size;
        state.engine_mode = res.state.engine_mode;
      }
      state.models_info = res && res.models ? res.models : state.models_info;
      renderUI();
    } finally {
      btn.disabled = false;
      btn.textContent = "Delete All";
    }
  }

  function renderHistory() {
    const box = document.getElementById("historyContainer");
    if (!state.history || state.history.length === 0) {
      box.innerHTML = `<div class="empty-state">No history yet.</div>`;
      return;
    }
    box.innerHTML = "";
    const top = document.createElement("div");
    top.className = "hist-head";
    const cnt = document.createElement("span");
    cnt.className = "hist-count";
    cnt.textContent = `${state.history.length} recent`;
    const clr = document.createElement("button");
    clr.className = "icon-btn";
    clr.textContent = "Clear";
    clr.onclick = async () => {
      uiTone("delete");
      if (window.pywebview && window.pywebview.api) {
        await window.pywebview.api.clear_history();
      }
      state.history = [];
      renderHistory();
    };
    top.appendChild(cnt);
    top.appendChild(clr);
    box.appendChild(top);

    state.history.slice(0, 25).forEach(item => {
      const div = document.createElement("div");
      div.className = "hist-item";
      const left = document.createElement("div");
      left.style.flex = "1";
      const meta = document.createElement("div");
      meta.className = "hist-meta";
      meta.textContent = `${item.timestamp || ""} • ${item.mode || ""}`;
      const body = document.createElement("div");
      body.className = "hist-text";
      body.textContent = item.cleaned || "";
      left.appendChild(meta);
      left.appendChild(body);

      const btn = document.createElement("button");
      btn.className = "icon-btn";
      btn.textContent = "Copy";
      btn.onclick = async () => {
        uiTone("press");
        await window.pywebview.api.copy_text(item.cleaned || "");
        btn.textContent = "Copied";
        setTimeout(() => { btn.textContent = "Copy"; }, 1000);
      };
      div.appendChild(left);
      div.appendChild(btn);
      box.appendChild(div);
    });
  }

  function setFeedback(msg, kind = "") {
    const box = document.getElementById("keyFeedback");
    box.className = kind ? `key-feedback ${kind}` : "key-feedback";
    document.getElementById("keyStatusMsg").textContent = msg || "";
  }

  function captureCurrentKeyInput() {
    const val = document.getElementById("apiKeyInput").value.trim();
    if (!state.api_keys) state.api_keys = {};
    state.api_keys[state.cloud_provider] = val;
    return val;
  }

  function onKeyInputChanged() {
    captureCurrentKeyInput();
    renderUI();
    setFeedback("");
  }

  function selectProvider(prov) {
    captureCurrentKeyInput();
    uiTone("tab");
    state.cloud_provider = prov;
    syncKeyInputFromProvider();
    renderUI();
    setFeedback(getProviderKey(prov) ? "Key saved" : "", getProviderKey(prov) ? "ok" : "");
  }

  async function selectEngineMode(mode) {
    captureCurrentKeyInput();
    if (mode === "live" && !getProviderKey("gemini")) {
      uiTone("error");
      pendingLiveAfterKey = true;
      state.cloud_provider = "gemini";
      syncKeyInputFromProvider();
      renderUI();
      setFeedback("Enter Gemini API key", "err");
      document.getElementById("apiKeyInput").focus();
      return;
    }
    if (mode === "cloud" && !getProviderKey(state.cloud_provider)) {
      uiTone("error");
      setFeedback("Enter an API key first", "err");
      document.getElementById("apiKeyInput").focus();
      return;
    }
    pendingLiveAfterKey = false;
    uiTone("press");
    state.engine_mode = mode;
    renderUI();
    await saveAllSettings(false);
  }

  async function pasteFromClipboard() {
    uiTone("press");
    if (!window.pywebview) return;
    const clip = await window.pywebview.api.read_clipboard();
    if (clip) {
      const inp = document.getElementById("apiKeyInput");
      inp.value = clip.trim();
      captureCurrentKeyInput();
      renderUI();
      setFeedback("");
    }
  }

  function toggleRevealKey() {
    uiTone("tab");
    const inp = document.getElementById("apiKeyInput");
    const btn = document.getElementById("btnReveal");
    if (inp.type === "password") {
      inp.type = "text";
      btn.textContent = "Hide";
    } else {
      inp.type = "password";
      btn.textContent = "Show";
    }
  }

  function openKeyPortal() {
    uiTone("press");
    const spec = PROVIDERS[state.cloud_provider] || PROVIDERS.groq;
    window.pywebview.api.open_url(spec.portalUrl);
  }

  async function applyApiKey() {
    const keyVal = captureCurrentKeyInput();
    state.custom_base_url = document.getElementById("customBaseUrlInput").value.trim() || "https://openrouter.ai/api/v1";
    state.custom_model = document.getElementById("customModelInput").value.trim();
    if (!keyVal) {
      uiTone("error");
      setFeedback("Enter an API key", "err");
      document.getElementById("apiKeyInput").focus();
      return;
    }

    uiTone("press");
    const btn = document.getElementById("btnApplyKey");
    btn.disabled = true;
    btn.textContent = "…";
    setFeedback("");

    const preserveLive = (
      state.cloud_provider === "gemini" &&
      (state.engine_mode === "live" || pendingLiveAfterKey)
    );

    try {
      const res = await window.pywebview.api.verify_and_apply_key(
        state.cloud_provider,
        keyVal,
        state.custom_base_url,
        state.custom_model,
        preserveLive
      );
      if (res.ok) {
        state.engine_mode = preserveLive ? "live" : "cloud";
        pendingLiveAfterKey = false;
        renderUI();
        uiTone("apply");
        btn.textContent = "Applied";
        setFeedback(res.message || "Active", "ok");
        setTimeout(() => { btn.textContent = "Apply"; btn.disabled = false; }, 1100);
      } else {
        uiTone("error");
        btn.textContent = "Apply";
        btn.disabled = false;
        setFeedback(res.message || "Invalid key", "err");
      }
    } catch (err) {
      btn.textContent = "Apply";
      btn.disabled = false;
      uiTone("error");
      setFeedback("Connection error", "err");
    }
  }

  function toggleUiSounds() {
    const turningOn = !state.ui_sounds;
    state.ui_sounds = turningOn;
    if (turningOn) uiTone("unmute");
    renderUI();
    saveAllSettings(false);
  }

  function toggleBool(key, elId) {
    state[key] = !state[key];
    uiTone(state[key] ? "toggleOn" : "toggleOff");
    renderUI();
    saveAllSettings(false);
  }

  async function toggleStartup() {
    state.startup = !state.startup;
    uiTone(state.startup ? "toggleOn" : "toggleOff");
    renderUI();
    await window.pywebview.api.set_startup(state.startup);
  }

  function setLocalModel(m) {
    uiTone("tab");
    state.local_model_size = m;
    if (state.models_info && Array.isArray(state.models_info.models)) {
      state.models_info.models.forEach(item => { item.active = (item.id === m); });
    }
    renderUI();
    saveAllSettings(false);
  }

  function setLanguage(l) {
    uiTone("tab");
    state.language = l;
    renderUI();
    saveAllSettings(false);
  }

  function setStyleMode(s) {
    uiTone("tab");
    state.style_mode = s;
    renderUI();
    saveAllSettings(false);
  }

  function setHotkeyMode(h) {
    uiTone("tab");
    state.hotkey_mode = h;
    renderUI();
    saveAllSettings(false);
  }

  async function setLocalDevice(dev) {
    uiTone("tab");
    state.local_device = dev;
    renderUI();
    await saveAllSettings(false);
    if (window.pywebview && window.pywebview.api) {
      const fresh = await window.pywebview.api.get_state();
      state.accelerator = fresh.accelerator;
      renderUI();
    }
  }

  async function refreshMicrophones() {
    if (!window.pywebview || !window.pywebview.api) return;
    try {
      const mics = await window.pywebview.api.get_microphones();
      const sel = document.getElementById("micSelect");
      sel.innerHTML = "";
      let matched = false;
      mics.forEach(([id, name]) => {
        const opt = document.createElement("option");
        opt.value = id === null ? "" : String(id);
        opt.dataset.micName = id === null ? "" : name;
        opt.textContent = name;
        if (
          (id === null && state.input_device === null && !state.input_device_name) ||
          (state.input_device_name && name.toLowerCase() === state.input_device_name.toLowerCase()) ||
          (!matched && id !== null && id === state.input_device)
        ) {
          opt.selected = true;
          matched = true;
        }
        sel.appendChild(opt);
      });
      if (!matched && sel.options.length > 0) {
        sel.options[0].selected = true;
      }
    } catch (e) {}
  }

  function onMicChanged() {
    uiTone("tab");
    const sel = document.getElementById("micSelect");
    const opt = sel.options[sel.selectedIndex];
    state.input_device = sel.value === "" ? null : parseInt(sel.value, 10);
    state.input_device_name = (opt && opt.dataset.micName) ? opt.dataset.micName : "";
    saveAllSettings(false);
  }

  async function handleUpdateClick() {
    if (!window.pywebview || !window.pywebview.api) return;
    const btn = document.getElementById("btnCheckUpdate");
    if (btn.dataset.busy === "1") return;

    if (state.ready_update && state.ready_update.installer_path) {
      uiTone("apply");
      await window.pywebview.api.prompt_and_install_update(
        state.ready_update.tag_name,
        state.ready_update.installer_path
      );
      return;
    }

    uiTone("press");
    btn.dataset.busy = "1";
    btn.textContent = "Checking…";
    try {
      const res = await window.pywebview.api.check_update_now();
      delete btn.dataset.busy;
      if (res && res.status === "ready") {
        state.ready_update = res;
        uiTone("apply");
        renderUI();
        await window.pywebview.api.prompt_and_install_update(res.tag_name, res.installer_path);
      } else if (res && res.status === "up_to_date") {
        btn.textContent = "Up to date ✓";
        setTimeout(() => renderUI(), 1600);
      } else {
        btn.textContent = "Offline";
        setTimeout(() => renderUI(), 1600);
      }
    } catch (e) {
      delete btn.dataset.busy;
      renderUI();
    }
  }

  async function saveAllSettings(explicitClick = false) {
    captureCurrentKeyInput();
    state.custom_dictionary = document.getElementById("dictInput").value.trim();
    state.custom_base_url = document.getElementById("customBaseUrlInput").value.trim() || "https://openrouter.ai/api/v1";
    state.custom_model = document.getElementById("customModelInput").value.trim();

    if (explicitClick && getProviderKey(state.cloud_provider) && state.engine_mode === "local") {
      state.engine_mode = "cloud";
    }

    if (window.pywebview && window.pywebview.api) {
      await window.pywebview.api.save_state(state);
    }
    renderUI();

    if (explicitClick) {
      uiTone("apply");
      const btn = document.getElementById("btnSaveAll");
      btn.textContent = "Saved";
      setTimeout(() => { btn.textContent = "Save"; }, 1000);
    }
  }

  window.addEventListener("pywebviewready", async () => {
    const initial = await window.pywebview.api.get_state();
    Object.assign(state, initial);
    if (!state.api_keys) state.api_keys = {};
    syncKeyInputFromProvider();
    renderUI();
    if (initial.initial_tab) {
      switchTab(initial.initial_tab, true);
    }
    if (getProviderKey(state.cloud_provider) && state.engine_mode === "cloud") {
      setFeedback("Active", "ok");
    } else {
      setFeedback("");
    }

    await refreshMicrophones();
    await refreshModels();

    if (state.auto_check_updates !== false && !state.ready_update) {
      window.pywebview.api.check_update_silent_if_standalone().then(res => {
        if (res && res.status === "ready") {
          state.ready_update = res;
          renderUI();
          window.pywebview.api.prompt_and_install_update(res.tag_name, res.installer_path);
        }
      }).catch(() => {});
    }
  });
</script>
</body>
</html>
"""


class _SettingsJsApi:
    def __init__(
        self,
        config_mgr: ConfigManager,
        initial_tab: int = 0,
        models_dir: Path = MODELS_DIR,
    ) -> None:
        self.config_mgr = config_mgr
        self.initial_tab = initial_tab
        self.models_dir = models_dir
        self._updater = UpdateManager(current_version=__version__, updates_dir=UPDATES_DIR)
        self._model_mgr = OfflineModelManager(
            models_dir=models_dir,
            on_unload_requested=lambda: signal_named_event(UNLOAD_MODEL_EVENT_NAME),
        )

    def _find_cached_ready_update(self) -> dict[str, str] | None:
        try:
            if not UPDATES_DIR.exists():
                return None
            for exe in sorted(UPDATES_DIR.glob("WinFlow-Setup-v*.exe"), reverse=True):
                tag = exe.stem.replace("WinFlow-Setup-", "")
                from .updater import is_newer_version, verify_installer_file

                if is_newer_version(tag, __version__) and verify_installer_file(exe):
                    return {"tag_name": tag, "installer_path": str(exe)}
        except Exception:
            pass
        return None

    def get_state(self) -> dict[str, Any]:
        cfg = self.config_mgr.load()
        return {
            "engine_mode": cfg.engine_mode,
            "cloud_provider": cfg.cloud_provider,
            "api_keys": dict(cfg.api_keys),
            "custom_base_url": cfg.custom_base_url,
            "custom_model": cfg.custom_model,
            "local_model_size": cfg.local_model_size,
            "local_device": cfg.local_device,
            "accelerator": get_accelerator_summary(cfg.local_device),
            "language": cfg.language,
            "hotkey_mode": cfg.hotkey_mode,
            "remove_fillers": cfg.remove_fillers,
            "smart_formatting": cfg.smart_formatting,
            "style_mode": cfg.style_mode,
            "custom_dictionary": cfg.custom_dictionary,
            "restore_clipboard": cfg.restore_clipboard,
            "sound_cues": cfg.sound_cues,
            "ui_sounds": cfg.ui_sounds,
            "auto_check_updates": cfg.auto_check_updates,
            "input_device": cfg.input_device,
            "input_device_name": cfg.input_device_name,
            "startup": is_startup_enabled(),
            "version": __version__,
            "ready_update": self._find_cached_ready_update(),
            "models_info": self._model_mgr.get_models_snapshot(cfg.local_model_size),
            "history": cfg.history,
            "initial_tab": self.initial_tab,
        }

    def get_offline_models(self) -> dict[str, Any]:
        cfg = self.config_mgr.load()
        return self._model_mgr.get_models_snapshot(cfg.local_model_size)

    def download_offline_model(self, model_id: str) -> dict[str, Any]:
        return self._model_mgr.start_download(model_id)

    def _reconcile_active_after_delete(self) -> dict[str, str]:
        cfg = self.config_mgr.load()
        updates: dict[str, Any] = {}
        if not is_model_downloaded(cfg.local_model_size, self.models_dir):
            fallback = next(
                (mid for mid in OFFLINE_MODEL_ORDER if is_model_downloaded(mid, self.models_dir)),
                None,
            )
            if fallback:
                updates["local_model_size"] = fallback
            elif cfg.engine_mode == "local" and cfg.get_api_key():
                updates["engine_mode"] = "cloud"
        if updates:
            self.config_mgr.update(**updates)
            cfg = self.config_mgr.load()
        signal_named_event(RELOAD_EVENT_NAME)
        return {
            "local_model_size": cfg.local_model_size,
            "engine_mode": cfg.engine_mode,
        }

    def delete_offline_model(self, model_id: str) -> dict[str, Any]:
        res = self._model_mgr.delete_model(model_id)
        new_state = self._reconcile_active_after_delete()
        res["state"] = new_state
        res["models"] = self._model_mgr.get_models_snapshot(new_state["local_model_size"])
        return res

    def delete_all_offline_models(self) -> dict[str, Any]:
        res = self._model_mgr.delete_all_models()
        new_state = self._reconcile_active_after_delete()
        res["state"] = new_state
        res["models"] = self._model_mgr.get_models_snapshot(new_state["local_model_size"])
        return res

    def check_update_now(self) -> dict[str, Any]:
        info = self._updater.check_and_download_sync(manual=True)
        if info and info.installer_path:
            return {
                "status": "ready",
                "version": info.version,
                "tag_name": info.tag_name,
                "installer_path": str(info.installer_path),
            }
        return {"status": self._updater.status}

    def check_update_silent_if_standalone(self) -> dict[str, Any]:
        h_daemon = kernel32.OpenEventW(EVENT_MODIFY_STATE, False, CHECK_UPDATE_EVENT_NAME)
        if h_daemon:
            kernel32.CloseHandle(h_daemon)
            return {"status": "delegated"}
        info = self._updater.check_and_download_sync(manual=False)
        if info and info.installer_path:
            return {
                "status": "ready",
                "version": info.version,
                "tag_name": info.tag_name,
                "installer_path": str(info.installer_path),
            }
        return {"status": self._updater.status}

    def prompt_and_install_update(self, tag_name: str, installer_path: str) -> bool:
        p = Path(installer_path)
        if not p.exists():
            return False
        info = UpdateInfo(version=tag_name.lstrip("vV"), tag_name=tag_name, download_url="", installer_path=p)
        if prompt_user_to_install(info):
            signal_named_event(SHUTDOWN_EVENT_NAME)
            launch_update_installer(p)
            return True
        return False

    def get_microphones(self) -> list[list[Any]]:
        return [[dev_id, name] for dev_id, name in list_input_devices()]

    def read_clipboard(self) -> str:
        return get_clipboard_text() or ""

    def copy_text(self, text: str) -> bool:
        return set_clipboard_text(text)

    def clear_history(self) -> bool:
        self.config_mgr.clear_history()
        signal_named_event(RELOAD_EVENT_NAME)
        return True

    def open_url(self, url: str) -> None:
        webbrowser.open(url)

    def set_startup(self, enable: bool) -> bool:
        return set_startup_enabled(bool(enable))

    def verify_and_apply_key(
        self,
        provider: str,
        api_key: str,
        custom_base_url: str = "",
        custom_model: str = "",
        preserve_live: bool = False,
    ) -> dict[str, Any]:
        key = (api_key or "").strip()
        if not key:
            return {"ok": False, "message": "Enter an API key"}

        target_mode = "live" if (preserve_live and provider == "gemini") else "cloud"
        badge = PROVIDER_SPECS.get(provider, {}).get("badge", provider.upper())
        verified_msg = "Gemini Live active" if target_mode == "live" else f"{badge} active"

        try:
            with httpx.Client(timeout=4.5, follow_redirects=True) as client:
                if provider == "gemini":
                    r = client.get(
                        "https://generativelanguage.googleapis.com/v1beta/models",
                        headers={"x-goog-api-key": key},
                    )
                    if r.status_code in (400, 401, 403):
                        return {"ok": False, "message": "Invalid API key"}
                elif provider == "anthropic":
                    r = client.get(
                        "https://api.anthropic.com/v1/models",
                        headers={"x-api-key": key, "anthropic-version": "2023-06-01"},
                    )
                    if r.status_code in (401, 403):
                        return {"ok": False, "message": "Invalid API key"}
                elif provider == "kimi":
                    r = client.get(
                        "https://api.moonshot.ai/v1/models",
                        headers={"Authorization": f"Bearer {key}"},
                    )
                    if r.status_code in (401, 403):
                        r2 = client.get(
                            "https://api.moonshot.cn/v1/models",
                            headers={"Authorization": f"Bearer {key}"},
                        )
                        if r2.status_code in (401, 403):
                            return {"ok": False, "message": "Invalid API key"}
                else:
                    endpoint_map = {
                        "groq": "https://api.groq.com/openai/v1/models",
                        "openai": "https://api.openai.com/v1/models",
                        "xai": "https://api.x.ai/v1/models",
                        "nvidia": "https://integrate.api.nvidia.com/v1/models",
                        "custom": f"{(custom_base_url or 'https://openrouter.ai/api/v1').rstrip('/')}/models",
                    }
                    check_url = endpoint_map.get(provider, endpoint_map["groq"])
                    r = client.get(check_url, headers={"Authorization": f"Bearer {key}"})
                    if r.status_code in (401, 403):
                        return {"ok": False, "message": "Invalid API key"}
        except httpx.RequestError:
            verified_msg = f"{badge} saved"

        updates: dict[str, Any] = {
            "engine_mode": target_mode,
            "cloud_provider": provider,
            "api_keys": {provider: key},
        }
        if custom_base_url.strip():
            updates["custom_base_url"] = custom_base_url.strip()
        if custom_model is not None:
            updates["custom_model"] = custom_model.strip()

        self.config_mgr.update(**updates)
        signal_named_event(RELOAD_EVENT_NAME)
        return {"ok": True, "message": verified_msg}

    def save_state(self, payload: dict[str, Any]) -> bool:
        allowed = {
            "engine_mode",
            "cloud_provider",
            "api_keys",
            "custom_base_url",
            "custom_model",
            "local_model_size",
            "local_device",
            "language",
            "hotkey_mode",
            "remove_fillers",
            "smart_formatting",
            "style_mode",
            "custom_dictionary",
            "restore_clipboard",
            "sound_cues",
            "ui_sounds",
            "auto_check_updates",
            "input_device",
            "input_device_name",
        }
        clean = {k: payload[k] for k in allowed if k in payload}
        self.config_mgr.update(**clean)
        signal_named_event(RELOAD_EVENT_NAME)
        return True


def _apply_dark_dwm_and_icon(title: str) -> None:
    """Apply dark Windows 11 DWM titlebar (#0F131C) and custom winflow.ico to the WebView2 HWND."""
    time.sleep(0.18)
    hwnd = user32.FindWindowW(None, title)
    if not hwnd:
        return
    try:
        dark = ctypes.c_int(1)
        ctypes.windll.dwmapi.DwmSetWindowAttribute(hwnd, 20, ctypes.byref(dark), 4)
        # DWMWA_CAPTION_COLOR = 35 (COLORREF 0x00BBGGRR -> #0F131C = 0x001C130F)
        cap_color = ctypes.c_int(0x001C130F)
        ctypes.windll.dwmapi.DwmSetWindowAttribute(hwnd, 35, ctypes.byref(cap_color), 4)
    except Exception:
        pass

    ico = ASSET_ROOT / "assets" / "winflow.ico"
    if ico.exists():
        try:
            IMAGE_ICON = 1
            LR_LOADFROMFILE = 0x0010
            WM_SETICON = 0x0080
            hicon_big = user32.LoadImageW(None, str(ico), IMAGE_ICON, 32, 32, LR_LOADFROMFILE)
            hicon_sm = user32.LoadImageW(None, str(ico), IMAGE_ICON, 16, 16, LR_LOADFROMFILE)
            if hicon_big:
                user32.SendMessageW(hwnd, WM_SETICON, 1, hicon_big)
            if hicon_sm:
                user32.SendMessageW(hwnd, WM_SETICON, 0, hicon_sm)
        except Exception:
            pass


def run_standalone_settings_window(
    initial_tab: int = 0,
    config_path: Path = CONFIG_PATH,
) -> int:
    import webview

    mutex = kernel32.CreateMutexW(None, False, SETTINGS_MUTEX_NAME)
    if ctypes.get_last_error() == 183:
        signal_named_event(FOCUS_SETTINGS_EVENT_NAME)
        return 0

    focus_event = kernel32.CreateEventW(None, False, False, FOCUS_SETTINGS_EVENT_NAME)
    shutdown_event = kernel32.CreateEventW(None, True, False, SHUTDOWN_EVENT_NAME)
    cm = ConfigManager(config_path)
    api = _SettingsJsApi(cm, initial_tab=initial_tab)
    win_title = "WinFlow"

    window = webview.create_window(
        win_title,
        html=MINIMALIST_HTML,
        js_api=api,
        width=520,
        height=728,
        min_size=(470, 520),
        background_color="#0A0B0E",
    )

    alive = [True]

    def _focus_watcher() -> None:
        while alive[0] and focus_event:
            if shutdown_event and kernel32.WaitForSingleObject(shutdown_event, 0) == 0:
                try:
                    window.destroy()
                except Exception:
                    pass
                break
            if kernel32.WaitForSingleObject(focus_event, 300) == 0:
                try:
                    window.restore()
                    window.show()
                    hwnd = user32.FindWindowW(None, win_title)
                    if hwnd:
                        user32.SetForegroundWindow(hwnd)
                except Exception:
                    pass

    def _on_shown() -> None:
        threading.Thread(target=_apply_dark_dwm_and_icon, args=(win_title,), daemon=True).start()
        threading.Thread(target=_focus_watcher, daemon=True).start()

    try:
        webview.start(_on_shown, gui="edgechromium")
    finally:
        alive[0] = False
        if shutdown_event:
            kernel32.CloseHandle(shutdown_event)
        if focus_event:
            kernel32.CloseHandle(focus_event)
        if mutex:
            kernel32.CloseHandle(mutex)
    return 0


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--tab", type=int, default=0)
    parser.add_argument("--config", type=str, default=str(CONFIG_PATH))
    args = parser.parse_args()
    raise SystemExit(run_standalone_settings_window(initial_tab=args.tab, config_path=Path(args.config)))


if __name__ == "__main__":
    main()
