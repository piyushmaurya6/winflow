"""Deterministic CI unit tests (runs cleanly on GitHub Actions windows-latest without audio hardware or API keys)."""

from __future__ import annotations

import ctypes
import os
import sys
import tempfile
import time
from pathlib import Path

os.environ.setdefault("WINFLOW_INSTANCE_ID", f"_unit_{os.getpid()}")

PROJECT_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PROJECT_ROOT))

from winflow.cleaner import (
    build_llm_cleanup_system_prompt,
    clean_text_locally,
    contains_devanagari,
    is_hallucination,
    transliterate_devanagari_to_hinglish,
)
from winflow.config import SUPPORTED_PROVIDERS, ConfigManager
from winflow.hotkey import (
    AltXHotkeyListener,
    INPUT,
    KBDLLHOOKSTRUCT,
    LLKHF_ALTDOWN,
    VK_LMENU,
    VK_LWIN,
    VK_X,
    WM_KEYDOWN,
    WM_KEYUP,
    WM_SYSKEYDOWN,
    WM_SYSKEYUP,
)
from winflow.overlay import (
    FloatingPillOverlay,
    HWND_TOPMOST,
    SWP_NOACTIVATE,
    SWP_SHOWWINDOW,
    WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST,
    WS_POPUP,
)
from winflow.settings_ui import MINIMALIST_HTML, SettingsWindowController, _SettingsJsApi
from winflow.sounds import _build_cue_wav, play_sound
from winflow.updater import (
    UpdateManager,
    extract_release_update_info,
    is_newer_version,
    parse_version,
)

VK_H = 0x48


def _feed(hk: AltXHotkeyListener, vk: int, is_up: bool = False, alt_flag: bool = False) -> int:
    flags = (0x80 if is_up else 0) | (LLKHF_ALTDOWN if alt_flag else 0)
    kb = KBDLLHOOKSTRUCT(vkCode=vk, scanCode=0, flags=flags, time=100, dwExtraInfo=0)
    msg = (WM_SYSKEYUP if is_up else WM_SYSKEYDOWN) if alt_flag else (WM_KEYUP if is_up else WM_KEYDOWN)
    return hk._low_level_proc(0, msg, ctypes.addressof(kb))


def test_win32_struct_sizes() -> None:
    expected = 40 if ctypes.sizeof(ctypes.c_void_p) == 8 else 28
    assert ctypes.sizeof(INPUT) == expected, f"Expected {expected}, got {ctypes.sizeof(INPUT)}"


def test_minimal_ui_has_no_overexplanation_or_examples() -> None:
    assert "e.g." not in MINIMALIST_HTML
    assert "Zero PC load" not in MINIMALIST_HTML
    assert "hallucinations" not in MINIMALIST_HTML
    assert "id=\"btnApplyKey\"" in MINIMALIST_HTML
    assert "id=\"btnSaveAll\"" in MINIMALIST_HTML


def test_cleaner_disfluencies_and_commands() -> None:
    raw = "um, can Can we somehow create, you know, i i think wisperflo new line let me let me know."
    out = clean_text_locally(
        raw,
        remove_fillers=True,
        smart_formatting=True,
        style_mode="clean",
        custom_dictionary="Wispr Flow, WinFlow, GitHub, Windows",
    )
    assert "Wispr Flow" in out
    assert "\n" in out
    assert "can can" not in out.lower()
    assert "let me let me" not in out.lower()
    assert "um" not in out.lower()
    assert is_hallucination("Thank you for watching.")
    assert not is_hallucination("Ship the pull request.")
    prompt = build_llm_cleanup_system_prompt(True, True, "clean", "Wispr Flow")
    assert "Wispr Flow" in prompt

    # Verify Hinglish ("Apna") Romanization & Devanagari elimination
    dev_input = "अरे um भाई अपना काम जल्दी कर लो new line मुझे समझ नहीं आया।"
    hinglish_out = clean_text_locally(
        dev_input,
        remove_fillers=True,
        smart_formatting=True,
        style_mode="clean",
        custom_dictionary="GitHub",
        language="hinglish",
    )
    assert not contains_devanagari(hinglish_out), f"Devanagari leaked: {hinglish_out}"
    assert "apna" in hinglish_out.lower(), f"Expected 'apna' in {hinglish_out!r}"
    assert "bhai" in hinglish_out.lower(), f"Expected 'bhai' in {hinglish_out!r}"
    assert "kaam" in hinglish_out.lower(), f"Expected 'kaam' in {hinglish_out!r}"
    assert "samajh" in hinglish_out.lower(), f"Expected 'samajh' in {hinglish_out!r}"
    assert "\n" in hinglish_out
    assert transliterate_devanagari_to_hinglish("अपना") == "apna"

    hinglish_prompt = build_llm_cleanup_system_prompt(
        True, True, "clean", "WinFlow", language="hinglish"
    )
    assert "HINGLISH" in hinglish_prompt and "Apna" in hinglish_prompt


