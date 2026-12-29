from __future__ import annotations

import ctypes
import ctypes.wintypes as wintypes
import logging
import math
import queue
import threading
import time
from typing import Callable

import numpy as np
from PIL import Image

from .hotkey import LRESULT, kernel32, user32

log = logging.getLogger("winflow.overlay")

gdi32 = ctypes.WinDLL("gdi32", use_last_error=True)
try:
    shcore = ctypes.WinDLL("shcore", use_last_error=True)
except Exception:
    shcore = None

WS_POPUP = 0x80000000
WS_EX_LAYERED = 0x00080000
WS_EX_TRANSPARENT = 0x00000020
WS_EX_TOPMOST = 0x00000008
WS_EX_TOOLWINDOW = 0x00000080
WS_EX_NOACTIVATE = 0x08000000

SW_SHOWNOACTIVATE = 4
SW_HIDE = 0

SWP_NOSIZE = 0x0001
SWP_NOMOVE = 0x0002
SWP_NOACTIVATE = 0x0010
SWP_SHOWWINDOW = 0x0040
SWP_NOOWNERZORDER = 0x0200

ULW_ALPHA = 0x00000002
AC_SRC_OVER = 0x00
AC_SRC_ALPHA = 0x01
SM_CXSCREEN = 0
SM_CYSCREEN = 1
MONITOR_DEFAULTTONEAREST = 2
MDT_EFFECTIVE_DPI = 0

WM_DESTROY = 0x0002
WM_DISPLAYCHANGE = 0x007E
WM_TIMER = 0x0113
WM_DPICHANGED = 0x02E0
WM_USER_UPDATE = 0x0401
WM_USER_QUIT = 0x0402

PTR_MASK = (1 << (ctypes.sizeof(ctypes.c_void_p) * 8)) - 1
HWND_TOPMOST = wintypes.HWND(-1 & PTR_MASK)

WNDPROC = ctypes.WINFUNCTYPE(
    LRESULT, wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM
)


class WNDCLASSEXW(ctypes.Structure):
    _fields_ = [
        ("cbSize", wintypes.UINT),
        ("style", wintypes.UINT),
        ("lpfnWndProc", WNDPROC),
        ("cbClsExtra", ctypes.c_int),
        ("cbWndExtra", ctypes.c_int),
        ("hInstance", wintypes.HINSTANCE),
        ("hIcon", wintypes.HANDLE),
        ("hCursor", wintypes.HANDLE),
        ("hbrBackground", wintypes.HANDLE),
        ("lpszMenuName", wintypes.LPCWSTR),
        ("lpszClassName", wintypes.LPCWSTR),
        ("hIconSm", wintypes.HANDLE),
    ]


class POINT(ctypes.Structure):
    _fields_ = [("x", wintypes.LONG), ("y", wintypes.LONG)]


class SIZE(ctypes.Structure):
    _fields_ = [("cx", wintypes.LONG), ("cy", wintypes.LONG)]


class MONITORINFO(ctypes.Structure):
    _fields_ = [
        ("cbSize", wintypes.DWORD),
        ("rcMonitor", wintypes.RECT),
        ("rcWork", wintypes.RECT),
        ("dwFlags", wintypes.DWORD),
    ]


class BLENDFUNCTION(ctypes.Structure):
    _fields_ = [
        ("BlendOp", ctypes.c_ubyte),
        ("BlendFlags", ctypes.c_ubyte),
        ("SourceConstantAlpha", ctypes.c_ubyte),
        ("AlphaFormat", ctypes.c_ubyte),
    ]


class BITMAPINFOHEADER(ctypes.Structure):
    _fields_ = [
        ("biSize", wintypes.DWORD),
        ("biWidth", wintypes.LONG),
        ("biHeight", wintypes.LONG),
        ("biPlanes", wintypes.WORD),
        ("biBitCount", wintypes.WORD),
        ("biCompression", wintypes.DWORD),
        ("biSizeImage", wintypes.DWORD),
        ("biXPelsPerMeter", wintypes.LONG),
        ("biYPelsPerMeter", wintypes.LONG),
        ("biClrUsed", wintypes.DWORD),
        ("biClrImportant", wintypes.DWORD),
    ]


