"""Generate crisp multi-size app icon (winflow.ico) and real native Rust v2.0.0 product/UI/installer screenshots."""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter, ImageFont

PROJECT_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(PROJECT_ROOT))

from winflow.overlay import render_orb_rgba_image

ASSETS_DIR = PROJECT_ROOT / "assets"
DOCS_IMG_DIR = PROJECT_ROOT / "docs" / "images"


def load_font(size: int, bold: bool = False, mono: bool = False) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    if mono:
        names = ["consolab.ttf", "consola.ttf"] if bold else ["consola.ttf"]
    elif bold:
        names = ["segoeuib.ttf", "arialbd.ttf"]
    else:
        names = ["segoeui.ttf", "arial.ttf"]
    for name in names:
        try:
            return ImageFont.truetype(name, size)
        except Exception:
            pass
    return ImageFont.load_default()


def draw_logo_mark(size: int = 512) -> Image.Image:
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    pad = int(size * 0.06)
    r = int(size * 0.24)
    for step in range(size - 2 * pad):
        t = step / max(1, (size - 2 * pad - 1))
        col = (
            int(58 + 38 * (1 - t)),
            int(104 + 44 * (1 - t)),
            int(242 + 13 * (1 - t)),
            255,
        )
        y = pad + step
        d.line([(pad, y), (size - pad, y)], fill=col)

    mask = Image.new("L", (size, size), 0)
    md = ImageDraw.Draw(mask)
    md.rounded_rectangle((pad, pad, size - pad, size - pad), radius=r, fill=255)
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    out.paste(img, (0, 0), mask)

    od = ImageDraw.Draw(out)
    od.rounded_rectangle(
        (pad, pad, size - pad, size - pad),
        radius=r,
        outline=(165, 198, 255, 110),
        width=max(2, size // 85),
    )

    cx = size // 2
    cy = size // 2
    bar_w = max(4, int(size * 0.072))
    gap = int(size * 0.125)
    heights = [0.24, 0.44, 0.60, 0.38, 0.22]
    offsets = [-2, -1, 0, 1, 2]
    for off, h_frac in zip(offsets, heights):
        bx = cx + off * gap
        bh = int(size * h_frac)
        od.rounded_rectangle(
            (bx - bar_w // 2, cy - bh // 2, bx + bar_w // 2, cy + bh // 2),
            radius=bar_w // 2,
            fill=(255, 255, 255, 250),
        )
    return out


def draw_keycap(draw: ImageDraw.ImageDraw, x: int, y: int, text: str, accent: bool = False) -> int:
    f = load_font(18, bold=True, mono=True)
    bbox = draw.textbbox((0, 0), text, font=f)
    tw = bbox[2] - bbox[0]
    w = tw + 28
    h = 38
    bg = (42, 66, 130, 255) if accent else (30, 34, 49, 255)
    bd = (108, 152, 255, 255) if accent else (66, 74, 102, 255)
    draw.rounded_rectangle((x, y + 2, x + w, y + h + 2), radius=9, fill=(8, 10, 16, 200))
    draw.rounded_rectangle((x, y, x + w, y + h), radius=9, fill=bg, outline=bd, width=2)
    draw.text((x + w // 2, y + h // 2), text, font=f, fill=(245, 248, 255, 255), anchor="mm")
    return w


def build_hero_banner() -> None:
    W, H = 1280, 620
    base = Image.new("RGBA", (W, H), (10, 12, 19, 255))

    glow = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    gd = ImageDraw.Draw(glow)
    gd.ellipse((680, -80, 1320, 520), fill=(66, 112, 255, 54))
    gd.ellipse((-120, 260, 520, 760), fill=(38, 196, 138, 34))
    glow = glow.filter(ImageFilter.GaussianBlur(85))
    base = Image.alpha_composite(base, glow)

    d = ImageDraw.Draw(base)

    for gx in range(0, W, 64):
        d.line([(gx, 0), (gx, H)], fill=(22, 26, 40, 255), width=1)
    for gy in range(0, H, 64):
        d.line([(0, gy), (W, gy)], fill=(22, 26, 40, 255), width=1)

    logo = draw_logo_mark(84)
    base.alpha_composite(logo, (72, 68))
    d.text((172, 92), "WinFlow", font=load_font(44, bold=True), fill=(246, 248, 255, 255), anchor="lm")
    d.rounded_rectangle((366, 75, 542, 109), radius=17, fill=(32, 48, 92, 240), outline=(92, 138, 255, 195), width=1)
    d.text((454, 92), "v2.0.0 • RUST", font=load_font(13, bold=True, mono=True), fill=(166, 198, 255, 255), anchor="mm")

    d.text((76, 188), "Native Rust Voice AI", font=load_font(48, bold=True), fill=(248, 250, 255, 255))
    d.text((76, 246), "for Windows 10 & 11.", font=load_font(48, bold=True), fill=(116, 162, 255, 255))

    d.text(
        (76, 326),
        "< 30 ms startup • ~9 MB installer • Win11 Mica • 0% GPU glass orb.",
        font=load_font(18),
        fill=(172, 181, 204, 255),
    )

    kx = 76
    ky = 392
    w1 = draw_keycap(d, kx, ky, "Alt", accent=True)
    d.text((kx + w1 + 12, ky + 19), "+", font=load_font(20, bold=True), fill=(155, 165, 190, 255), anchor="mm")
    w2 = draw_keycap(d, kx + w1 + 24, ky, "X", accent=True)
    d.text(
        (kx + w1 + 24 + w2 + 16, ky + 19),
        "Speak & Paste Anywhere",
        font=load_font(17, bold=True),
        fill=(232, 238, 252, 255),
        anchor="lm",
    )

    ky2 = 446
    w3 = draw_keycap(d, kx, ky2, "Win", accent=False)
    d.text((kx + w3 + 12, ky2 + 19), "+", font=load_font(20, bold=True), fill=(130, 140, 165, 255), anchor="mm")
    w4 = draw_keycap(d, kx + w3 + 24, ky2, "H", accent=False)
    d.text(
        (kx + w3 + 24 + w4 + 16, ky2 + 19),
        "Native Windows Voice Typing Untouched",
        font=load_font(16),
        fill=(154, 164, 188, 255),
        anchor="lm",
    )

    stats = [
        ("100% Native Rust", "~9 MB Setup • < 30 ms Boot", (98, 152, 255)),
        ("8 Cloud + ONNX Local", "Gemini Live, Groq, Parakeet…", (58, 212, 148)),
        ("Hinglish + English", "Licensed by Piyush Maurya", (255, 146, 92)),
    ]
    sx = 76
    for title, sub, dot_col in stats:
        d.rounded_rectangle((sx, 516, sx + 206, 578), radius=14, fill=(20, 23, 35, 245), outline=(44, 51, 76, 255), width=1)
        d.ellipse((sx + 16, 531, sx + 26, 541), fill=dot_col)
        d.text((sx + 34, 536), title, font=load_font(14, bold=True), fill=(242, 246, 255, 255), anchor="lm")
        d.text((sx + 16, 560), sub, font=load_font(12), fill=(146, 156, 182, 255), anchor="lm")
        sx += 218

    card_x1, card_y1, card_x2, card_y2 = 720, 88, 1212, 482
    d.rounded_rectangle((card_x1, card_y1, card_x2, card_y2), radius=20, fill=(20, 23, 34, 245), outline=(54, 62, 92, 255), width=2)
    for i, col in enumerate([(239, 68, 68), (245, 158, 11), (34, 197, 94)]):
        cx = card_x1 + 26 + i * 20
        cy = card_y1 + 24
        d.ellipse((cx - 6, cy - 6, cx + 6, cy + 6), fill=col)
    d.text((card_x1 + 98, card_y1 + 24), "Any Windows App", font=load_font(13, bold=True), fill=(142, 152, 178, 255), anchor="lm")
    d.line([(card_x1, card_y1 + 48), (card_x2, card_y1 + 48)], fill=(42, 48, 70, 255), width=1)

    d.text((card_x1 + 26, card_y1 + 74), "SPOKEN", font=load_font(11, bold=True), fill=(255, 118, 118, 255))
    d.rounded_rectangle((card_x1 + 24, card_y1 + 96, card_x2 - 24, card_y1 + 190), radius=12, fill=(30, 26, 36, 255), outline=(92, 52, 62, 220), width=1)
    raw_lines = [
        '"Um, hey team, can can we ship the release',
        'build today? New line let me let me know."',
    ]
    for idx, ln in enumerate(raw_lines):
        d.text((card_x1 + 40, card_y1 + 122 + idx * 24), ln, font=load_font(14), fill=(212, 186, 192, 255))

    d.text((card_x1 + 26, card_y1 + 214), "PASTED AT CURSOR", font=load_font(11, bold=True), fill=(74, 222, 148, 255))
    d.rounded_rectangle((card_x1 + 24, card_y1 + 236, card_x2 - 24, card_y1 + 344), radius=12, fill=(22, 35, 34, 255), outline=(52, 132, 96, 220), width=1)
    clean_lines = [
        "Hey team, can we ship the release build today?",
        "",
        "Let me know.|",
    ]
    for idx, ln in enumerate(clean_lines):
        d.text((card_x1 + 40, card_y1 + 256 + idx * 24), ln, font=load_font(15, bold=(idx == 0)), fill=(238, 252, 244, 255))

    orb_listen = render_orb_rgba_image("listening", canvas_px=138, frame_idx=11, audio_level=0.78)
    px = (card_x1 + card_x2 - orb_listen.width) // 2
    py = card_y2 - 58
    base.alpha_composite(orb_listen, (px, py))

    base.convert("RGB").save(DOCS_IMG_DIR / "hero-banner.png", quality=95)


def build_floating_pills_showcase() -> None:
    W, H = 1200, 340
    canvas = Image.new("RGBA", (W, H), (14, 16, 25, 255))
    d = ImageDraw.Draw(canvas)

    d.text(
        (W // 2, 40),
        "Native Rust 3D Liquid-Glass Circular Orb — < 0.2 ms Frame Time • 0% GPU • Zero Focus Steal",
        font=load_font(21, bold=True),
        fill=(242, 245, 255, 255),
        anchor="mm",
    )

    states = [
        ("listening", 3, 0.14, "Idle Loop (Alt+X)", "Calm refractive 3D glass sphere (~2 cm)"),
        ("listening", 14, 0.88, "Speaking (Voice-Reactive)", "Subtle iridescent glow & smooth resize"),
        ("live", 8, 0.76, "Gemini Live Streaming", "Real-time cursor typing while speaking"),
        ("success", 5, 0.62, "Pasted / Complete", "Emerald crystal shimmer & smooth dissolve"),
    ]

    positions = [(70, 96), (634, 96), (70, 212), (634, 212)]
    for (st, f_idx, lvl, title, sub), (cx, cy) in zip(states, positions):
        d.rounded_rectangle((cx, cy, cx + 496, cy + 98), radius=16, fill=(21, 24, 37, 255), outline=(46, 53, 80, 255), width=1)
        orb = render_orb_rgba_image(st, canvas_px=108, frame_idx=f_idx, audio_level=lvl)
        canvas.alpha_composite(orb, (cx + 18, cy - 5))
        d.text((cx + 142, cy + 36), title, font=load_font(16, bold=True), fill=(242, 246, 255, 255), anchor="lm")
        d.text((cx + 142, cy + 62), sub, font=load_font(13), fill=(158, 169, 196, 255), anchor="lm")

    canvas.convert("RGB").save(DOCS_IMG_DIR / "floating-pills-showcase.png", quality=95)


def _capture_hwnd_rgb(hwnd: int) -> Image.Image:
    rect = wt.RECT()
    ctypes.windll.user32.GetWindowRect(hwnd, ctypes.byref(rect))
    ww = rect.right - rect.left
    wh = rect.bottom - rect.top

    hdc_win = ctypes.windll.user32.GetWindowDC(hwnd)
    hdc_mem = ctypes.windll.gdi32.CreateCompatibleDC(hdc_win)
    hbmp = ctypes.windll.gdi32.CreateCompatibleBitmap(hdc_win, ww, wh)
    old = ctypes.windll.gdi32.SelectObject(hdc_mem, hbmp)
    ctypes.windll.user32.PrintWindow(hwnd, hdc_mem, 2)

    class BITMAPINFOHEADER(ctypes.Structure):
        _fields_ = [
            ("biSize", wt.DWORD),
            ("biWidth", wt.LONG),
            ("biHeight", wt.LONG),
            ("biPlanes", wt.WORD),
            ("biBitCount", wt.WORD),
            ("biCompression", wt.DWORD),
            ("biSizeImage", wt.DWORD),
            ("biXPelsPerMeter", wt.LONG),
            ("biYPelsPerMeter", wt.LONG),
            ("biClrUsed", wt.DWORD),
            ("biClrImportant", wt.DWORD),
        ]

    bmi = BITMAPINFOHEADER()
    bmi.biSize = ctypes.sizeof(BITMAPINFOHEADER)
    bmi.biWidth = ww
    bmi.biHeight = -wh
    bmi.biPlanes = 1
    bmi.biBitCount = 32
    bmi.biCompression = 0

    buf = ctypes.create_string_buffer(ww * wh * 4)
    ctypes.windll.gdi32.GetDIBits(hdc_mem, hbmp, 0, wh, buf, ctypes.byref(bmi), 0)

    ctypes.windll.gdi32.SelectObject(hdc_mem, old)
    ctypes.windll.gdi32.DeleteObject(hbmp)
    ctypes.windll.gdi32.DeleteDC(hdc_mem)
    ctypes.windll.user32.ReleaseDC(hwnd, hdc_win)

    return Image.frombuffer("RGBA", (ww, wh), buf, "raw", "BGRA", 0, 1).convert("RGB")


def capture_settings_tabs() -> None:
    """Launch the real compiled Rust + Wry + Windows 11 Mica WinFlow.exe --settings window and capture all 4 tabs."""
    winflow_exe = PROJECT_ROOT / "dist" / "WinFlow" / "WinFlow.exe"
    if not winflow_exe.is_file():
        print(f"Skipping UI capture: {winflow_exe} not found (run build_release.py first).")
        return

    with tempfile.TemporaryDirectory() as td:
        td_path = Path(td)
        cfg_path = td_path / "demo_config.json"
        demo_cfg = {
            "engine_mode": "cloud",
            "cloud_provider": "groq",
            "api_keys": {
                "groq": "demo_groq_key_for_screenshot_display_only",
                "gemini": "demo_gemini_key",
                "anthropic": "demo_claude_key",
                "xai": "demo_grok_key",
                "nvidia": "demo_nvidia_key",
            },
            "local_model_size": "parakeet-tdt-0.6b-v3",
            "local_device": "cpu",
            "language": "hinglish",
            "hotkey_mode": "hybrid",
            "remove_fillers": True,
            "smart_formatting": True,
            "style_mode": "clean",
            "ui_sounds": True,
            "sound_cues": True,
            "auto_check_updates": True,
            "custom_dictionary": "",
            "history": [
                {
                    "timestamp": "14:22:08",
                    "raw": "अरे um भाई अपना काम जल्दी कर दो",
                    "cleaned": "Bhai, apna kaam jaldi kar do.",
                    "mode": "Groq • Hinglish",
                    "latency_ms": 640,
                },
                {
                    "timestamp": "14:19:41",
                    "raw": "um let us schedule the review tomorrow morning",
                    "cleaned": "Let's schedule the review tomorrow morning.",
                    "mode": "Local (Parakeet TDT v3/CPU)",
                    "latency_ms": 115,
                },
            ],
        }
        cfg_path.write_text(json.dumps(demo_cfg, indent=2), encoding="utf-8")

        demo_models_dir = td_path / "demo_models"
        # Populate realistic ONNX model marker files (Tiny + Parakeet TDT v3)
        tiny_snap = demo_models_dir / "models--onnx-community--whisper-tiny" / "snapshots" / "main"
        (tiny_snap / "onnx").mkdir(parents=True, exist_ok=True)
        for fn in ("config.json", "vocab.json", "added_tokens.json"):
            (tiny_snap / fn).write_bytes(b"{}")
        with (tiny_snap / "onnx" / "encoder_model_quantized.onnx").open("wb") as f:
            f.seek(14_000_000 - 1)
            f.write(b"\x00")
        with (tiny_snap / "onnx" / "decoder_model_merged_quantized.onnx").open("wb") as f:
            f.seek(26_000_000 - 1)
            f.write(b"\x00")

        pk_snap = demo_models_dir / "models--istupakov--parakeet-tdt-0.6b-v3-onnx" / "snapshots" / "main"
        pk_snap.mkdir(parents=True, exist_ok=True)
        (pk_snap / "config.json").write_bytes(b"{}")
        (pk_snap / "vocab.txt").write_bytes(b"<blk> 0\n")
        for fn, sz in [
            ("encoder-model.int8.onnx", 618_000_000),
            ("decoder_joint-model.int8.onnx", 14_000_000),
            ("nemo128.onnx", 138_778),
        ]:
            with (pk_snap / fn).open("wb") as f:
                f.seek(sz - 1)
                f.write(b"\x00")

        tab_files = [
            (0, "settings-engine.png"),
            (1, "settings-models.png"),
            (2, "settings-cleanup.png"),
            (3, "settings-history.png"),
        ]

        for idx, fname in tab_files:
            env = os.environ.copy()
            env["WINFLOW_DATA_DIR"] = str(td_path)
            env["WINFLOW_INSTANCE_ID"] = f"_shot_{os.getpid()}_{idx}"
            proc = subprocess.Popen(
                [
                    str(winflow_exe),
                    "--settings",
                    f"--tab={idx}",
                    f"--config={cfg_path}",
                    f"--models-dir={demo_models_dir}",
                    "--auto-close-ms=6500",
                ],
                cwd=str(winflow_exe.parent),
                env=env,
            )
            try:
                hwnd = 0
                pid_c = wt.DWORD()
                for _ in range(55):
                    time.sleep(0.1)
                    found_hwnd = 0

                    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
                    def _enum_cb(h: int, _lp: int) -> bool:
                        nonlocal found_hwnd
                        if ctypes.windll.user32.IsWindowVisible(h):
                            ctypes.windll.user32.GetWindowThreadProcessId(h, ctypes.byref(pid_c))
                            if pid_c.value == proc.pid:
                                buf = ctypes.create_unicode_buffer(64)
                                ctypes.windll.user32.GetWindowTextW(h, buf, 64)
                                if buf.value == "WinFlow":
                                    found_hwnd = h
                                    return False
                        return True

                    ctypes.windll.user32.EnumWindows(_enum_cb, 0)
                    if found_hwnd:
                        hwnd = found_hwnd
                        break

                assert hwnd, f"Could not find native Rust WinFlow Settings HWND for tab {idx}!"
                time.sleep(1.1)
                shot = _capture_hwnd_rgb(hwnd)
                framed = Image.new("RGB", (shot.width + 48, shot.height + 48), (11, 13, 18))
                framed.paste(shot, (24, 24))
                framed.save(DOCS_IMG_DIR / fname, quality=95)
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=2.0)
                except Exception:
                    proc.kill()
                time.sleep(0.2)


def capture_installer_showcase() -> None:
    """Capture both the License view and the single-bar Installing view of WinFlow-Setup.exe."""
    setup_exe = PROJECT_ROOT / "release_artifacts" / "WinFlow-Setup.exe"
    if not setup_exe.exists():
        return

    shots: list[Image.Image] = []
    for args in ([], ["--preview-progress=64"]):
        proc = subprocess.Popen([str(setup_exe), *args], cwd=str(PROJECT_ROOT))
        try:
            hwnd = 0
            for _ in range(30):
                time.sleep(0.15)
                hwnd = ctypes.windll.user32.FindWindowW(None, "WinFlow Setup")
                if hwnd:
                    break
            time.sleep(0.65)
            if hwnd:
                shots.append(_capture_hwnd_rgb(hwnd))
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=2.0)
            except Exception:
                proc.kill()
            time.sleep(0.25)

    if len(shots) == 2:
        w1, h1 = shots[0].size
        w2, h2 = shots[1].size
        gap = 28
        pad = 28
        canvas = Image.new("RGB", (w1 + w2 + gap + pad * 2, max(h1, h2) + pad * 2), (11, 13, 18))
        canvas.paste(shots[0], (pad, pad))
        canvas.paste(shots[1], (pad + w1 + gap, pad))
        canvas.save(DOCS_IMG_DIR / "installer.png", quality=95)
        print("Saved docs/images/installer.png")


if __name__ == "__main__":
    ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    DOCS_IMG_DIR.mkdir(parents=True, exist_ok=True)

    logo_512 = draw_logo_mark(512)
    logo_512.save(ASSETS_DIR / "logo.png")
    logo_512.save(
        ASSETS_DIR / "winflow.ico",
        format="ICO",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    print("Saved assets/logo.png and assets/winflow.ico")

    build_hero_banner()
    print("Saved docs/images/hero-banner.png")

    build_floating_pills_showcase()
    print("Saved docs/images/floating-pills-showcase.png")

    capture_settings_tabs()
    print("Saved docs/images/settings-*.png")

    capture_installer_showcase()