def test_config_and_settings_ipc() -> None:
    for name in ("start", "stop", "cancel", "apply", "click"):
        wav = _build_cue_wav(name)
        assert wav[:4] == b"RIFF" and wav[8:12] == b"WAVE", f"Bad WAV for {name}"
    play_sound("click", enabled=False)

    with tempfile.TemporaryDirectory() as td:
        cfg_file = Path(td) / "cfg.json"
        cm = ConfigManager(cfg_file)
        assert cm.data.ui_sounds is True
        assert cm.data.custom_dictionary == ""

        reloaded = []
        ctrl = SettingsWindowController(cm, on_config_saved=lambda: reloaded.append(True))
        ctrl.start()
        try:
            api = _SettingsJsApi(ConfigManager(cfg_file), initial_tab=0)
            st = api.get_state()
            assert st["ui_sounds"] is True
            for p in ("groq", "gemini", "openai", "anthropic", "xai", "nvidia", "kimi", "custom"):
                assert p in SUPPORTED_PROVIDERS

            st["style_mode"] = "polished"
            st["ui_sounds"] = False
            st["language"] = "hinglish"
            st["cloud_provider"] = "xai"
            st["api_keys"] = {
                "xai": "xai-test-key",
                "nvidia": "nvapi-test-key",
                "anthropic": "sk-ant-test-key",
                "openai": "sk-openai-test-key",
                "kimi": "sk-kimi-test-key",
            }
            assert api.save_state(st) is True

            for _ in range(15):
                if reloaded:
                    break
                time.sleep(0.05)

            assert len(reloaded) >= 1, "SettingsWindowController did not receive reload event!"
            assert cm.data.style_mode == "polished"
            assert cm.data.ui_sounds is False
            assert cm.data.language == "hinglish"
            assert cm.data.cloud_provider == "xai"
            assert cm.data.get_api_key("xai") == "xai-test-key"
            assert cm.data.get_api_key("nvidia") == "nvapi-test-key"
            assert cm.data.get_api_key("anthropic") == "sk-ant-test-key"
            assert cm.data.get_api_key("openai") == "sk-openai-test-key"
            assert cm.data.get_api_key("kimi") == "sk-kimi-test-key"

            cm.add_history("um hi", "Hi.", "Offline", 210)
            assert len(ConfigManager(cfg_file).data.history) == 1
            assert api.clear_history() is True
            assert len(ConfigManager(cfg_file).data.history) == 0
        finally:
            ctrl.stop()


def test_alt_x_hook_and_win_h_passthrough() -> None:
    events: list[str] = []
    hk = AltXHotkeyListener(
        on_start=lambda m: events.append(f"start:{m}"),
        on_stop=lambda: events.append("stop"),
        on_cancel=lambda: events.append("cancel"),
        on_mode_changed=lambda m: events.append(f"mode:{m}"),
        get_hold_threshold_ms=lambda: 220,
    )
    hk.start()
    time.sleep(0.15)
    try:
        # Native Win+H passes through untouched
        assert _feed(hk, VK_LWIN, False) == 0
        assert _feed(hk, VK_H, False) == 0
        assert _feed(hk, VK_H, True) == 0
        assert _feed(hk, VK_LWIN, True) == 0

        # Alt+X tap toggles on, second tap stops
        assert _feed(hk, VK_LMENU, False, True) == 0
        assert _feed(hk, VK_X, False, True) == 1
        time.sleep(0.04)
        assert _feed(hk, VK_X, True, True) == 1
        assert _feed(hk, VK_LMENU, True, False) == 0
        time.sleep(0.06)
        assert events == ["start:hybrid", "mode:toggled"]

        events.clear()
        assert _feed(hk, VK_LMENU, False, True) == 0
        assert _feed(hk, VK_X, False, True) == 1
        assert _feed(hk, VK_X, True, True) == 1
        assert _feed(hk, VK_LMENU, True, False) == 0
        time.sleep(0.06)
        assert events == ["stop"]
    finally:
        hk.stop()


def test_overlay_topmost_z_order_and_self_healing() -> None:
    import ctypes.wintypes as wt
    from winflow.overlay import user32

    pill = FloatingPillOverlay(lambda: 0.7)
    pill.start()
    orig_hwnd = pill._hwnd
    assert orig_hwnd
    competing = None
    try:
        pill.show_toast("Ready", duration_s=0.35)
        for _ in range(40):
            if user32.IsWindowVisible(pill._hwnd):
                break
            time.sleep(0.025)
        assert user32.IsWindowVisible(pill._hwnd)
        for _ in range(40):
            if not user32.IsWindowVisible(pill._hwnd):
                break
            time.sleep(0.025)
        assert not user32.IsWindowVisible(pill._hwnd)

        competing = user32.CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            "STATIC",
            "CompetingTop",
            WS_POPUP,
            400,
            600,
            300,
            80,
            None,
            None,
            None,
            None,
        )
        user32.SetWindowPos(competing, HWND_TOPMOST, 400, 600, 300, 80, SWP_NOACTIVATE | SWP_SHOWWINDOW)

        pill.show_listening("Listening… (Alt+X)")
        time.sleep(0.14)
        assert user32.IsWindowVisible(pill._hwnd)

        user32.GetTopWindow.argtypes = [wt.HWND]
        user32.GetTopWindow.restype = wt.HWND
        user32.GetWindow.argtypes = [wt.HWND, wt.UINT]
        user32.GetWindow.restype = wt.HWND
        cur = user32.GetTopWindow(None)
        order: list[str] = []
        while cur:
            if cur == pill._hwnd:
                order.append("PILL")
            elif cur == competing:
                order.append("COMPETING")
            cur = user32.GetWindow(cur, 2)
        assert order == ["PILL", "COMPETING"], f"Pill lost topmost Z-order: {order}"

        # Simulate HWND loss and verify PostThreadMessageW self-recovery
        pill.hide()
        time.sleep(0.08)
        user32.PostMessageW(orig_hwnd, 0x0010, 0, 0)  # WM_CLOSE
        time.sleep(0.08)
        assert not user32.IsWindow(orig_hwnd)
        pill.show_listening("Listening… (Alt+X)")
        time.sleep(0.16)
        assert pill._hwnd and pill._hwnd != orig_hwnd and user32.IsWindowVisible(pill._hwnd)
    finally:
        if competing:
            user32.DestroyWindow(competing)
        pill.stop()