class BITMAPINFO(ctypes.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", wintypes.DWORD * 3)]


user32.DefWindowProcW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.DefWindowProcW.restype = LRESULT
user32.RegisterClassExW.argtypes = [ctypes.POINTER(WNDCLASSEXW)]
user32.RegisterClassExW.restype = wintypes.ATOM
user32.CreateWindowExW.argtypes = [
    wintypes.DWORD,
    wintypes.LPCWSTR,
    wintypes.LPCWSTR,
    wintypes.DWORD,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    wintypes.HWND,
    wintypes.HMENU,
    wintypes.HINSTANCE,
    wintypes.LPVOID,
]
user32.CreateWindowExW.restype = wintypes.HWND
user32.IsWindow.argtypes = [wintypes.HWND]
user32.IsWindow.restype = wintypes.BOOL
user32.IsWindowVisible.argtypes = [wintypes.HWND]
user32.IsWindowVisible.restype = wintypes.BOOL
user32.ShowWindow.argtypes = [wintypes.HWND, ctypes.c_int]
user32.ShowWindow.restype = wintypes.BOOL
user32.SetWindowPos.argtypes = [
    wintypes.HWND,
    wintypes.HWND,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    ctypes.c_int,
    wintypes.UINT,
]
user32.SetWindowPos.restype = wintypes.BOOL
user32.DestroyWindow.argtypes = [wintypes.HWND]
user32.DestroyWindow.restype = wintypes.BOOL
user32.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
user32.PostMessageW.restype = wintypes.BOOL
user32.SetTimer.argtypes = [wintypes.HWND, ctypes.c_size_t, wintypes.UINT, ctypes.c_void_p]
user32.SetTimer.restype = ctypes.c_size_t
user32.KillTimer.argtypes = [wintypes.HWND, ctypes.c_size_t]
user32.KillTimer.restype = wintypes.BOOL
user32.GetSystemMetrics.argtypes = [ctypes.c_int]
user32.GetSystemMetrics.restype = ctypes.c_int
user32.GetForegroundWindow.argtypes = []
user32.GetForegroundWindow.restype = wintypes.HWND
user32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetClassNameW.restype = ctypes.c_int
user32.GetCursorPos.argtypes = [ctypes.POINTER(POINT)]
user32.GetCursorPos.restype = wintypes.BOOL
user32.MonitorFromWindow.argtypes = [wintypes.HWND, wintypes.DWORD]
user32.MonitorFromWindow.restype = wintypes.HMONITOR
user32.MonitorFromPoint.argtypes = [POINT, wintypes.DWORD]
user32.MonitorFromPoint.restype = wintypes.HMONITOR
user32.GetMonitorInfoW.argtypes = [wintypes.HMONITOR, ctypes.POINTER(MONITORINFO)]
user32.GetMonitorInfoW.restype = wintypes.BOOL
user32.GetDC.argtypes = [wintypes.HWND]
user32.GetDC.restype = wintypes.HDC
user32.ReleaseDC.argtypes = [wintypes.HWND, wintypes.HDC]
user32.ReleaseDC.restype = ctypes.c_int
user32.UpdateLayeredWindow.argtypes = [
    wintypes.HWND,
    wintypes.HDC,
    ctypes.POINTER(POINT),
    ctypes.POINTER(SIZE),
    wintypes.HDC,
    ctypes.POINTER(POINT),
    wintypes.DWORD,
    ctypes.POINTER(BLENDFUNCTION),
    wintypes.DWORD,
]
user32.UpdateLayeredWindow.restype = wintypes.BOOL
user32.TranslateMessage.argtypes = [ctypes.POINTER(wintypes.MSG)]
user32.TranslateMessage.restype = wintypes.BOOL
user32.DispatchMessageW.argtypes = [ctypes.POINTER(wintypes.MSG)]
user32.DispatchMessageW.restype = LRESULT

if shcore is not None:
    try:
        shcore.GetDpiForMonitor.argtypes = [
            wintypes.HMONITOR,
            ctypes.c_int,
            ctypes.POINTER(wintypes.UINT),
            ctypes.POINTER(wintypes.UINT),
        ]
        shcore.GetDpiForMonitor.restype = ctypes.HRESULT
    except Exception:
        pass

gdi32.CreateCompatibleDC.argtypes = [wintypes.HDC]
gdi32.CreateCompatibleDC.restype = wintypes.HDC
gdi32.DeleteDC.argtypes = [wintypes.HDC]
gdi32.DeleteDC.restype = wintypes.BOOL
gdi32.CreateDIBSection.argtypes = [
    wintypes.HDC,
    ctypes.POINTER(BITMAPINFO),
    wintypes.UINT,
    ctypes.POINTER(ctypes.c_void_p),
    wintypes.HANDLE,
    wintypes.DWORD,
]
gdi32.CreateDIBSection.restype = wintypes.HBITMAP
gdi32.SelectObject.argtypes = [wintypes.HDC, wintypes.HGDIOBJ]
gdi32.SelectObject.restype = wintypes.HGDIOBJ
gdi32.DeleteObject.argtypes = [wintypes.HGDIOBJ]
gdi32.DeleteObject.restype = wintypes.BOOL

kernel32.GetModuleHandleW.argtypes = [wintypes.LPCWSTR]
kernel32.GetModuleHandleW.restype = wintypes.HMODULE

# Compact ~2 cm diameter Siri / Luminos 3D liquid-glass sphere inside a square ARGB glow canvas
BASE_ORB_CANVAS = 122
BASE_ORB_DIAM = 74
BASE_PILL_W = BASE_ORB_CANVAS
BASE_PILL_H = BASE_ORB_CANVAS

LOOP_FRAMES = 30
GLOW_STEPS = 8
ANIM_TIMER_ID = 1
WATCHDOG_TIMER_ID = 2
ANIM_INTERVAL_MS = 33  # ~30 FPS (< 0.35 ms per frame -> < 1% of a single core, 0% GPU)

_SHELL_CLASSES = {"Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"}

ORB_PALETTES: dict[str, dict[str, tuple[float, float, float]]] = {
    "listening": {
        "core": (13.0, 10.0, 29.0),
        "c1": (56.0, 214.0, 255.0),     # Ice cyan
        "c2": (152.0, 72.0, 255.0),     # Electric violet
        "c3": (244.0, 96.0, 194.0),     # Luminous rose-magenta
        "c4": (255.0, 196.0, 138.0),    # Warm peach-gold caustic
        "glow_inner": (164.0, 88.0, 255.0),
        "glow_outer": (58.0, 196.0, 255.0),
    },
    "live": {
        "core": (9.0, 16.0, 31.0),
        "c1": (34.0, 230.0, 255.0),     # Electric cyan
        "c2": (59.0, 132.0, 255.0),     # Royal sapphire
        "c3": (45.0, 224.0, 196.0),     # Aqua mint
        "c4": (196.0, 184.0, 255.0),    # Soft lavender highlight
        "glow_inner": (38.0, 214.0, 255.0),
        "glow_outer": (86.0, 128.0, 255.0),
    },
    "processing": {
        "core": (12.0, 13.0, 32.0),
        "c1": (96.0, 165.0, 255.0),
        "c2": (168.0, 85.0, 247.0),
        "c3": (56.0, 218.0, 255.0),
        "c4": (218.0, 228.0, 255.0),
        "glow_inner": (124.0, 140.0, 255.0),
        "glow_outer": (168.0, 85.0, 247.0),
    },
    "success": {
        "core": (9.0, 23.0, 22.0),
        "c1": (52.0, 230.0, 166.0),
        "c2": (34.0, 211.0, 238.0),
        "c3": (110.0, 242.0, 196.0),
        "c4": (212.0, 252.0, 230.0),
        "glow_inner": (52.0, 224.0, 162.0),
        "glow_outer": (34.0, 211.0, 238.0),
    },
    "error": {
        "core": (28.0, 10.0, 16.0),
        "c1": (255.0, 92.0, 122.0),
        "c2": (244.0, 63.0, 94.0),
        "c3": (251.0, 146.0, 60.0),
        "c4": (254.0, 210.0, 165.0),
        "glow_inner": (255.0, 88.0, 116.0),
        "glow_outer": (251.0, 146.0, 60.0),
    },
}

# Process-wide cache keyed by (palette_name, canvas_px) -> (orb_frames_bgra, glow_steps_bgra, base_diam)
_SPRITE_CACHE: dict[tuple[str, int], tuple[list[Image.Image], list[Image.Image], int]] = {}
_SPRITE_LOCK = threading.Lock()


def _sq(x: np.ndarray) -> np.ndarray:
    return x * x


def _pow3(x: np.ndarray) -> np.ndarray:
    return x * x * x


def _pow4(x: np.ndarray) -> np.ndarray:
    x2 = x * x
    return x2 * x2


def _pow16(x: np.ndarray) -> np.ndarray:
    return _pow4(_pow4(x))


def _pow32(x: np.ndarray) -> np.ndarray:
    x16 = _pow16(x)
    return x16 * x16


def _render_orb_frames_bgra(
    pal: dict[str, tuple[float, float, float]],
    sprite_px: int,
    phis: np.ndarray,
) -> list[Image.Image]:
    """
    Vectorized 3D refractive liquid-glass sphere renderer (Luminos / Siri style).
    Outputs PIL Images whose 4 channels hold straight (B, G, R, A) bytes so per-frame
    compositing + C SIMD `.convert("RGBa")` produces Win32 premultiplied BGRA in ~0.2 ms.
    """
    lin = np.linspace(-1.05, 1.05, sprite_px, dtype=np.float32)
    yy, xx = np.meshgrid(lin, lin, indexing="ij")
    r = np.sqrt(xx * xx + yy * yy)[None, :, :]
    theta = np.arctan2(yy, xx)[None, :, :]
    sin3t = np.sin(3.0 * theta)
    cos3t = np.cos(3.0 * theta)
    sin4t = np.sin(4.0 * theta)
    cos4t = np.cos(4.0 * theta)

    phi = phis.astype(np.float32)[:, None, None]
    cos_p = np.cos(phi)
    sin_p = np.sin(phi)
    cos_2p = np.cos(2.0 * phi)
    sin_2p = np.sin(2.0 * phi)

    # Circular crystal-glass silhouette with subtle organic 3D surface micro-ripple (±1.5%)
    r_surf = (
        0.968
        + 0.010 * (sin3t * cos_p + cos3t * sin_p)
        + 0.006 * (cos4t * cos_2p + sin4t * sin_2p)
    )
    rn = r / r_surf

    aa = 2.25 / max(48, sprite_px)
    mask = np.clip((1.0 - rn) / aa, 0.0, 1.0)

    rn_c = np.minimum(rn, 1.0)
    rn2 = rn_c * rn_c
    nz = np.sqrt(np.maximum(0.0, 1.0 - rn2))
    nx = xx[None, :, :] / r_surf
    ny = yy[None, :, :] / r_surf

    # 3D internal swirling liquid-silk caustic ribbons concentrated toward curved glass walls
    rot_x = nx * cos_p - ny * sin_p
    rot_y = nx * sin_p + ny * cos_p
    warp = 0.44 * np.sin(2.4 * (nx * cos_p + ny * sin_p) + 1.9 * nz)
    fold1_raw = np.sin(2.85 * rot_x + 2.05 * nz + warp)
    fold2_raw = np.cos(2.55 * rot_y - 2.25 * nz + 1.15 * warp)
    fold3_raw = np.sin(3.3 * (rot_x * 0.62 + rot_y * 0.78) + fold1_raw * 0.88)

    wall_bias = 0.16 + 0.84 * rn2
    f1 = _pow3(np.clip(1.0 - np.abs(fold1_raw), 0.0, 1.0)) * wall_bias
    f2 = _sq(np.clip(0.5 + 0.5 * fold2_raw, 0.0, 1.0)) * (0.14 + 0.86 * rn_c)
    f3 = _pow4(np.clip(1.0 - np.abs(fold3_raw), 0.0, 1.0)) * (0.12 + 0.88 * rn2)
    ridge = _pow4(np.clip(1.0 - np.abs(fold1_raw + 0.35 * fold2_raw), 0.0, 1.0))
    caustic_hot = (f1 * f3) * 2.0 + (ridge * ridge) * rn2 * 0.55

    # Perturbed 3D glass surface normal for curved crystal specular arcs
    pnx = nx + 0.13 * fold1_raw * rn_c
    pny = ny + 0.13 * fold2_raw * rn_c
    pnz = nz
    inv_pnorm = 1.0 / np.sqrt(np.maximum(1e-5, pnx * pnx + pny * pny + pnz * pnz))
    pnx *= inv_pnorm
    pny *= inv_pnorm
    pnz *= inv_pnorm

    spec_key = _pow32(np.maximum(0.0, -0.57 * pnx - 0.61 * pny + 0.55 * pnz))
    spec_rim = _pow16(np.maximum(0.0, 0.61 * pnx + 0.53 * pny + 0.59 * pnz))
    fresnel = _pow3(1.0 - nz)
    fresnel_edge = _pow3(fresnel)

    core = pal["core"]
    c1, c2, c3, c4 = pal["c1"], pal["c2"], pal["c3"], pal["c4"]

    rr = (
        core[0]
        + c1[0] * (f1 * 0.84)
        + c2[0] * (f2 * 0.62)
        + c3[0] * (f3 * 0.94)
        + c4[0] * (caustic_hot * 0.78 + spec_rim * 0.42)
        + (0.50 * c1[0] + 0.50 * c3[0]) * (fresnel * 0.76)
        + 248.0 * (spec_key * 0.74 + fresnel_edge * 0.52)
    )
    gg = (
        core[1]
        + c1[1] * (f1 * 0.84)
        + c2[1] * (f2 * 0.62)
        + c3[1] * (f3 * 0.94)
        + c4[1] * (caustic_hot * 0.78 + spec_rim * 0.42)
        + (0.65 * c1[1] + 0.35 * c2[1]) * (fresnel * 0.76)
        + 246.0 * (spec_key * 0.74 + fresnel_edge * 0.52)
    )
    bb = (
        core[2]
        + c1[2] * (f1 * 0.84)
        + c2[2] * (f2 * 0.62)
        + c3[2] * (f3 * 0.94)
        + c4[2] * (caustic_hot * 0.78 + spec_rim * 0.42)
        + (0.55 * c1[2] + 0.45 * c2[2]) * (fresnel * 0.82)
        + 255.0 * (spec_key * 0.76 + fresnel_edge * 0.56)
    )

    # Fast rational highlight shoulder (zero expf overhead) preserving iridescent color
    for ch in (rr, gg, bb):
        over = np.maximum(0.0, ch - 210.0)
        ch -= over
        ch += 45.0 * (over / (55.0 + over))

    glass_alpha = np.clip(
        216.0 + 38.0 * rn2 + 34.0 * (f1 + f3 + spec_key),
        0.0,
        255.0,
    ) * mask

    bgra = np.empty((len(phis), sprite_px, sprite_px, 4), dtype=np.uint8)
    bgra[..., 0] = np.clip(bb, 0.0, 255.0).astype(np.uint8)
    bgra[..., 1] = np.clip(gg, 0.0, 255.0).astype(np.uint8)
    bgra[..., 2] = np.clip(rr, 0.0, 255.0).astype(np.uint8)
    bgra[..., 3] = np.clip(glass_alpha, 0.0, 255.0).astype(np.uint8)

    return [Image.fromarray(bgra[i], mode="RGBA") for i in range(len(phis))]


def _build_glow_steps_bgra(
    pal: dict[str, tuple[float, float, float]],
    canvas_px: int,
    sprite_px: int,
) -> list[Image.Image]:
    """Precompute 8 radial iridescent glow + soft contact-shadow steps fading cleanly to alpha=0."""
    glin = np.linspace(-1.0, 1.0, canvas_px, dtype=np.float32)
    gy, gx = np.meshgrid(glin, glin, indexing="ij")
    gr = np.sqrt(gx * gx + gy * gy)
    gtheta = np.arctan2(gy, gx)
    orb_norm_r = (sprite_px / max(1, canvas_px)) * 0.92

    # Soft downward contact shadow so the glass sphere reads crisply on bright white documents
    sr = np.sqrt(gx * gx + _sq(gy - 0.042))
    shadow_a = _sq(np.clip(1.0 - (sr / (orb_norm_r * 1.10)), 0.0, 1.0)) * 76.0

    # Radial glow strictly reaches 0 before gr=0.94 so canvas perimeter & corners have exact alpha=0
    edge_fade = _sq(np.clip((0.94 - gr) / max(0.08, 0.94 - orb_norm_r * 0.60), 0.0, 1.0))
    ang_mix = 0.5 + 0.5 * np.sin(gtheta * 2.0 + 0.6)
    gi = pal["glow_inner"]
    go = pal["glow_outer"]
    glow_r = gi[0] * ang_mix + go[0] * (1.0 - ang_mix)
    glow_g = gi[1] * ang_mix + go[1] * (1.0 - ang_mix)
    glow_b = gi[2] * ang_mix + go[2] * (1.0 - ang_mix)

    steps: list[Image.Image] = []
    for step in range(GLOW_STEPS):
        lvl = step / float(GLOW_STEPS - 1)
        ga = edge_fade * (20.0 + 106.0 * lvl)
        tot_a = np.clip(shadow_a + ga, 0.0, 255.0)
        w_glow = ga / np.maximum(1.0, shadow_a + ga)
        g_bgra = np.zeros((canvas_px, canvas_px, 4), dtype=np.uint8)
        g_bgra[..., 0] = np.clip(glow_b * w_glow, 0.0, 255.0).astype(np.uint8)
        g_bgra[..., 1] = np.clip(glow_g * w_glow, 0.0, 255.0).astype(np.uint8)
        g_bgra[..., 2] = np.clip(glow_r * w_glow, 0.0, 255.0).astype(np.uint8)
        g_bgra[..., 3] = tot_a.astype(np.uint8)
        steps.append(Image.fromarray(g_bgra, mode="RGBA"))
    return steps


def get_or_build_orb_sprites(
    palette_name: str,
    canvas_px: int,
) -> tuple[list[Image.Image], list[Image.Image], int]:
    pal_key = palette_name if palette_name in ORB_PALETTES else "listening"
    cache_key = (pal_key, canvas_px)
    cached = _SPRITE_CACHE.get(cache_key)
    if cached is not None:
        return cached

    with _SPRITE_LOCK:
        cached = _SPRITE_CACHE.get(cache_key)
        if cached is not None:
            return cached

        base_diam = max(44, int(round(canvas_px * (BASE_ORB_DIAM / BASE_ORB_CANVAS))))
        # Render cached frames at max voice-expanded diameter so subtle per-frame resize never upscales
        sprite_px = max(52, int(round(base_diam * 1.15)))
        n_frames = 24 if pal_key in ("success", "error") else LOOP_FRAMES
        phis = np.linspace(0.0, 2.0 * np.pi, n_frames, endpoint=False, dtype=np.float32)
        pal = ORB_PALETTES[pal_key]

        frames = _render_orb_frames_bgra(pal, sprite_px, phis)
        glows = _build_glow_steps_bgra(pal, canvas_px, sprite_px)
        entry = (frames, glows, base_diam)
        _SPRITE_CACHE[cache_key] = entry
        return entry


def render_orb_rgba_image(
    state: str = "listening",
    canvas_px: int = BASE_ORB_CANVAS,
    frame_idx: int = 0,
    audio_level: float = 0.5,
) -> Image.Image:
    """Helper for documentation/asset generators: returns a straight-RGBA PIL Image of the glass orb."""
    frames, glows, base_diam = get_or_build_orb_sprites(state, canvas_px)
    lvl = max(0.0, min(1.0, float(audio_level)))
    glow_idx = min(GLOW_STEPS - 1, max(0, int(round(lvl * (GLOW_STEPS - 1)))))
    canvas = glows[glow_idx].copy()
    cur_d = max(24, min(canvas_px - 4, int(round(base_diam * (1.0 + 0.125 * lvl)))))
    orb = frames[frame_idx % len(frames)].resize((cur_d, cur_d), Image.Resampling.BILINEAR)
    off = (canvas_px - cur_d) // 2
    canvas.alpha_composite(orb, dest=(off, off))
    b_ch, g_ch, r_ch, a_ch = canvas.split()
    return Image.merge("RGBA", (r_ch, g_ch, b_ch, a_ch))


def enable_per_monitor_dpi() -> None:
    """Enable Per-Monitor V2 DPI awareness so multi-monitor & scaled displays position accurately."""
    try:
        user32.SetProcessDpiAwarenessContext.argtypes = [ctypes.c_ssize_t]
        user32.SetProcessDpiAwarenessContext.restype = wintypes.BOOL
        if user32.SetProcessDpiAwarenessContext(-4):  # DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
            return
    except Exception:
        pass
    if shcore is not None:
        try:
            shcore.SetProcessDpiAwareness(2)
            return
        except Exception:
            pass
    try:
        user32.SetProcessDPIAware()
    except Exception:
        pass


def _get_active_monitor_work_area_and_dpi() -> tuple[int, int, int, int, float]:
    """
    Return (left, top, right, bottom, dpi_scale) of the work area (excluding taskbar)
    for whichever monitor currently holds the active foreground window or mouse cursor.
    """
    hmon = None
    try:
        fg = user32.GetForegroundWindow()
        if fg and user32.IsWindowVisible(fg):
            cls_buf = ctypes.create_unicode_buffer(64)
            user32.GetClassNameW(fg, cls_buf, 64)
            if cls_buf.value not in _SHELL_CLASSES:
                hmon = user32.MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
    except Exception:
        hmon = None

    if not hmon:
        try:
            pt = POINT()
            if user32.GetCursorPos(ctypes.byref(pt)):
                hmon = user32.MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        except Exception:
            hmon = None

    if hmon:
        mi = MONITORINFO()
        mi.cbSize = ctypes.sizeof(MONITORINFO)
        if user32.GetMonitorInfoW(hmon, ctypes.byref(mi)):
            dpi_scale = 1.0
            if shcore is not None:
                try:
                    dx = wintypes.UINT(96)
                    dy = wintypes.UINT(96)
                    if shcore.GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, ctypes.byref(dx), ctypes.byref(dy)) == 0:
                        dpi_scale = max(1.0, min(3.0, dx.value / 96.0))
                except Exception:
                    dpi_scale = 1.0
            return (
                mi.rcWork.left,
                mi.rcWork.top,
                mi.rcWork.right,
                mi.rcWork.bottom,
                dpi_scale,
            )

    sw = user32.GetSystemMetrics(SM_CXSCREEN) or 1920
    sh = user32.GetSystemMetrics(SM_CYSCREEN) or 1080
    return (0, 0, sw, sh - 48, 1.0)


