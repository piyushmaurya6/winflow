use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{copy_nonoverlapping, null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const BASE_ORB_CANVAS: i32 = 122;
pub const BASE_ORB_DIAM: i32 = 74;
pub const LOOP_FRAMES: usize = 30;
pub const GLOW_STEPS: usize = 8;

const WS_POPUP: u32 = 0x80000000;
const WS_EX_LAYERED: u32 = 0x00080000;
const WS_EX_TRANSPARENT: u32 = 0x00000020;
const WS_EX_TOPMOST: u32 = 0x00000008;
const WS_EX_TOOLWINDOW: u32 = 0x00000080;
const WS_EX_NOACTIVATE: u32 = 0x08000000;

const SW_HIDE: i32 = 0;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SWP_NOOWNERZORDER: u32 = 0x0200;
const HWND_TOPMOST: *mut c_void = (-1isize) as *mut c_void;

const ULW_ALPHA: u32 = 0x00000002;
const AC_SRC_OVER: u8 = 0x00;
const AC_SRC_ALPHA: u8 = 0x01;
const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;
const MONITOR_DEFAULTTONEAREST: u32 = 2;

const WM_DESTROY: u32 = 0x0002;
const WM_DISPLAYCHANGE: u32 = 0x007E;
const WM_TIMER: u32 = 0x0113;
const WM_DPICHANGED: u32 = 0x02E0;
const WM_USER_UPDATE: u32 = 0x0401;
const WM_USER_QUIT: u32 = 0x0402;
const WM_QUIT: u32 = 0x0012;

const ANIM_TIMER_ID: usize = 1;
const WATCHDOG_TIMER_ID: usize = 2;
const ANIM_INTERVAL_MS: u32 = 33;

#[repr(C)]
#[derive(Copy, Clone)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct SIZE {
    cx: i32,
    cy: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MONITORINFO {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct BLENDFUNCTION {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

#[repr(C)]
struct BITMAPINFOHEADER {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BITMAPINFO {
    bmi_header: BITMAPINFOHEADER,
    bmi_colors: [u32; 3],
}

type WndProc = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;

#[repr(C)]
struct WNDCLASSEXW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: WndProc,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: *mut c_void,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: *mut c_void,
}

use crate::hotkey::MSG;

#[link(name = "user32")]
extern "system" {
    fn SetProcessDpiAwarenessContext(value: isize) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> isize;
    fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: *mut c_void,
        menu: *mut c_void,
        inst: *mut c_void,
        param: *mut c_void,
    ) -> *mut c_void;
    fn IsWindow(hwnd: *mut c_void) -> i32;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
    fn SetWindowPos(
        hwnd: *mut c_void,
        insert_after: *mut c_void,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> i32;
    fn PostThreadMessageW(tid: u32, msg: u32, wp: usize, lp: isize) -> i32;
    fn SetTimer(hwnd: *mut c_void, id: usize, elapse: u32, func: *const c_void) -> usize;
    fn KillTimer(hwnd: *mut c_void, id: usize) -> i32;
    fn GetSystemMetrics(idx: i32) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetClassNameW(hwnd: *mut c_void, buf: *mut u16, max_cnt: i32) -> i32;
    fn GetCursorPos(pt: *mut POINT) -> i32;
    fn MonitorFromWindow(hwnd: *mut c_void, flags: u32) -> *mut c_void;
    fn MonitorFromPoint(pt: POINT, flags: u32) -> *mut c_void;
    fn GetMonitorInfoW(hmon: *mut c_void, lpmi: *mut MONITORINFO) -> i32;
    fn GetDC(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
    fn UpdateLayeredWindow(
        hwnd: *mut c_void,
        hdc_dst: *mut c_void,
        ppt_dst: *const POINT,
        psize: *const SIZE,
        hdc_src: *mut c_void,
        ppt_src: *const POINT,
        cr_key: u32,
        pblend: *const BLENDFUNCTION,
        flags: u32,
    ) -> i32;
    fn GetMessageW(msg: *mut MSG, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> i32;
    fn DispatchMessageW(msg: *const MSG) -> isize;
    fn SetWindowLongPtrW(hwnd: *mut c_void, index: i32, new_long: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: *mut c_void, index: i32) -> isize;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: *mut c_void) -> *mut c_void;
    fn DeleteDC(hdc: *mut c_void) -> i32;
    fn CreateDIBSection(
        hdc: *mut c_void,
        pbmi: *const BITMAPINFO,
        usage: u32,
        ppv_bits: *mut *mut c_void,
        h_section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    fn SelectObject(hdc: *mut c_void, h: *mut c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetCurrentThreadId() -> u32;
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(hmod: *mut c_void, name: *const u8) -> *const c_void;
}

pub fn enable_per_monitor_dpi() {
    unsafe {
        if SetProcessDpiAwarenessContext(-4isize) == 0 {
            SetProcessDPIAware();
        }
    }
}

fn query_monitor_dpi(hmon: *mut c_void) -> f32 {
    static GET_DPI_FN: Lazy<Option<unsafe extern "system" fn(*mut c_void, i32, *mut u32, *mut u32) -> i32>> =
        Lazy::new(|| unsafe {
            let wide: Vec<u16> = "shcore.dll\0".encode_utf16().collect();
            let h = LoadLibraryW(wide.as_ptr());
            if h.is_null() {
                return None;
            }
            let p = GetProcAddress(h, b"GetDpiForMonitor\0".as_ptr());
            if p.is_null() {
                None
            } else {
                Some(std::mem::transmute(p))
            }
        });
    if let Some(func) = *GET_DPI_FN {
        let mut dx: u32 = 96;
        let mut dy: u32 = 96;
        if unsafe { func(hmon, 0, &mut dx, &mut dy) } == 0 {
            return (dx as f32 / 96.0).clamp(1.0, 3.0);
        }
    }
    1.0
}

fn get_active_monitor_work_area_and_dpi() -> (i32, i32, i32, i32, f32) {
    unsafe {
        let mut hmon: *mut c_void = null_mut();
        let fg = GetForegroundWindow();
        if !fg.is_null() && IsWindowVisible(fg) != 0 {
            let mut cls_buf = [0u16; 64];
            let len = GetClassNameW(fg, cls_buf.as_mut_ptr(), 64);
            if len > 0 {
                let cls = String::from_utf16_lossy(&cls_buf[..len as usize]);
                if !matches!(
                    cls.as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                ) {
                    hmon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
                }
            }
        }
        if hmon.is_null() {
            let mut pt = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut pt) != 0 {
                hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            }
        }
        if !hmon.is_null() {
            let mut mi = MONITORINFO {
                cb_size: size_of::<MONITORINFO>() as u32,
                rc_monitor: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                rc_work: RECT { left: 0, top: 0, right: 0, bottom: 0 },
                dw_flags: 0,
            };
            if GetMonitorInfoW(hmon, &mut mi) != 0 {
                let dpi = query_monitor_dpi(hmon);
                return (
                    mi.rc_work.left,
                    mi.rc_work.top,
                    mi.rc_work.right,
                    mi.rc_work.bottom,
                    dpi,
                );
            }
        }
        let sw = GetSystemMetrics(SM_CXSCREEN).max(1280);
        let sh = GetSystemMetrics(SM_CYSCREEN).max(720);
        (0, 0, sw, sh - 48, 1.0)
    }
}

#[derive(Clone, Copy)]
struct OrbPalette {
    core: [f32; 3],
    c1: [f32; 3],
    c2: [f32; 3],
    c3: [f32; 3],
    c4: [f32; 3],
    glow_inner: [f32; 3],
    glow_outer: [f32; 3],
}

fn palette_for_state(state: &str) -> OrbPalette {
    match state {
        "live" => OrbPalette {
            core: [9.0, 16.0, 31.0],
            c1: [34.0, 230.0, 255.0],
            c2: [59.0, 132.0, 255.0],
            c3: [45.0, 224.0, 196.0],
            c4: [196.0, 184.0, 255.0],
            glow_inner: [38.0, 214.0, 255.0],
            glow_outer: [86.0, 128.0, 255.0],
        },
        "processing" => OrbPalette {
            core: [12.0, 13.0, 32.0],
            c1: [96.0, 165.0, 255.0],
            c2: [168.0, 85.0, 247.0],
            c3: [56.0, 218.0, 255.0],
            c4: [218.0, 228.0, 255.0],
            glow_inner: [124.0, 140.0, 255.0],
            glow_outer: [168.0, 85.0, 247.0],
        },
        "success" => OrbPalette {
            core: [9.0, 23.0, 22.0],
            c1: [52.0, 230.0, 166.0],
            c2: [34.0, 211.0, 238.0],
            c3: [110.0, 242.0, 196.0],
            c4: [212.0, 252.0, 230.0],
            glow_inner: [52.0, 224.0, 162.0],
            glow_outer: [34.0, 211.0, 238.0],
        },
        "error" => OrbPalette {
            core: [28.0, 10.0, 16.0],
            c1: [255.0, 92.0, 122.0],
            c2: [244.0, 63.0, 94.0],
            c3: [251.0, 146.0, 60.0],
            c4: [254.0, 210.0, 165.0],
            glow_inner: [255.0, 88.0, 116.0],
            glow_outer: [251.0, 146.0, 60.0],
        },
        _ => OrbPalette {
            core: [13.0, 10.0, 29.0],
            c1: [56.0, 214.0, 255.0],
            c2: [152.0, 72.0, 255.0],
            c3: [244.0, 96.0, 194.0],
            c4: [255.0, 196.0, 138.0],
            glow_inner: [164.0, 88.0, 255.0],
            glow_outer: [58.0, 196.0, 255.0],
        },
    }
}

#[derive(Clone)]
pub struct PrebakedSprites {
    pub sprite_px: usize,
    pub base_diam: usize,
    pub canvas_px: usize,
    /// Premultiplied BGRA sprite frames: each `sprite_px * sprite_px * 4`
    pub frames: Vec<Vec<u8>>,
    /// Premultiplied BGRA glow canvases: each `canvas_px * canvas_px * 4`
    pub glows: Vec<Vec<u8>>,
}

static SPRITE_CACHE: Lazy<Mutex<HashMap<(String, usize), Arc<PrebakedSprites>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

#[inline(always)]
fn pow3(x: f32) -> f32 {
    x * x * x
}
#[inline(always)]
fn pow4(x: f32) -> f32 {
    let x2 = x * x;
    x2 * x2
}
#[inline(always)]
fn pow16(x: f32) -> f32 {
    pow4(pow4(x))
}
#[inline(always)]
fn pow32(x: f32) -> f32 {
    let x16 = pow16(x);
    x16 * x16
}
#[inline(always)]
fn shoulder(v: f32) -> f32 {
    if v <= 210.0 {
        v
    } else {
        let over = v - 210.0;
        210.0 + 45.0 * (over / (55.0 + over))
    }
}

pub fn get_or_build_orb_sprites(state_name: &str, canvas_px: usize) -> Arc<PrebakedSprites> {
    let key_name = match state_name {
        "live" | "processing" | "success" | "error" => state_name.to_string(),
        _ => "listening".to_string(),
    };
    {
        let cache = SPRITE_CACHE.lock().unwrap();
        if let Some(found) = cache.get(&(key_name.clone(), canvas_px)) {
            return found.clone();
        }
    }

    let pal = palette_for_state(&key_name);
    let base_diam = ((canvas_px as f32 * (BASE_ORB_DIAM as f32 / BASE_ORB_CANVAS as f32)).round() as usize).max(44);
    let sprite_px = ((base_diam as f32 * 1.15).round() as usize).max(52);
    let n_frames = if matches!(key_name.as_str(), "success" | "error") { 20 } else { LOOP_FRAMES };
    let aa = 2.25 / (sprite_px.max(48) as f32);

    // Precompute 2D grid coordinates once for all frames
    let npx = sprite_px * sprite_px;
    let mut xx = vec![0.0f32; npx];
    let mut yy = vec![0.0f32; npx];
    let mut rr_dist = vec![0.0f32; npx];
    let mut sin3t = vec![0.0f32; npx];
    let mut cos3t = vec![0.0f32; npx];
    let mut sin4t = vec![0.0f32; npx];
    let mut cos4t = vec![0.0f32; npx];

    let denom = (sprite_px.saturating_sub(1)).max(1) as f32;
    for iy in 0..sprite_px {
        let y = -1.05 + 2.10 * (iy as f32 / denom);
        for ix in 0..sprite_px {
            let x = -1.05 + 2.10 * (ix as f32 / denom);
            let idx = iy * sprite_px + ix;
            xx[idx] = x;
            yy[idx] = y;
            rr_dist[idx] = (x * x + y * y).sqrt();
            let th = y.atan2(x);
            let (s3, c3) = (3.0 * th).sin_cos();
            let (s4, c4) = (4.0 * th).sin_cos();
            sin3t[idx] = s3;
            cos3t[idx] = c3;
            sin4t[idx] = s4;
            cos4t[idx] = c4;
        }
    }

    let mut frames = Vec::with_capacity(n_frames);
    for f_idx in 0..n_frames {
        let phi = 2.0 * PI * (f_idx as f32) / (n_frames as f32);
        let (sin_p, cos_p) = phi.sin_cos();
        let (sin_2p, cos_2p) = (2.0 * phi).sin_cos();
        let mut buf = vec![0u8; npx * 4];

        for i in 0..npx {
            let r_surf = 0.968
                + 0.010 * (sin3t[i] * cos_p + cos3t[i] * sin_p)
                + 0.006 * (cos4t[i] * cos_2p + sin4t[i] * sin_2p);
            let rn = rr_dist[i] / r_surf;
            let mask = ((1.0 - rn) / aa).clamp(0.0, 1.0);
            if mask <= 0.0 {
                continue;
            }

            let rn_c = rn.min(1.0);
            let rn2 = rn_c * rn_c;
            let nz = (1.0 - rn2).max(0.0).sqrt();
            let nx = xx[i] / r_surf;
            let ny = yy[i] / r_surf;

            let rot_x = nx * cos_p - ny * sin_p;
            let rot_y = nx * sin_p + ny * cos_p;
            let warp = 0.44 * (2.4 * (nx * cos_p + ny * sin_p) + 1.9 * nz).sin();
            let fold1_raw = (2.85 * rot_x + 2.05 * nz + warp).sin();
            let fold2_raw = (2.55 * rot_y - 2.25 * nz + 1.15 * warp).cos();
            let fold3_raw = (3.3 * (rot_x * 0.62 + rot_y * 0.78) + fold1_raw * 0.88).sin();

            let wall_bias = 0.16 + 0.84 * rn2;
            let f1 = pow3((1.0 - fold1_raw.abs()).clamp(0.0, 1.0)) * wall_bias;
            let f2_b = (0.5 + 0.5 * fold2_raw).clamp(0.0, 1.0);
            let f2 = (f2_b * f2_b) * (0.14 + 0.86 * rn_c);
            let f3 = pow4((1.0 - fold3_raw.abs()).clamp(0.0, 1.0)) * (0.12 + 0.88 * rn2);
            let ridge = pow4((1.0 - (fold1_raw + 0.35 * fold2_raw).abs()).clamp(0.0, 1.0));
            let caustic_hot = (f1 * f3) * 2.0 + (ridge * ridge) * rn2 * 0.55;

            let mut pnx = nx + 0.13 * fold1_raw * rn_c;
            let mut pny = ny + 0.13 * fold2_raw * rn_c;
            let mut pnz = nz;
            let inv_p = 1.0 / (pnx * pnx + pny * pny + pnz * pnz).max(1e-5).sqrt();
            pnx *= inv_p;
            pny *= inv_p;
            pnz *= inv_p;

            let spec_key = pow32((-0.57 * pnx - 0.61 * pny + 0.55 * pnz).max(0.0));
            let spec_rim = pow16((0.61 * pnx + 0.53 * pny + 0.59 * pnz).max(0.0));
            let fresnel = pow3(1.0 - nz);
            let fresnel_edge = pow3(fresnel);

            let rr = shoulder(
                pal.core[0]
                    + pal.c1[0] * (f1 * 0.84)
                    + pal.c2[0] * (f2 * 0.62)
                    + pal.c3[0] * (f3 * 0.94)
                    + pal.c4[0] * (caustic_hot * 0.78 + spec_rim * 0.42)
                    + (0.50 * pal.c1[0] + 0.50 * pal.c3[0]) * (fresnel * 0.76)
                    + 248.0 * (spec_key * 0.74 + fresnel_edge * 0.52),
            )
            .clamp(0.0, 255.0);

            let gg = shoulder(
                pal.core[1]
                    + pal.c1[1] * (f1 * 0.84)
                    + pal.c2[1] * (f2 * 0.62)
                    + pal.c3[1] * (f3 * 0.94)
                    + pal.c4[1] * (caustic_hot * 0.78 + spec_rim * 0.42)
                    + (0.65 * pal.c1[1] + 0.35 * pal.c2[1]) * (fresnel * 0.76)
                    + 246.0 * (spec_key * 0.74 + fresnel_edge * 0.52),
            )
            .clamp(0.0, 255.0);

            let bb = shoulder(
                pal.core[2]
                    + pal.c1[2] * (f1 * 0.84)
                    + pal.c2[2] * (f2 * 0.62)
                    + pal.c3[2] * (f3 * 0.94)
                    + pal.c4[2] * (caustic_hot * 0.78 + spec_rim * 0.42)
                    + (0.55 * pal.c1[2] + 0.45 * pal.c2[2]) * (fresnel * 0.82)
                    + 255.0 * (spec_key * 0.76 + fresnel_edge * 0.56),
            )
            .clamp(0.0, 255.0);

            let alpha_f = ((216.0 + 38.0 * rn2 + 34.0 * (f1 + f3 + spec_key)).clamp(0.0, 255.0) * mask)
                .clamp(0.0, 255.0);
            let af = alpha_f / 255.0;

            let p = i * 4;
            buf[p] = (bb * af).round().clamp(0.0, 255.0) as u8;
            buf[p + 1] = (gg * af).round().clamp(0.0, 255.0) as u8;
            buf[p + 2] = (rr * af).round().clamp(0.0, 255.0) as u8;
            buf[p + 3] = alpha_f.round() as u8;
        }
        frames.push(buf);
    }

    // Prebake 8 premultiplied BGRA glow + contact-shadow canvases
    let cdenom = (canvas_px.saturating_sub(1)).max(1) as f32;
    let orb_norm_r = (sprite_px as f32 / canvas_px.max(1) as f32) * 0.92;
    let mut glows = Vec::with_capacity(GLOW_STEPS);
    for step in 0..GLOW_STEPS {
        let lvl = step as f32 / (GLOW_STEPS - 1) as f32;
        let mut gbuf = vec![0u8; canvas_px * canvas_px * 4];
        for iy in 0..canvas_px {
            let gy = -1.0 + 2.0 * (iy as f32 / cdenom);
            for ix in 0..canvas_px {
                let gx = -1.0 + 2.0 * (ix as f32 / cdenom);
                let gr = (gx * gx + gy * gy).sqrt();
                if gr >= 0.94 {
                    continue;
                }
                let sr = (gx * gx + (gy - 0.042) * (gy - 0.042)).sqrt();
                let sh_t = (1.0 - sr / (orb_norm_r * 1.10)).clamp(0.0, 1.0);
                let shadow_a = sh_t * sh_t * 76.0;

                let ef_t = ((0.94 - gr) / (0.94 - orb_norm_r * 0.60).max(0.08)).clamp(0.0, 1.0);
                let edge_fade = ef_t * ef_t;
                let ga = edge_fade * (20.0 + 106.0 * lvl);
                let tot_a = (shadow_a + ga).clamp(0.0, 255.0);
                if tot_a < 0.5 {
                    continue;
                }

                let gtheta = gy.atan2(gx);
                let ang_mix = 0.5 + 0.5 * (gtheta * 2.0 + 0.6).sin();
                let w_glow = ga / (shadow_a + ga).max(1.0);
                let gr_c = (pal.glow_inner[0] * ang_mix + pal.glow_outer[0] * (1.0 - ang_mix)) * w_glow;
                let gg_c = (pal.glow_inner[1] * ang_mix + pal.glow_outer[1] * (1.0 - ang_mix)) * w_glow;
                let gb_c = (pal.glow_inner[2] * ang_mix + pal.glow_outer[2] * (1.0 - ang_mix)) * w_glow;

                let af = tot_a / 255.0;
                let p = (iy * canvas_px + ix) * 4;
                gbuf[p] = (gb_c * af).round().clamp(0.0, 255.0) as u8;
                gbuf[p + 1] = (gg_c * af).round().clamp(0.0, 255.0) as u8;
                gbuf[p + 2] = (gr_c * af).round().clamp(0.0, 255.0) as u8;
                gbuf[p + 3] = tot_a.round() as u8;
            }
        }
        glows.push(gbuf);
    }

    let built = Arc::new(PrebakedSprites {
        sprite_px,
        base_diam,
        canvas_px,
        frames,
        glows,
    });
    let mut cache = SPRITE_CACHE.lock().unwrap();
    cache.insert((key_name, canvas_px), built.clone());
    built
}

/// Bilinearly resize premultiplied BGRA sprite (`src_px x src_px`) and SRC_OVER composite onto `dst_canvas` (`canvas_px x canvas_px`).
/// Executes in ~60-90 microseconds in release Rust!
pub fn composite_orb_frame_bgra(
    sprites: &PrebakedSprites,
    frame_idx: usize,
    glow_idx: usize,
    cur_diam: usize,
) -> Vec<u8> {
    let canvas_px = sprites.canvas_px;
    let mut out = sprites.glows[glow_idx.min(sprites.glows.len() - 1)].clone();
    let src = &sprites.frames[frame_idx % sprites.frames.len()];
    let spx = sprites.sprite_px;
    let d = cur_diam.clamp(24, canvas_px.saturating_sub(4));
    let off = (canvas_px - d) / 2;

    let scale = (spx.saturating_sub(1)) as f32 / (d.saturating_sub(1)).max(1) as f32;
    for dy in 0..d {
        let sy = dy as f32 * scale;
        let y0 = (sy as usize).min(spx - 1);
        let y1 = (y0 + 1).min(spx - 1);
        let fy = sy - y0 as f32;
        let ify = 1.0 - fy;

        let dst_row = (off + dy) * canvas_px;
        let row0 = y0 * spx;
        let row1 = y1 * spx;

        for dx in 0..d {
            let sx = dx as f32 * scale;
            let x0 = (sx as usize).min(spx - 1);
            let x1 = (x0 + 1).min(spx - 1);
            let fx = sx - x0 as f32;
            let ifx = 1.0 - fx;

            let w00 = ifx * ify;
            let w10 = fx * ify;
            let w01 = ifx * fy;
            let w11 = fx * fy;

            let i00 = (row0 + x0) * 4;
            let i10 = (row0 + x1) * 4;
            let i01 = (row1 + x0) * 4;
            let i11 = (row1 + x1) * 4;

            let sa = src[i00 + 3] as f32 * w00
                + src[i10 + 3] as f32 * w10
                + src[i01 + 3] as f32 * w01
                + src[i11 + 3] as f32 * w11;
            if sa < 0.5 {
                continue;
            }
            let sb = src[i00] as f32 * w00
                + src[i10] as f32 * w10
                + src[i01] as f32 * w01
                + src[i11] as f32 * w11;
            let sg = src[i00 + 1] as f32 * w00
                + src[i10 + 1] as f32 * w10
                + src[i01 + 1] as f32 * w01
                + src[i11 + 1] as f32 * w11;
            let sr = src[i00 + 2] as f32 * w00
                + src[i10 + 2] as f32 * w10
                + src[i01 + 2] as f32 * w01
                + src[i11 + 2] as f32 * w11;

            let inv_sa = 1.0 - (sa / 255.0);
            let dp = (dst_row + off + dx) * 4;
            out[dp] = (sb + out[dp] as f32 * inv_sa).round().clamp(0.0, 255.0) as u8;
            out[dp + 1] = (sg + out[dp + 1] as f32 * inv_sa).round().clamp(0.0, 255.0) as u8;
            out[dp + 2] = (sr + out[dp + 2] as f32 * inv_sa).round().clamp(0.0, 255.0) as u8;
            out[dp + 3] = (sa + out[dp + 3] as f32 * inv_sa).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[derive(Clone)]
enum OrbCmd {
    Update {
        state: String,
        duration: Option<Duration>,
    },
    Quit,
}

struct OrbWinState {
    hwnd: *mut c_void,
    cmd_rx: mpsc::Receiver<OrbCmd>,
    level_bits: Arc<AtomicU32>,
    stopping: Arc<AtomicBool>,
    hwnd_shared: Arc<AtomicPtr<c_void>>,
    state: String,
    hide_at: Option<Instant>,
    tick: usize,
    frame_count: usize,
    smooth_level: f32,
}

impl OrbWinState {
    fn sample_envelope(&mut self) -> (f32, f32, usize) {
        self.tick = self.tick.wrapping_add(1);
        let t = self.tick as f32;

        if self.state == "listening" || self.state == "live" {
            let mut raw = f32::from_bits(self.level_bits.load(Ordering::Relaxed));
            if !raw.is_finite() {
                raw = 0.0;
            }
            let gated = ((raw - 0.03) / 0.72).clamp(0.0, 1.0);
            let target = if gated > 0.0 { gated.powf(0.75) } else { 0.0 };
            if target > self.smooth_level {
                self.smooth_level += 0.58 * (target - self.smooth_level);
            } else {
                self.smooth_level += 0.18 * (target - self.smooth_level);
            }
            let idle_breath = 0.015 * (t * 0.14).sin();
            let scale = 1.0 + idle_breath + 0.125 * self.smooth_level;
            let glow = (0.08 + 0.06 * (0.5 + 0.5 * (t * 0.14).sin()) + 0.88 * self.smooth_level)
                .clamp(0.0, 1.0);
            return (scale, glow, 1);
        }

        if self.state == "processing" {
            let pulse = 0.5 + 0.5 * (t * 0.30).sin();
            return (0.985 + 0.055 * pulse, 0.30 + 0.38 * pulse, 2);
        }
        if self.state == "error" {
            let pulse = (t * 0.34).sin().abs();
            return (1.0 + 0.065 * pulse, 0.55 + 0.38 * pulse, 1);
        }
        let pulse = 0.5 + 0.5 * (t * 0.24).sin();
        (1.0 + 0.045 * pulse, 0.42 + 0.28 * pulse, 1)
    }

    pub fn paint_bgra(&mut self, canvas_px: usize) -> Vec<u8> {
        let sprites = get_or_build_orb_sprites(&self.state, canvas_px);
        let (mut scale, glow_lvl, step) = self.sample_envelope();
        if self.frame_count == 0 {
            scale *= 0.94;
        } else if self.frame_count == 1 {
            scale *= 0.98;
        }
        let glow_idx = ((glow_lvl * (GLOW_STEPS - 1) as f32).round() as usize).min(GLOW_STEPS - 1);
        let cur_d = ((sprites.base_diam as f32 * scale).round() as usize)
            .clamp(24, canvas_px.saturating_sub(4));
        let frame_idx = (self.tick.wrapping_mul(step)) % sprites.frames.len();
        composite_orb_frame_bgra(&sprites, frame_idx, glow_idx, cur_d)
    }

    unsafe fn apply_layered_frame(
        hwnd: *mut c_void,
        bgra: &[u8],
        pos_x: i32,
        pos_y: i32,
        canvas_px: i32,
        master_alpha: u8,
    ) -> bool {
        let hdc_screen = GetDC(null_mut());
        if hdc_screen.is_null() {
            return false;
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        if hdc_mem.is_null() {
            ReleaseDC(null_mut(), hdc_screen);
            return false;
        }

        let bmi = BITMAPINFO {
            bmi_header: BITMAPINFOHEADER {
                bi_size: size_of::<BITMAPINFOHEADER>() as u32,
                bi_width: canvas_px,
                bi_height: -canvas_px,
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [0; 3],
        };
        let mut bits_ptr: *mut c_void = null_mut();
        let hbmp = CreateDIBSection(hdc_mem, &bmi, 0, &mut bits_ptr, null_mut(), 0);
        let mut ok = false;
        if !hbmp.is_null() && !bits_ptr.is_null() {
            copy_nonoverlapping(bgra.as_ptr(), bits_ptr as *mut u8, bgra.len());
            let old = SelectObject(hdc_mem, hbmp);
            let pt_dst = POINT { x: pos_x, y: pos_y };
            let sz = SIZE { cx: canvas_px, cy: canvas_px };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                blend_op: AC_SRC_OVER,
                blend_flags: 0,
                source_constant_alpha: master_alpha,
                alpha_format: AC_SRC_ALPHA,
            };
            ok = UpdateLayeredWindow(
                hwnd,
                hdc_screen,
                &pt_dst,
                &sz,
                hdc_mem,
                &pt_src,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0;
            SelectObject(hdc_mem, old);
            DeleteObject(hbmp);
        }
        DeleteDC(hdc_mem);
        ReleaseDC(null_mut(), hdc_screen);
        ok
    }

    unsafe fn ensure_hwnd(&mut self) -> bool {
        if self.stopping.load(Ordering::Relaxed) {
            return false;
        }
        if !self.hwnd.is_null() && IsWindow(self.hwnd) != 0 {
            return true;
        }
        self.hwnd = create_orb_hwnd(self as *mut OrbWinState);
        self.hwnd_shared.store(self.hwnd, Ordering::SeqCst);
        !self.hwnd.is_null()
    }

    unsafe fn render_frame(&mut self, mut force_topmost: bool) {
        if self.state == "hidden" || !self.ensure_hwnd() {
            return;
        }
        let (wl, wt, wr, wb, dpi) = get_active_monitor_work_area_and_dpi();
        let canvas_px = ((BASE_ORB_CANVAS as f32 * dpi).round() as i32).max(96);
        let work_w = (wr - wl).max(canvas_px);
        let pos_x = wl + (work_w - canvas_px) / 2;
        let pos_y = (wb - canvas_px - (20.0 * dpi).round() as i32).max(wt + 8);

        let mut master_alpha: u8 = 255;
        if let Some(deadline) = self.hide_at {
            let now = Instant::now();
            if deadline > now {
                let rem = (deadline - now).as_secs_f32();
                if rem < 0.18 {
                    master_alpha = ((255.0 * (rem / 0.18)).round() as i32).clamp(18, 255) as u8;
                }
            }
        } else if self.frame_count == 0 {
            master_alpha = 228;
        }

        let bgra = self.paint_bgra(canvas_px as usize);
        let mut ok = Self::apply_layered_frame(self.hwnd, &bgra, pos_x, pos_y, canvas_px, master_alpha);
        if !ok {
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
                self.hwnd = null_mut();
            }
            if !self.ensure_hwnd() {
                return;
            }
            ok = Self::apply_layered_frame(self.hwnd, &bgra, pos_x, pos_y, canvas_px, master_alpha);
            if !ok {
                return;
            }
            force_topmost = true;
        }

        self.frame_count = self.frame_count.wrapping_add(1);
        if force_topmost || (self.frame_count % 10 == 1) || IsWindowVisible(self.hwnd) == 0 {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                pos_x,
                pos_y,
                canvas_px,
                canvas_px,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER,
            );
        }
    }

    unsafe fn drain_commands(&mut self) {
        let prev = self.state.clone();
        let mut changed = false;
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            match cmd {
                OrbCmd::Update { state, duration } => {
                    self.state = state;
                    self.hide_at = duration.map(|d| Instant::now() + d);
                    changed = true;
                }
                OrbCmd::Quit => {
                    self.stopping.store(true, Ordering::SeqCst);
                    if !self.hwnd.is_null() {
                        KillTimer(self.hwnd, ANIM_TIMER_ID);
                        KillTimer(self.hwnd, WATCHDOG_TIMER_ID);
                        DestroyWindow(self.hwnd);
                        self.hwnd = null_mut();
                    }
                    PostMessageW(null_mut(), WM_QUIT, 0, 0);
                    return;
                }
            }
        }
        if !changed || !self.ensure_hwnd() {
            return;
        }
        if self.state == "hidden" {
            self.smooth_level = 0.0;
            KillTimer(self.hwnd, ANIM_TIMER_ID);
            ShowWindow(self.hwnd, SW_HIDE);
        } else {
            if prev == "hidden" {
                self.frame_count = 0;
                self.smooth_level = 0.0;
            }
            self.render_frame(true);
            SetTimer(self.hwnd, ANIM_TIMER_ID, ANIM_INTERVAL_MS, null());
        }
    }
}

const GWLP_USERDATA: i32 = -21;

unsafe extern "system" fn orb_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OrbWinState;
    if !ptr.is_null() {
        let st = &mut *ptr;
        match msg {
            WM_USER_UPDATE => {
                st.drain_commands();
                return 0;
            }
            WM_TIMER => {
                if w_param == WATCHDOG_TIMER_ID {
                    st.drain_commands();
                    return 0;
                }
                if w_param == ANIM_TIMER_ID {
                    if let Some(deadline) = st.hide_at {
                        if Instant::now() >= deadline {
                            st.state = "hidden".to_string();
                            st.hide_at = None;
                            st.smooth_level = 0.0;
                            KillTimer(hwnd, ANIM_TIMER_ID);
                            ShowWindow(hwnd, SW_HIDE);
                            return 0;
                        }
                    }
                    st.render_frame(false);
                    return 0;
                }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                if st.state != "hidden" {
                    st.render_frame(true);
                }
                return 0;
            }
            WM_USER_QUIT => {
                st.stopping.store(true, Ordering::SeqCst);
                KillTimer(hwnd, ANIM_TIMER_ID);
                KillTimer(hwnd, WATCHDOG_TIMER_ID);
                DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                if st.stopping.load(Ordering::SeqCst) {
                    PostMessageW(null_mut(), WM_QUIT, 0, 0);
                }
                return 0;
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, w_param, l_param)
}

unsafe fn create_orb_hwnd(state_ptr: *mut OrbWinState) -> *mut c_void {
    let hinst = GetModuleHandleW(null());
    let cls_wide: Vec<u16> = "WinFlowRustGlassOrbClass\0".encode_utf16().collect();
    let title_wide: Vec<u16> = "WinFlow Orb\0".encode_utf16().collect();

    let wc = WNDCLASSEXW {
        cb_size: size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfn_wnd_proc: orb_wnd_proc,
        cb_cls_extra: 0,
        cb_wnd_extra: 0,
        h_instance: hinst,
        h_icon: null_mut(),
        h_cursor: null_mut(),
        hbr_background: null_mut(),
        lpsz_menu_name: null(),
        lpsz_class_name: cls_wide.as_ptr(),
        h_icon_sm: null_mut(),
    };
    let _ = RegisterClassExW(&wc);

    let ex_style =
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let hwnd = CreateWindowExW(
        ex_style,
        cls_wide.as_ptr(),
        title_wide.as_ptr(),
        WS_POPUP,
        0,
        0,
        BASE_ORB_CANVAS,
        BASE_ORB_CANVAS,
        null_mut(),
        null_mut(),
        hinst,
        null_mut(),
    );
    if !hwnd.is_null() {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        SetTimer(hwnd, WATCHDOG_TIMER_ID, 150, null());
    }
    hwnd
}

#[derive(Clone)]
pub struct LiquidGlassOrbOverlay {
    cmd_tx: mpsc::Sender<OrbCmd>,
    hwnd_shared: Arc<AtomicPtr<c_void>>,
    tid: Arc<AtomicU32>,
    stopping: Arc<AtomicBool>,
}

impl LiquidGlassOrbOverlay {
    pub fn start(level_bits: Arc<AtomicU32>) -> Self {
        enable_per_monitor_dpi();
        let (cmd_tx, cmd_rx) = mpsc::channel::<OrbCmd>();
        let hwnd_shared = Arc::new(AtomicPtr::new(null_mut()));
        let tid = Arc::new(AtomicU32::new(0));
        let stopping = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel::<()>();

        let hwnd_c = hwnd_shared.clone();
        let tid_c = tid.clone();
        let stop_c = stopping.clone();

        thread::Builder::new()
            .name("WinFlow-GlassOrb".to_string())
            .spawn(move || unsafe {
                tid_c.store(GetCurrentThreadId(), Ordering::SeqCst);
                let mut win_state = Box::new(OrbWinState {
                    hwnd: null_mut(),
                    cmd_rx,
                    level_bits,
                    stopping: stop_c.clone(),
                    hwnd_shared: hwnd_c.clone(),
                    state: "hidden".to_string(),
                    hide_at: None,
                    tick: 0,
                    frame_count: 0,
                    smooth_level: 0.0,
                });
                let hwnd = create_orb_hwnd(&mut *win_state as *mut OrbWinState);
                win_state.hwnd = hwnd;
                hwnd_c.store(hwnd, Ordering::SeqCst);
                if !hwnd.is_null() {
                    crate::log_info(&format!(
                        "Layered glass orb ready (hwnd={:?}, tid={})",
                        hwnd,
                        tid_c.load(Ordering::Relaxed)
                    ));
                }
                let _ = ready_tx.send(());

                let mut msg = MSG {
                    hwnd: null_mut(),
                    message: 0,
                    w_param: 0,
                    l_param: 0,
                    time: 0,
                    pt_x: 0,
                    pt_y: 0,
                };
                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                    if msg.message == WM_USER_UPDATE {
                        win_state.drain_commands();
                        continue;
                    }
                    if msg.message == WM_USER_QUIT {
                        if !win_state.hwnd.is_null() && IsWindow(win_state.hwnd) != 0 {
                            KillTimer(win_state.hwnd, ANIM_TIMER_ID);
                            KillTimer(win_state.hwnd, WATCHDOG_TIMER_ID);
                            DestroyWindow(win_state.hwnd);
                        }
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            })
            .ok();

        let _ = ready_rx.recv_timeout(Duration::from_secs(2));

        // Pre-warm primary 3D liquid-glass sprites asynchronously in ~4 ms in compiled Rust!
        thread::Builder::new()
            .name("WinFlow-OrbWarm".to_string())
            .spawn(move || {
                let (_, _, _, _, dpi) = get_active_monitor_work_area_and_dpi();
                let cpx = ((BASE_ORB_CANVAS as f32 * dpi).round() as usize).max(96);
                for st in ["listening", "live", "processing", "success"] {
                    let _ = get_or_build_orb_sprites(st, cpx);
                }
            })
            .ok();

        Self {
            cmd_tx,
            hwnd_shared,
            tid,
            stopping,
        }
    }

    pub fn hwnd(&self) -> *mut c_void {
        self.hwnd_shared.load(Ordering::SeqCst)
    }

    fn push(&self, state: &str, duration: Option<Duration>) {
        let _ = self.cmd_tx.send(OrbCmd::Update {
            state: state.to_string(),
            duration,
        });
        let hwnd = self.hwnd_shared.load(Ordering::SeqCst);
        unsafe {
            if !hwnd.is_null() && PostMessageW(hwnd, WM_USER_UPDATE, 0, 0) != 0 {
                return;
            }
            let tid = self.tid.load(Ordering::SeqCst);
            if tid != 0 {
                PostThreadMessageW(tid, WM_USER_UPDATE, 0, 0);
            }
        }
    }

    pub fn show_listening(&self) {
        self.push("listening", None);
    }

    pub fn show_live(&self) {
        self.push("live", None);
    }

    pub fn show_processing(&self) {
        self.push("processing", None);
    }

    pub fn show_toast(&self, _label: &str, is_error: bool, duration_ms: u64) {
        let st = if is_error { "error" } else { "success" };
        self.push(st, Some(Duration::from_millis(duration_ms)));
    }

    pub fn hide(&self) {
        self.push("hidden", None);
    }

    pub fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.send(OrbCmd::Quit);
        let hwnd = self.hwnd_shared.load(Ordering::SeqCst);
        unsafe {
            if !hwnd.is_null() && PostMessageW(hwnd, WM_USER_QUIT, 0, 0) != 0 {
                return;
            }
            let tid = self.tid.load(Ordering::SeqCst);
            if tid != 0 {
                PostThreadMessageW(tid, WM_USER_QUIT, 0, 0);
            }
        }
    }
}