def test_auto_updater_github_check_and_download() -> None:
    import hashlib
    import http.server
    import json
    import socketserver
    import threading

    assert parse_version("v1.4.0") == (1, 4, 0)
    assert is_newer_version("v1.4.1", "1.4.0") is True
    assert is_newer_version("v1.4.0", "1.4.0") is False
    assert is_newer_version("v1.3.1", "1.4.0") is False

    fake_pe = b"MZ" + (b"\x90" * 8190)
    good_sha = hashlib.sha256(fake_pe).hexdigest()

    state_holder = {"sha_in_body": good_sha, "downloads": 0}

    class _Handler(http.server.BaseHTTPRequestHandler):
        def log_message(self, format: str, *args) -> None:
            pass

        def do_GET(self) -> None:
            if self.path == "/releases/latest":
                port = self.server.server_address[1]
                payload = {
                    "tag_name": "v9.9.9",
                    "draft": False,
                    "prerelease": False,
                    "html_url": "https://github.com/piyushmaurya6/winflow/releases/tag/v9.9.9",
                    "body": f"- `WinFlow-Setup.exe`: `{state_holder['sha_in_body']}`",
                    "assets": [
                        {
                            "name": "WinFlow-Setup.exe",
                            "size": len(fake_pe),
                            "browser_download_url": f"http://127.0.0.1:{port}/WinFlow-Setup.exe",
                        }
                    ],
                }
                raw = json.dumps(payload).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)
            elif self.path == "/WinFlow-Setup.exe":
                state_holder["downloads"] += 1
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Length", str(len(fake_pe)))
                self.end_headers()
                self.wfile.write(fake_pe)
            else:
                self.send_response(404)
                self.end_headers()

    with socketserver.TCPServer(("127.0.0.1", 0), _Handler) as httpd:
        port = httpd.server_address[1]
        t = threading.Thread(target=httpd.serve_forever, daemon=True)
        t.start()
        try:
            with tempfile.TemporaryDirectory() as td:
                up_dir = Path(td) / "updates"
                ready_hits: list[str] = []

                # 1. Bad SHA-256 must be rejected
                state_holder["sha_in_body"] = "0" * 64
                mgr_bad = UpdateManager(
                    current_version="1.4.0",
                    api_url=f"http://127.0.0.1:{port}/releases/latest",
                    updates_dir=up_dir,
                    on_update_ready=lambda info, m: ready_hits.append(info.tag_name),
                    min_auto_interval_s=0.0,
                )
                assert mgr_bad.check_and_download_sync() is None
                assert mgr_bad.status == "error"
                assert ready_hits == []

                # 2. Valid SHA-256 downloads, verifies, and fires callback
                state_holder["sha_in_body"] = good_sha
                state_holder["downloads"] = 0
                mgr = UpdateManager(
                    current_version="1.4.0",
                    api_url=f"http://127.0.0.1:{port}/releases/latest",
                    updates_dir=up_dir,
                    on_update_ready=lambda info, m: ready_hits.append(info.tag_name),
                    min_auto_interval_s=0.0,
                )
                res = mgr.check_and_download_sync()
                assert res is not None and res.tag_name == "v9.9.9"
                assert res.installer_path and res.installer_path.exists()
                assert state_holder["downloads"] == 1
                assert ready_hits == ["v9.9.9"]

                # 3. Second check reuses verified cache without re-downloading
                res2 = mgr.check_and_download_sync()
                assert res2 is not None and state_holder["downloads"] == 1
        finally:
            httpd.shutdown()

    assert extract_release_update_info({"tag_name": "v9.9.9", "draft": True}, "1.4.0") is None


def test_bluetooth_hotplug_and_mic_resampling() -> None:
    from unittest.mock import patch
    import numpy as np
    import winflow.audio as wa

    # 1. Verify 48kHz, 44.1kHz, and 8kHz Bluetooth CVSD -> 16kHz resampling
    for src_sr in (48000, 44100, 8000):
        one_sec = np.sin(np.linspace(0, 20, src_sr, dtype=np.float32))
        out_16k = wa._resample_to_16k(one_sec, src_sr)
        assert abs(len(out_16k) - 16000) <= 1
        assert out_16k.dtype == np.float32

    # 2. Simulate Desktop PC booting with 0 mics, then Bluetooth earbuds finishing refresh 0.3s after Alt+X!
    fp_seq = [
        (0, -1, ()),
        (0, -1, ()),
        (1, 0, ("Headset (Airdopes 800)",)),
        (1, 0, ("Headset (Airdopes 800)",)),
    ]
    call_idx = [0]

    def _fake_fp():
        i = min(call_idx[0], len(fp_seq) - 1)
        call_idx[0] += 1
        return fp_seq[i]

    class _DummyStream:
        def start(self) -> None:
            pass

        def stop(self) -> None:
            pass

        def close(self) -> None:
            pass

    waiting_msgs: list[str] = []
    reinit_calls: list[bool] = []
    rec = wa.AudioRecorder()

    orig_last = wa._LAST_PA_FINGERPRINT
    try:
        wa._LAST_PA_FINGERPRINT = (0, -1, ())
        with (
            patch.object(wa, "_get_live_wavein_fingerprint", side_effect=_fake_fp),
            patch.object(wa.sd, "_terminate", side_effect=lambda: reinit_calls.append(True)),
            patch.object(wa.sd, "_initialize", side_effect=lambda: None),
            patch.object(
                wa,
                "_usable_input_devices",
                return_value=[(2, "Headset (Airdopes 800)", "MME", 16000.0, 1)],
            ),
            patch.object(rec, "_try_open_candidate", return_value=(_DummyStream(), 16000)),
        ):
            rec.start(on_waiting=waiting_msgs.append, wait_for_bt_s=1.5)
            assert waiting_msgs == ["Connecting mic…"]
            assert len(reinit_calls) >= 1, "PortAudio was not refreshed after Bluetooth hotplug!"
            rec.cancel()
    finally:
        wa._LAST_PA_FINGERPRINT = orig_last