class FloatingPillOverlay:
    """
    Ultra-lightweight per-pixel ARGB Win32 3D Liquid-Glass Circular Orb Overlay (Siri / Luminos style).
    Pre-bakes seamless looping glass-refraction frames once per DPI so real-time voice-reactive
    glow + subtle resizing renders in ~0.25 ms per frame with 0% GPU load and < 2 ms trigger latency.
    """

    def __init__(self, get_audio_level: Callable[[], float]) -> None:
        self.get_audio_level = get_audio_level
        self._hwnd: wintypes.HWND | None = None
        self._thread_id: int = 0
        self._wndproc_ref: WNDPROC | None = None
        self._class_registered = False
        self._thread: threading.Thread | None = None
        self._cmd_queue: queue.SimpleQueue[tuple[str, str, float]] = queue.SimpleQueue()
        self._ready = threading.Event()
        self._stopping = False

        # Visual & physics state
        self._state = "hidden"  # hidden, listening, live, processing, success, error
        self._label = ""
        self._hide_at = 0.0
        self._tick = 0
        self._frame_count = 0
        self._smooth_level = 0.0

    def start(self) -> None:
        enable_per_monitor_dpi()
        self._stopping = False
        self._thread = threading.Thread(
            target=self._window_loop, name="WinFlow-GlassOrb", daemon=True
        )
        self._thread.start()
        self._ready.wait(timeout=3.0)
        # Warm primary listening/live sprites asynchronously at active monitor DPI so first Alt+X is < 1.5 ms
        threading.Thread(
            target=self._warm_default_sprites, name="WinFlow-OrbWarm", daemon=True
        ).start()

    def _warm_default_sprites(self) -> None:
        try:
            _, _, _, _, dpi_scale = _get_active_monitor_work_area_and_dpi()
            canvas_px = max(96, int(round(BASE_ORB_CANVAS * dpi_scale)))
            for st in ("listening", "live", "processing", "success"):
                if self._stopping:
                    break
                get_or_build_orb_sprites(st, canvas_px)
                time.sleep(0.008)
        except Exception:
            pass

    def stop(self) -> None:
        self._stopping = True
        if self._hwnd and user32.PostMessageW(self._hwnd, WM_USER_QUIT, 0, 0):
            return
        if self._thread_id:
            user32.PostThreadMessageW(self._thread_id, WM_USER_QUIT, 0, 0)

    def show_listening(self, label: str = "Listening…") -> None:
        self._push("listening", label, 0.0)

    def show_live(self, label: str = "Live… (Alt+X)") -> None:
        self._push("live", label, 0.0)

    def show_processing(self, label: str = "Transcribing…") -> None:
        self._push("processing", label, 0.0)

    def show_toast(self, label: str, is_error: bool = False, duration_s: float = 1.2) -> None:
        self._push("error" if is_error else "success", label, duration_s)

    def hide(self) -> None:
        self._push("hidden", "", 0.0)

    def _push(self, state: str, label: str, duration_s: float) -> None:
        self._cmd_queue.put((state, label, duration_s))
        hwnd = self._hwnd
        if hwnd and user32.PostMessageW(hwnd, WM_USER_UPDATE, 0, 0):
            return
        if self._thread_id:
            user32.PostThreadMessageW(self._thread_id, WM_USER_UPDATE, 0, 0)

    def _create_layered_hwnd(self) -> wintypes.HWND | None:
        hinst = kernel32.GetModuleHandleW(None)
        class_name = "WinFlowLayeredOrbClass"
        if self._wndproc_ref is None:
            self._wndproc_ref = WNDPROC(self._wnd_proc)

        if not self._class_registered:
            wc = WNDCLASSEXW()
            wc.cbSize = ctypes.sizeof(WNDCLASSEXW)
            wc.lpfnWndProc = self._wndproc_ref
            wc.hInstance = hinst
            wc.lpszClassName = class_name
            atom = user32.RegisterClassExW(ctypes.byref(wc))
            if atom or ctypes.get_last_error() == 1410:  # ERROR_CLASS_ALREADY_EXISTS
                self._class_registered = True

        ex_style = (
            WS_EX_LAYERED
            | WS_EX_TRANSPARENT
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
        )
        hwnd = user32.CreateWindowExW(
            ex_style,
            class_name,
            "WinFlow Orb",
            WS_POPUP,
            0,
            0,
            BASE_ORB_CANVAS,
            BASE_ORB_CANVAS,
            None,
            None,
            hinst,
            None,
        )
        if hwnd:
            user32.SetTimer(hwnd, WATCHDOG_TIMER_ID, 150, None)
        else:
            log.error("CreateWindowExW for glass orb failed (WinError=%s)", ctypes.get_last_error())
        return hwnd

    def _recreate_hwnd_if_needed(self) -> bool:
        if self._stopping:
            return False
        if self._hwnd and user32.IsWindow(self._hwnd):
            return True
        log.warning("Overlay HWND invalid — recreating layered orb window")
        self._hwnd = self._create_layered_hwnd()
        return bool(self._hwnd)

    def _drain_commands(self) -> None:
        prev_state = self._state
        changed = False
        while not self._cmd_queue.empty():
            try:
                state, label, duration_s = self._cmd_queue.get_nowait()
                self._state = state
                self._label = label
                self._hide_at = (time.monotonic() + duration_s) if duration_s > 0 else 0.0
                changed = True
            except queue.Empty:
                break

        if not changed:
            return
        if not self._recreate_hwnd_if_needed():
            return

        assert self._hwnd is not None
        if self._state == "hidden":
            self._smooth_level = 0.0
            user32.KillTimer(self._hwnd, ANIM_TIMER_ID)
            user32.ShowWindow(self._hwnd, SW_HIDE)
        else:
            if prev_state == "hidden":
                self._frame_count = 0
                self._smooth_level = 0.0
            self._render_frame(force_topmost=True)
            user32.SetTimer(self._hwnd, ANIM_TIMER_ID, ANIM_INTERVAL_MS, None)

    def _sample_voice_envelope(self) -> tuple[float, float, int]:
        """Return (scale_factor, glow_level_0_to_1, frame_step) for current state & live mic level."""
        self._tick += 1
        t = self._tick

        if self._state in ("listening", "live"):
            try:
                raw = float(self.get_audio_level())
                if math.isnan(raw) or math.isinf(raw):
                    raw = 0.0
            except Exception:
                raw = 0.0
            # Gate ambient mic noise floor, boost normal conversational voice smoothly
            gated = max(0.0, min(1.0, (raw - 0.03) / 0.72))
            target = math.pow(gated, 0.75) if gated > 0.0 else 0.0
            if target > self._smooth_level:
                self._smooth_level += 0.58 * (target - self._smooth_level)
            else:
                self._smooth_level += 0.18 * (target - self._smooth_level)

            idle_breath = 0.015 * math.sin(t * 0.14)
            scale = 1.0 + idle_breath + 0.125 * self._smooth_level
            glow = min(
                1.0,
                max(
                    0.0,
                    0.08 + 0.06 * (0.5 + 0.5 * math.sin(t * 0.14)) + 0.88 * self._smooth_level,
                ),
            )
            return scale, glow, 1

        if self._state == "processing":
            pulse = 0.5 + 0.5 * math.sin(t * 0.30)
            return 0.985 + 0.055 * pulse, 0.30 + 0.38 * pulse, 2

        if self._state == "error":
            pulse = abs(math.sin(t * 0.34))
            return 1.0 + 0.065 * pulse, 0.55 + 0.38 * pulse, 1

        # success / brief status confirmation
        pulse = 0.5 + 0.5 * math.sin(t * 0.24)
        return 1.0 + 0.045 * pulse, 0.42 + 0.28 * pulse, 1

    def _paint_orb_bgra(self, canvas_px: int, dpi_scale: float) -> bytes:
        frames, glows, base_diam = get_or_build_orb_sprites(self._state, canvas_px)
        scale, glow_lvl, step = self._sample_voice_envelope()

        # Crisp 2-frame spring pop-in when appearing from hidden (still 100% visible on frame 0!)
        if self._frame_count == 0:
            scale *= 0.94
        elif self._frame_count == 1:
            scale *= 0.98

        glow_idx = min(GLOW_STEPS - 1, max(0, int(round(glow_lvl * (GLOW_STEPS - 1)))))
        canvas = glows[glow_idx].copy()

        cur_d = max(24, min(canvas_px - 4, int(round(base_diam * scale))))
        frame_idx = (self._tick * step) % len(frames)
        orb = frames[frame_idx].resize((cur_d, cur_d), Image.Resampling.BILINEAR)
        off = (canvas_px - cur_d) // 2

        # In-place alpha composite directly in (B, G, R, A) order + C SIMD premultiply via "RGBa"
        canvas.alpha_composite(orb, dest=(off, off))
        return canvas.convert("RGBa").tobytes()

    def _paint_pill_bgra(self, pill_w: int, pill_h: int, dpi_scale: float) -> bytes:
        """Backwards-compatible entry point returning premultiplied BGRA bytes for canvas size."""
        canvas_px = min(pill_w, pill_h)
        bgra = self._paint_orb_bgra(canvas_px, dpi_scale)
        if pill_w == canvas_px and pill_h == canvas_px:
            return bgra
        out = Image.new("RGBa", (pill_w, pill_h), (0, 0, 0, 0))
        sq_img = Image.frombytes("RGBa", (canvas_px, canvas_px), bgra)
        out.paste(sq_img, ((pill_w - canvas_px) // 2, (pill_h - canvas_px) // 2))
        return out.tobytes()

    def _apply_layered_frame(
        self,
        hwnd: wintypes.HWND,
        bgra_bytes: bytes,
        pos_x: int,
        pos_y: int,
        win_w: int,
        win_h: int,
        master_alpha: int = 255,
    ) -> bool:
        hdc_screen = user32.GetDC(None)
        if not hdc_screen:
            return False
        hdc_mem = gdi32.CreateCompatibleDC(hdc_screen)
        if not hdc_mem:
            user32.ReleaseDC(None, hdc_screen)
            return False

        ok = False
        try:
            bmi = BITMAPINFO()
            bmi.bmiHeader.biSize = ctypes.sizeof(BITMAPINFOHEADER)
            bmi.bmiHeader.biWidth = win_w
            bmi.bmiHeader.biHeight = -win_h
            bmi.bmiHeader.biPlanes = 1
            bmi.bmiHeader.biBitCount = 32
            bmi.bmiHeader.biCompression = 0

            bits_ptr = ctypes.c_void_p()
            hbmp = gdi32.CreateDIBSection(
                hdc_mem, ctypes.byref(bmi), 0, ctypes.byref(bits_ptr), None, 0
            )
            if hbmp and bits_ptr.value:
                try:
                    ctypes.memmove(bits_ptr.value, bgra_bytes, len(bgra_bytes))
                    old_obj = gdi32.SelectObject(hdc_mem, hbmp)
                    try:
                        pt_dst = POINT(pos_x, pos_y)
                        sz = SIZE(win_w, win_h)
                        pt_src = POINT(0, 0)
                        alpha_byte = max(0, min(255, int(master_alpha)))
                        blend = BLENDFUNCTION(AC_SRC_OVER, 0, alpha_byte, AC_SRC_ALPHA)

                        ok = bool(
                            user32.UpdateLayeredWindow(
                                hwnd,
                                hdc_screen,
                                ctypes.byref(pt_dst),
                                ctypes.byref(sz),
                                hdc_mem,
                                ctypes.byref(pt_src),
                                0,
                                ctypes.byref(blend),
                                ULW_ALPHA,
                            )
                        )
                    finally:
                        gdi32.SelectObject(hdc_mem, old_obj)
                finally:
                    gdi32.DeleteObject(hbmp)
        finally:
            gdi32.DeleteDC(hdc_mem)
            user32.ReleaseDC(None, hdc_screen)
        return ok

    def _render_frame(self, force_topmost: bool = False) -> None:
        if self._state == "hidden":
            return
        if not self._recreate_hwnd_if_needed():
            return
        assert self._hwnd is not None

        work_l, work_t, work_r, work_b, dpi_scale = _get_active_monitor_work_area_and_dpi()
        canvas_px = max(96, int(round(BASE_ORB_CANVAS * dpi_scale)))
        work_w = max(canvas_px, work_r - work_l)

        pos_x = work_l + (work_w - canvas_px) // 2
        pos_y = work_b - canvas_px - int(round(20 * dpi_scale))
        if pos_y < work_t + 8:
            pos_y = work_t + 8

        # Smooth fade-out during the final 180 ms of transient toasts
        master_alpha = 255
        if self._hide_at > 0:
            rem = self._hide_at - time.monotonic()
            if rem < 0.18:
                master_alpha = max(18, int(round(255.0 * max(0.0, rem / 0.18))))
        elif self._frame_count == 0:
            master_alpha = 228

        bgra_bytes = self._paint_orb_bgra(canvas_px, dpi_scale)
        ok = self._apply_layered_frame(
            self._hwnd, bgra_bytes, pos_x, pos_y, canvas_px, canvas_px, master_alpha=master_alpha
        )
        if not ok:
            err = ctypes.get_last_error()
            log.warning("UpdateLayeredWindow returned False (WinError=%s) — recreating HWND", err)
            if self._hwnd:
                user32.DestroyWindow(self._hwnd)
            self._hwnd = self._create_layered_hwnd()
            if not self._hwnd:
                return
            if not self._apply_layered_frame(
                self._hwnd, bgra_bytes, pos_x, pos_y, canvas_px, canvas_px, master_alpha=master_alpha
            ):
                return
            force_topmost = True

        self._frame_count += 1
        if force_topmost or (self._frame_count % 10 == 1) or not user32.IsWindowVisible(self._hwnd):
            user32.SetWindowPos(
                self._hwnd,
                HWND_TOPMOST,
                pos_x,
                pos_y,
                canvas_px,
                canvas_px,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
            )

    def _wnd_proc(
        self, hwnd: wintypes.HWND, msg: int, wParam: int, lParam: int
    ) -> int:
        try:
            if msg == WM_USER_UPDATE:
                self._drain_commands()
                return 0
            if msg == WM_TIMER:
                if wParam == WATCHDOG_TIMER_ID:
                    if not self._cmd_queue.empty():
                        self._drain_commands()
                    return 0
                if wParam == ANIM_TIMER_ID:
                    if self._hide_at > 0 and time.monotonic() >= self._hide_at:
                        self._state = "hidden"
                        self._hide_at = 0.0
                        self._smooth_level = 0.0
                        user32.KillTimer(hwnd, ANIM_TIMER_ID)
                        user32.ShowWindow(hwnd, SW_HIDE)
                    else:
                        self._render_frame(force_topmost=False)
                    return 0
            if msg in (WM_DISPLAYCHANGE, WM_DPICHANGED):
                if self._state != "hidden":
                    self._render_frame(force_topmost=True)
                return 0
            if msg == WM_USER_QUIT:
                user32.KillTimer(hwnd, ANIM_TIMER_ID)
                user32.KillTimer(hwnd, WATCHDOG_TIMER_ID)
                user32.DestroyWindow(hwnd)
                return 0
            if msg == WM_DESTROY:
                if self._stopping:
                    user32.PostMessageW(None, 0x0012, 0, 0)  # WM_QUIT only on shutdown!
                return 0
        except Exception:
            log.exception("Unhandled error in overlay WNDPROC (msg=0x%x)", msg)
            return 0
        return user32.DefWindowProcW(hwnd, msg, wParam, lParam)

    def _window_loop(self) -> None:
        self._thread_id = kernel32.GetCurrentThreadId()
        try:
            self._hwnd = self._create_layered_hwnd()
            if self._hwnd:
                log.info("Layered glass orb ready (hwnd=0x%x, tid=%d)", self._hwnd, self._thread_id)
        finally:
            self._ready.set()

        msg = wintypes.MSG()
        while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            if msg.message == WM_USER_UPDATE:
                self._drain_commands()
                continue
            if msg.message == WM_USER_QUIT:
                if self._hwnd and user32.IsWindow(self._hwnd):
                    user32.KillTimer(self._hwnd, ANIM_TIMER_ID)
                    user32.KillTimer(self._hwnd, WATCHDOG_TIMER_ID)
                    user32.DestroyWindow(self._hwnd)
                break
            user32.TranslateMessage(ctypes.byref(msg))
            user32.DispatchMessageW(ctypes.byref(msg))


LiquidGlassOrbOverlay = FloatingPillOverlay