def test_offline_model_manager_download_and_delete() -> None:
    from unittest.mock import patch
    from winflow.config import AppConfig
    from winflow.engine import SpeechEngine
    from winflow.models import (
        OFFLINE_MODEL_SPECS,
        OfflineModelManager,
        get_model_cache_dir,
        get_model_lock_dir,
        is_model_downloaded,
    )

    with tempfile.TemporaryDirectory() as td:
        m_root = Path(td) / "models"
        m_root.mkdir(parents=True, exist_ok=True)

        # Canonical mapping check including distil-large-v3
        assert get_model_cache_dir("distil-large-v3", m_root).name == (
            "models--Systran--faster-distil-whisper-large-v3"
        )

        unloaded: list[bool] = []
        mgr = OfflineModelManager(
            models_dir=m_root,
            on_unload_requested=lambda: unloaded.append(True),
        )

        # Initially empty
        snap0 = mgr.get_models_snapshot(active_model_id="base")
        assert snap0["downloaded_count"] == 0
        assert snap0["total_bytes"] == 0
        assert len(snap0["models"]) == len(OFFLINE_MODEL_SPECS)

        # Fake snapshot_download writing model.bin + .locks folder
        def _fake_snapshot(repo_id: str, cache_dir: str, allow_patterns=None) -> str:
            folder_name = "models--" + repo_id.replace("/", "--")
            snap_dir = Path(cache_dir) / folder_name / "snapshots" / "abc123"
            snap_dir.mkdir(parents=True, exist_ok=True)
            (snap_dir / "model.bin").write_bytes(b"X" * 2048)
            lock_dir = Path(cache_dir) / ".locks" / folder_name
            lock_dir.mkdir(parents=True, exist_ok=True)
            (lock_dir / "model.bin.lock").write_bytes(b"")
            return str(snap_dir)

        with patch("huggingface_hub.snapshot_download", side_effect=_fake_snapshot):
            res = mgr.start_download("tiny")
            assert res["ok"] is True
            for _ in range(40):
                if is_model_downloaded("tiny", m_root):
                    break
                time.sleep(0.05)
            # Wait for worker thread to clear active flag
            for _ in range(20):
                st = mgr.get_models_snapshot("tiny")
                tiny_entry = next(m for m in st["models"] if m["id"] == "tiny")
                if not tiny_entry["downloading"]:
                    break
                time.sleep(0.05)

            snap1 = mgr.get_models_snapshot(active_model_id="tiny")
            tiny = next(m for m in snap1["models"] if m["id"] == "tiny")
            assert tiny["downloaded"] is True
            assert tiny["size_bytes"] == 2048
            assert snap1["downloaded_count"] == 1
            assert snap1["total_bytes"] == 2048

            # Delete single model -> triggers unload + deletes cache dir & lock dir
            del_res = mgr.delete_model("tiny")
            assert del_res["ok"] is True
            assert del_res["freed_bytes"] == 2048
            assert len(unloaded) >= 1
            assert not is_model_downloaded("tiny", m_root)
            assert not get_model_cache_dir("tiny", m_root).exists()
            assert not get_model_lock_dir("tiny", m_root).exists()

            # Download two models then delete_all_models()
            mgr.start_download("base")
            mgr.start_download("distil-large-v3")
            for _ in range(50):
                st = mgr.get_models_snapshot("base")
                if st["downloaded_count"] == 2 and all(not m["downloading"] for m in st["models"]):
                    break
                time.sleep(0.05)
            snap2 = mgr.get_models_snapshot(active_model_id="distil-large-v3")
            assert snap2["downloaded_count"] == 2
            assert snap2["total_bytes"] == 4096

            del_all = mgr.delete_all_models()
            assert del_all["ok"] is True
            assert del_all["freed_bytes"] == 4096
            assert mgr.get_models_snapshot("base")["total_bytes"] == 0

        # Ensure SpeechEngine NEVER silently re-downloads a deleted model when silent=True
        eng = SpeechEngine()
        try:
            with patch("winflow.engine.MODELS_DIR", m_root):
                with patch("faster_whisper.WhisperModel") as mock_wm:
                    loaded = eng._get_or_load_local_model(
                        AppConfig(engine_mode="local", local_model_size="tiny"),
                        silent=True,
                    )
                    assert loaded is None
                    assert mock_wm.call_count == 0
        finally:
            eng.close()


def test_overlay_pill_alpha_and_border_integrity() -> None:
    import numpy as np

    pill = FloatingPillOverlay(lambda: 0.72)
    for scale in (1.0, 1.5):
        pw = int(round(300 * scale))
        ph = int(round(52 * scale))
        for state, label in (("listening", "Listening… (Alt+X)"), ("live", "Live… (Alt+X)")):
            pill._state = state
            pill._label = label
            pill._bars = [0.55, 0.85, 0.96, 0.80, 0.50]
            raw_bgra = pill._paint_pill_bgra(pw, ph, scale)
            arr = np.frombuffer(raw_bgra, dtype=np.uint8).reshape((ph, pw, 4))
            b, g, r, a = arr[:, :, 0], arr[:, :, 1], arr[:, :, 2], arr[:, :, 3]

            # Un-premultiply straight RGB for color checks where alpha > 0
            af = np.maximum(a.astype(np.float32) / 255.0, 1e-6)
            sr = np.clip(r.astype(np.float32) / af, 0, 255)
            sg = np.clip(g.astype(np.float32) / af, 0, 255)
            sb = np.clip(b.astype(np.float32) / af, 0, 255)

            # 1. Verify top and bottom border straight center segments are 100% closed (no alpha hole)
            x_start, x_end = int(pw * 0.25), int(pw * 0.75)
            top_region_a = a[: ph // 2, x_start:x_end]
            bot_region_a = a[ph // 2 :, x_start:x_end]
            assert np.all(top_region_a.max(axis=0) >= 240), f"Gap in top border ({state} @{scale}x)"
            assert np.all(bot_region_a.max(axis=0) >= 240), f"Gap in bottom border ({state} @{scale}x)"

            # Every column in the straight middle must have a bright colored border pixel on top AND bottom
            if state == "listening":
                top_border_ok = ((sr[: int(ph * 0.3), x_start:x_end] > 180) & (a[: int(ph * 0.3), x_start:x_end] >= 220)).any(axis=0)
                bot_border_ok = ((sr[int(ph * 0.7) :, x_start:x_end] > 180) & (a[int(ph * 0.7) :, x_start:x_end] >= 220)).any(axis=0)
            else:
                top_border_ok = ((sb[: int(ph * 0.3), x_start:x_end] > 180) & (a[: int(ph * 0.3), x_start:x_end] >= 220)).any(axis=0)
                bot_border_ok = ((sb[int(ph * 0.7) :, x_start:x_end] > 180) & (a[int(ph * 0.7) :, x_start:x_end] >= 220)).any(axis=0)
            assert np.all(top_border_ok), f"Top border color broken ({state} @{scale}x)"
            assert np.all(bot_border_ok), f"Bottom border color broken ({state} @{scale}x)"

            # 2. Verify interior center strip has zero semi-transparent holes
            mid_y = ph // 2
            interior_a = a[mid_y - 3 : mid_y + 3, int(pw * 0.75) : int(pw * 0.88)]
            assert np.all(interior_a >= 240), f"Semi-transparent hole inside pill ({state} @{scale}x)"

            # 3. Verify all 5 waveform bars are solid vibrant color on BOTH upper and lower halves (zero grey washout)
            bar_zone_l = int(round(14 * scale))
            bar_zone_r = int(round(56 * scale))
            if state == "listening":
                bar_mask = (sr[:, bar_zone_l:bar_zone_r] > 210) & (sg[:, bar_zone_l:bar_zone_r] < 145) & (a[:, bar_zone_l:bar_zone_r] >= 245)
            else:
                bar_mask = (sb[:, bar_zone_l:bar_zone_r] > 210) & (sg[:, bar_zone_l:bar_zone_r] > 160) & (sr[:, bar_zone_l:bar_zone_r] < 135) & (a[:, bar_zone_l:bar_zone_r] >= 245)

            upper_cols = bar_mask[int(ph * 0.28) : mid_y, :].any(axis=0)
            lower_cols = bar_mask[mid_y : int(ph * 0.72), :].any(axis=0)
            assert int(upper_cols.sum()) >= int(round(12 * scale)), f"Upper half of bars washed out ({state} @{scale}x)"
            assert int(lower_cols.sum()) >= int(round(12 * scale)), f"Lower half of bars missing ({state} @{scale}x)"


def test_gemini_live_agreement_and_hinglish() -> None:
    from winflow.live_gemini import LiveTranscriptAccumulator

    # Exact trace modeled after live Gemini 3.5 Transcribe Live probe (2 sentences)
    acc = LiveTranscriptAccumulator(language="en", remove_fillers=True, smart_formatting=True, style_mode="clean")
    trace = [
        ("interim", "Hello"),
        ("interim", "Hello"),
        ("interim", "Hello everyone."),
        ("interim", "Hello everyone, this is"),
        ("interim", "Hello everyone. This is the first"),
        ("interim", "Hello everyone. This is the first sentence."),
        ("interim", "Hello everyone. This is the first sentence."),
        ("final", "Hello everyone, this is the first sentence."),
        ("interim", "And now here"),
        ("interim", "And now here is the"),
        ("interim", "And now here is the second"),
        ("interim", "And now here is the second sentence"),
        ("interim", "And now here is the second sentence after a pause."),
        ("interim", "And now here is the second sentence after a pause."),
        ("final", "And now here is the second sentence after a pause."),
    ]
    emitted_chunks: list[str] = []
    for kind, txt in trace:
        d = acc.feed_interim(txt) if kind == "interim" else acc.feed_final(txt)
        if d:
            emitted_chunks.append(d)

    joined = "".join(emitted_chunks)
    assert len(emitted_chunks) >= 4, f"Expected incremental streaming chunks, got {emitted_chunks}"
    assert joined.lower().count("everyone") == 1, f"Duplicate word detected: {joined!r}"
    assert joined.lower().count("sentence") == 2, f"Missing or duplicated sentence: {joined!r}"
    assert "after a pause." in joined, f"Missing tail: {joined!r}"
    assert acc.full_text == joined.strip()

    # Exact Hinglish Devanagari -> Latin revision trace
    acc_h = LiveTranscriptAccumulator(language="hinglish", remove_fillers=True, smart_formatting=True, style_mode="clean")
    h_emitted = []
    for kind, txt in [
        ("interim", "By"),
        ("interim", "भाई अपने"),
        ("interim", "भाई अपना काम जल्दी"),
        ("interim", "Bhai apna kaam jaldi karo."),
        ("interim", "Bhai apna kaam jaldi karo and push the code to GitHub."),
        ("interim", "Bhai apna kaam jaldi karo and push the code to GitHub."),
        ("final", "Bhai, apna kaam jaldi karo and push the code to GitHub."),
    ]:
        d = acc_h.feed_interim(txt) if kind == "interim" else acc_h.feed_final(txt)
        if d:
            h_emitted.append(d)
    h_joined = "".join(h_emitted)
    assert not contains_devanagari(h_joined), f"Devanagari leaked in live Hinglish: {h_joined!r}"
    assert "apna" in h_joined.lower() and "github" in h_joined.lower(), f"Bad Hinglish output: {h_joined!r}"

    # Filler stripping + voice command ("new line")
    acc_cmd = LiveTranscriptAccumulator(language="en", remove_fillers=True, smart_formatting=True, style_mode="clean")
    out_cmd = acc_cmd.feed_final("um hello world new line let us go")
    assert "um" not in out_cmd.lower()
    assert "\n" in out_cmd and "hello world" in out_cmd.lower()

    # native_audio delta fallback mode
    acc_d = LiveTranscriptAccumulator(language="en", remove_fillers=True, smart_formatting=True, style_mode="clean")
    parts = [acc_d.feed_delta(c) for c in (" He", "llo", " every", "one.", " Good", " day")]
    parts.append(acc_d.flush_delta())
    d_out = "".join(parts)
    assert "Hello" in d_out and "everyone." in d_out and "Good day" in d_out, f"Bad delta output: {d_out!r}"


def test_unicode_sendinput_builder_and_audio_pcm_callback() -> None:
    import numpy as np
    import winflow.audio as wa
    from winflow.config import AppConfig
    from winflow.engine import SpeechEngine
    from winflow.hotkey import KEYEVENTF_KEYUP, MAGIC_EXTRA_INFO
    from winflow.injector import KEYEVENTF_UNICODE, VK_RETURN, build_unicode_inputs

    # 1. Unicode SendInput builder handles ASCII, newline, Devanagari, and emoji surrogate pairs
    evs = build_unicode_inputs("Hi\nनमस्ते 🚀")
    assert len(evs) > 0 and len(evs) % 2 == 0
    assert all(e.u.ki.dwExtraInfo == MAGIC_EXTRA_INFO for e in evs)
    # Find newline VK_RETURN down/up
    assert any(e.u.ki.wVk == VK_RETURN and e.u.ki.dwFlags == 0 for e in evs)
    assert any(e.u.ki.wVk == VK_RETURN and e.u.ki.dwFlags == KEYEVENTF_KEYUP for e in evs)
    # Ensure emoji surrogate pair emitted as 2 UTF-16 code units (4 events)
    assert any(e.u.ki.wScan == 0xD83D and (e.u.ki.dwFlags & KEYEVENTF_UNICODE) for e in evs)
    assert any(e.u.ki.wScan == 0xDE80 and (e.u.ki.dwFlags & KEYEVENTF_UNICODE) for e in evs)

    # 2. AudioRecorder._audio_callback resamples 48kHz stereo -> 16kHz mono int16 PCM bytes
    got_pcm: list[bytes] = []
    rec = wa.AudioRecorder()
    rec._stream_rate = 48000
    rec._recording = True
    rec._on_pcm16_chunk = got_pcm.append
    stereo_48k = np.full((3072, 2), 0.25, dtype=np.float32)  # 64ms at 48kHz
    rec._audio_callback(stereo_48k, 3072, None, None)
    assert len(got_pcm) == 1
    pcm_arr = np.frombuffer(got_pcm[0], dtype="<i2")
    assert abs(len(pcm_arr) - 1024) <= 2, f"Expected ~1024 16kHz samples, got {len(pcm_arr)}"
    assert int(np.mean(pcm_arr)) > 7000

    # 3. engine_mode="live" never triggers local faster-whisper preload & exposes Gemini key check
    eng = SpeechEngine()
    try:
        assert eng.needs_local_stt(AppConfig(engine_mode="live")) is False
    finally:
        eng.close()

    with tempfile.TemporaryDirectory() as td:
        cm = ConfigManager(Path(td) / "live_cfg.json")
        assert cm.has_gemini_key() is False
        cm.update(engine_mode="live", api_keys={"gemini": "test-gem-key"})
        assert cm.has_gemini_key() is True
        assert cm.has_active_cloud_key() is True
        assert 'id="cardLive"' in MINIMALIST_HTML
        assert "selectEngineMode('live')" in MINIMALIST_HTML


def test_parakeet_tdt_v3_offline_manager_and_engine() -> None:
    from unittest.mock import MagicMock, patch
    import numpy as np
    from winflow.config import AppConfig
    from winflow.engine import SpeechEngine
    from winflow.models import (
        OFFLINE_MODEL_SPECS,
        OfflineModelManager,
        get_model_cache_dir,
        get_model_snapshot_dir,
        is_model_downloaded,
    )

    spec = OFFLINE_MODEL_SPECS["parakeet-tdt-0.6b-v3"]
    assert spec["engine"] == "parakeet"
    assert spec["repo_id"] == "istupakov/parakeet-tdt-0.6b-v3-onnx"
    # Strictly INT8-only patterns (never pull 3.7 GB fp16 / fp32 weights)
    patterns = list(spec["allow_patterns"])
    assert "encoder-model.int8.onnx" in patterns
    assert "decoder_joint-model.int8.onnx" in patterns
    assert not any("fp16" in p or p.endswith(".onnx.data") for p in patterns)
    assert 'data-model="parakeet-tdt-0.6b-v3"' in MINIMALIST_HTML

    with tempfile.TemporaryDirectory() as td:
        m_root = Path(td) / "models"
        m_root.mkdir(parents=True, exist_ok=True)
        cache_dir = get_model_cache_dir("parakeet-tdt-0.6b-v3", m_root)
        assert cache_dir.name == "models--istupakov--parakeet-tdt-0.6b-v3-onnx"

        # Partial download (vocab.txt only) must NOT count as downloaded
        partial_snap = cache_dir / "snapshots" / "rev1"
        partial_snap.mkdir(parents=True, exist_ok=True)
        (partial_snap / "vocab.txt").write_text("a\nb\n", encoding="utf-8")
        assert is_model_downloaded("parakeet-tdt-0.6b-v3", m_root) is False
        assert get_model_snapshot_dir("parakeet-tdt-0.6b-v3", m_root) is None

        unloaded: list[bool] = []
        mgr = OfflineModelManager(
            models_dir=m_root,
            on_unload_requested=lambda: unloaded.append(True),
        )

        captured_patterns: list[list[str]] = []

        def _fake_parakeet_dl(repo_id: str, cache_dir: str, allow_patterns=None) -> str:
            captured_patterns.append(list(allow_patterns or []))
            snap_dir = Path(cache_dir) / "models--istupakov--parakeet-tdt-0.6b-v3-onnx" / "snapshots" / "rev2"
            snap_dir.mkdir(parents=True, exist_ok=True)
            for fname in ("config.json", "vocab.txt", "nemo128.onnx", "encoder-model.int8.onnx", "decoder_joint-model.int8.onnx"):
                (snap_dir / fname).write_bytes(b"P" * 512)
            return str(snap_dir)

        with patch("huggingface_hub.snapshot_download", side_effect=_fake_parakeet_dl):
            assert mgr.start_download("parakeet-tdt-0.6b-v3")["ok"] is True
            for _ in range(40):
                st = mgr.get_models_snapshot("parakeet-tdt-0.6b-v3")
                entry = next(m for m in st["models"] if m["id"] == "parakeet-tdt-0.6b-v3")
                if not entry["downloading"] and entry["downloaded"]:
                    break
                time.sleep(0.05)

        assert captured_patterns and "encoder-model.int8.onnx" in captured_patterns[0]
        assert is_model_downloaded("parakeet-tdt-0.6b-v3", m_root) is True
        snap_dir = get_model_snapshot_dir("parakeet-tdt-0.6b-v3", m_root)
        assert snap_dir is not None and snap_dir.name == "rev2"

        # Verify SpeechEngine routes Parakeet through onnx_asr.load_model(..., quantization="int8")
        fake_asr = MagicMock()
        fake_asr.recognize.return_value = "um hello from parakeet v3."
        eng = SpeechEngine()
        try:
            with (
                patch("winflow.engine.MODELS_DIR", m_root),
                patch("winflow.engine.is_dml_provider_available", return_value=False),
                patch("onnx_asr.load_model", return_value=fake_asr) as mock_load,
            ):
                samples = np.zeros(16000, dtype=np.float32)
                cfg = AppConfig(engine_mode="local", local_model_size="parakeet-tdt-0.6b-v3")
                res = eng.process_audio(samples, b"", cfg)
                assert mock_load.call_count == 1
                args, kwargs = mock_load.call_args
                assert args[0] == "nemo-conformer-tdt"
                assert kwargs["path"] == snap_dir
                assert kwargs["quantization"] == "int8"
                assert fake_asr.recognize.call_count == 1
                assert res.mode_used == "Local (Parakeet v3/CPU)"
                assert "parakeet v3" in res.final_text.lower()
                assert "um" not in res.final_text.lower()

                eng.unload_local_model()
                assert eng._parakeet_model is None
                assert eng._loaded_parakeet_key is None
        finally:
            eng.close()

        # Verify delete removes model and triggers unload IPC
        del_res = mgr.delete_model("parakeet-tdt-0.6b-v3")
        assert del_res["ok"] is True
        assert len(unloaded) >= 1
        assert is_model_downloaded("parakeet-tdt-0.6b-v3", m_root) is False

        # Verify silent=True NEVER re-downloads deleted Parakeet model
        eng2 = SpeechEngine()
        try:
            with (
                patch("winflow.engine.MODELS_DIR", m_root),
                patch("onnx_asr.load_model") as mock_load2,
                patch("huggingface_hub.snapshot_download") as mock_dl2,
            ):
                assert (
                    eng2._get_or_load_parakeet_model(
                        AppConfig(engine_mode="local", local_model_size="parakeet-tdt-0.6b-v3"),
                        silent=True,
                    )
                    is None
                )
                assert mock_load2.call_count == 0
                assert mock_dl2.call_count == 0
        finally:
            eng2.close()


def test_gpu_priority_selection_and_directml_routing() -> None:
    from unittest.mock import MagicMock, patch
    import numpy as np
    import onnxruntime as ort
    from winflow.config import AppConfig
    from winflow.engine import SpeechEngine
    from winflow.gpu import (
        GpuAdapter,
        get_accelerator_summary,
        get_ordered_hardware_gpus,
        patch_onnx_for_directml,
        select_priority_gpu,
        short_gpu_name,
    )

    # 0. Verify byte-preserving ONNX DirectML allowzero=1 -> 0 patcher (idempotent)
    with tempfile.TemporaryDirectory() as ptd:
        p_dir = Path(ptd)
        fake_onnx = p_dir / "encoder-model.int8.onnx"
        orig_bytes = b"HEAD\x0a\x09allowzero\x18\x01\xa0\x01\x02TAIL"
        fake_onnx.write_bytes(orig_bytes)
        assert patch_onnx_for_directml(p_dir) == 1
        patched_bytes = fake_onnx.read_bytes()
        assert len(patched_bytes) == len(orig_bytes)
        assert patched_bytes == b"HEAD\x0a\x09allowzero\x18\x00\xa0\x01\x02TAIL"
        assert (p_dir / ".dml_allowzero_patched").exists()
        assert patch_onnx_for_directml(p_dir) == 0

    igpu = GpuAdapter(0, "AMD Radeon(TM) Graphics", 0x1002, 496, 3759, "integrated")
    dgpu_4g = GpuAdapter(1, "NVIDIA GeForce RTX 3050 Laptop GPU", 0x10DE, 3962, 3759, "dedicated")
    dgpu_12g = GpuAdapter(2, "NVIDIA GeForce RTX 4070", 0x10DE, 12288, 3759, "dedicated")
    sw = GpuAdapter(3, "Microsoft Basic Render Driver", 0x1414, 0, 3759, "software")

    # 1. Dedicated + Integrated + Software -> picks Dedicated first, Integrated second, ignores Software
    ordered = get_ordered_hardware_gpus([igpu, dgpu_4g, sw])
    assert [g.device_id for g in ordered] == [1, 0]
    assert select_priority_gpu([igpu, dgpu_4g, sw]).device_id == 1

    # 2. Integrated + Software (no Dedicated) -> picks Integrated first, ignores Software
    assert select_priority_gpu([igpu, sw]).device_id == 0
    assert get_accelerator_summary("auto", [igpu, sw])["badge"] == "iGPU"

    # 3. Software-only (CPU-only machine) -> None -> CPU fallback
    assert select_priority_gpu([sw]) is None
    assert get_accelerator_summary("auto", [sw])["badge"] == "CPU"

    # 4. Dual Dedicated (4 GB vs 12 GB) -> picks 12 GB first
    assert [g.device_id for g in get_ordered_hardware_gpus([dgpu_4g, dgpu_12g, igpu, sw])] == [2, 1, 0]
    assert short_gpu_name(dgpu_4g.name) == "RTX 3050"
    assert short_gpu_name(igpu.name) == "Radeon"
    assert 'id="gpuAccelBadge"' in MINIMALIST_HTML
    assert 'data-dev="auto"' in MINIMALIST_HTML

    # 5. SpeechEngine tries dGPU DirectML first, falls back to iGPU if dGPU fails, CPU only last
    with tempfile.TemporaryDirectory() as td:
        m_root = Path(td) / "models"
        snap = m_root / "models--istupakov--parakeet-tdt-0.6b-v3-onnx" / "snapshots" / "rev1"
        snap.mkdir(parents=True, exist_ok=True)
        for fname in ("config.json", "vocab.txt", "nemo128.onnx", "encoder-model.int8.onnx", "decoder_joint-model.int8.onnx"):
            (snap / fname).write_bytes(b"X" * 16)

        calls: list[dict] = []
        igpu_model = MagicMock()
        igpu_model.recognize.return_value = "hello from igpu"

        def _load_side_effect(*args, **kwargs):
            calls.append(kwargs)
            prov = kwargs["providers"][0]
            if isinstance(prov, tuple) and prov[1].get("device_id") == 1:
                raise RuntimeError("Simulated dGPU init error")
            return igpu_model

        eng = SpeechEngine()
        try:
            with (
                patch("winflow.engine.MODELS_DIR", m_root),
                patch("winflow.engine.is_dml_provider_available", return_value=True),
                patch("winflow.engine.get_ordered_hardware_gpus", return_value=[dgpu_4g, igpu]),
                patch("onnx_asr.load_model", side_effect=_load_side_effect),
            ):
                cfg = AppConfig(engine_mode="local", local_model_size="parakeet-tdt-0.6b-v3", local_device="auto")
                res = eng.process_audio(np.zeros(16000, dtype=np.float32), b"", cfg)
                assert len(calls) == 2
                # Verify dGPU tried FIRST with DirectML-safe SessionOptions and CPU preprocessor
                assert calls[0]["providers"][0] == ("DmlExecutionProvider", {"device_id": 1})
                assert calls[0]["sess_options"].enable_mem_pattern is False
                assert calls[0]["sess_options"].execution_mode == ort.ExecutionMode.ORT_SEQUENTIAL
                assert calls[0]["preprocessor_config"] == {"providers": ["CPUExecutionProvider"]}
                # Verify iGPU tried SECOND and succeeded
                assert calls[1]["providers"][0] == ("DmlExecutionProvider", {"device_id": 0})
                assert res.mode_used == "Local (Parakeet v3/iGPU)"
        finally:
            eng.close()

        # Verify explicit CPU mode skips DirectML completely
        cpu_calls: list[dict] = []
        cpu_model = MagicMock()
        cpu_model.recognize.return_value = "hello from cpu"
        eng_cpu = SpeechEngine()
        try:
            with (
                patch("winflow.engine.MODELS_DIR", m_root),
                patch("winflow.engine.is_dml_provider_available", return_value=True),
                patch("winflow.engine.get_ordered_hardware_gpus", return_value=[dgpu_4g, igpu]),
                patch("onnx_asr.load_model", side_effect=lambda *a, **kw: (cpu_calls.append(kw), cpu_model)[1]),
            ):
                cfg_cpu = AppConfig(engine_mode="local", local_model_size="parakeet-tdt-0.6b-v3", local_device="cpu")
                res_cpu = eng_cpu.process_audio(np.zeros(16000, dtype=np.float32), b"", cfg_cpu)
                assert cpu_calls[0]["providers"] == ["CPUExecutionProvider"]
                assert res_cpu.mode_used == "Local (Parakeet v3/CPU)"
        finally:
            eng_cpu.close()


if __name__ == "__main__":
    test_win32_struct_sizes()
    test_minimal_ui_has_no_overexplanation_or_examples()
    test_cleaner_disfluencies_and_commands()
    test_config_and_settings_ipc()
    test_alt_x_hook_and_win_h_passthrough()
    test_overlay_topmost_z_order_and_self_healing()
    test_overlay_pill_alpha_and_border_integrity()
    test_gemini_live_agreement_and_hinglish()
    test_unicode_sendinput_builder_and_audio_pcm_callback()
    test_auto_updater_github_check_and_download()
    test_bluetooth_hotplug_and_mic_resampling()
    test_offline_model_manager_download_and_delete()
    test_parakeet_tdt_v3_offline_manager_and_engine()
    test_gpu_priority_selection_and_directml_routing()
    print("All CI unit tests passed!")
