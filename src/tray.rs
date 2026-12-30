use crate::config::{is_startup_enabled, provider_spec, ConfigManager, SUPPORTED_PROVIDERS};
use crate::updater::UpdateManager;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{copy_nonoverlapping, null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Arc;

const WM_DESTROY: u32 = 0x0002;
const WM_COMMAND: u32 = 0x0111;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_CONTEXTMENU: u32 = 0x007B;
pub const WM_TRAY_ICON: u32 = 0x0450;
pub const WM_TRAY_REFRESH: u32 = 0x0451;
pub const WM_TRAY_QUIT: u32 = 0x0452;

const NIM_ADD: u32 = 0x00000000;
const NIM_MODIFY: u32 = 0x00000001;
const NIM_DELETE: u32 = 0x00000002;
const NIF_MESSAGE: u32 = 0x00000001;
const NIF_ICON: u32 = 0x00000002;
const NIF_TIP: u32 = 0x00000004;

const MF_STRING: u32 = 0x00000000;
const MF_CHECKED: u32 = 0x00000008;
const MF_POPUP: u32 = 0x00000010;
const MF_SEPARATOR: u32 = 0x00000800;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_BOTTOMALIGN: u32 = 0x0020;
const TPM_RETURNCMD: u32 = 0x0100;

const GWLP_USERDATA: i32 = -21;

pub const ID_OPEN_WINFLOW: usize = 1001;
pub const ID_INSTALL_UPDATE: usize = 1002;
pub const ID_PAUSE: usize = 1003;
pub const ID_MODE_LIVE: usize = 1010;
pub const ID_MODE_CLOUD: usize = 1011;
pub const ID_MODE_LOCAL: usize = 1012;
pub const ID_PROV_BASE: usize = 1020; // + 0..8
pub const ID_LANG_EN: usize = 1040;
pub const ID_LANG_HINGLISH: usize = 1041;
pub const ID_LANG_HI: usize = 1042;
pub const ID_LANG_AUTO: usize = 1043;
pub const ID_TOGGLE_FILLERS: usize = 1050;
pub const ID_STYLE_CLEAN: usize = 1060;
pub const ID_STYLE_POLISHED: usize = 1061;
pub const ID_STYLE_RAW: usize = 1062;
pub const ID_COPY_LAST: usize = 1070;
pub const ID_OPEN_MODELS: usize = 1071;
pub const ID_OPEN_HISTORY: usize = 1072;
pub const ID_TOGGLE_STARTUP: usize = 1073;
pub const ID_CHECK_UPDATES: usize = 1074;
pub const ID_QUIT: usize = 1099;

#[repr(C)]
#[derive(Copy, Clone)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct GUID {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct NOTIFYICONDATAW {
    cb_size: u32,
    h_wnd: *mut c_void,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: *mut c_void,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_timeout_or_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: GUID,
    h_balloon_icon: *mut c_void,
}

#[repr(C)]
struct ICONINFO {
    f_icon: i32,
    x_hotspot: u32,
    y_hotspot: u32,
    hbm_mask: *mut c_void,
    hbm_color: *mut c_void,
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

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NOTIFYICONDATAW) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterWindowMessageW(lp_string: *const u16) -> u32;
    fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        cls: *const u16,
        title: *const u16,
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
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> isize;
    fn DestroyWindow(hwnd: *mut c_void) -> i32;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> i32;
    fn GetMessageW(msg: *mut MSG, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> i32;
    fn DispatchMessageW(msg: *const MSG) -> isize;
    fn SetWindowLongPtrW(hwnd: *mut c_void, idx: i32, val: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: *mut c_void, idx: i32) -> isize;
    fn CreatePopupMenu() -> *mut c_void;
    fn DestroyMenu(hmenu: *mut c_void) -> i32;
    fn AppendMenuW(hmenu: *mut c_void, flags: u32, id: usize, item: *const u16) -> i32;
    fn SetMenuDefaultItem(hmenu: *mut c_void, item: u32, by_pos: u32) -> i32;
    fn TrackPopupMenu(
        hmenu: *mut c_void,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: *mut c_void,
        rect: *const c_void,
    ) -> i32;
    fn GetCursorPos(pt: *mut POINT) -> i32;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn CreateIconIndirect(piconinfo: *const ICONINFO) -> *mut c_void;
    fn DestroyIcon(hicon: *mut c_void) -> i32;
    fn GetDC(hwnd: *mut c_void) -> *mut c_void;
    fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateDIBSection(
        hdc: *mut c_void,
        pbmi: *const BITMAPINFO,
        usage: u32,
        ppv_bits: *mut *mut c_void,
        h_sec: *mut c_void,
        off: u32,
    ) -> *mut c_void;
    fn CreateBitmap(w: i32, h: i32, planes: u32, bpp: u32, bits: *const c_void) -> *mut c_void;
    fn DeleteObject(ho: *mut c_void) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rounded_rect_sdf(px: f32, py: f32, x1: f32, y1: f32, x2: f32, y2: f32, r: f32) -> f32 {
    let cx = 0.5 * (x1 + x2);
    let cy = 0.5 * (y1 + y2);
    let hx = 0.5 * (x2 - x1) - r;
    let hy = 0.5 * (y2 - y1) - r;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    let out_dist = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let in_dist = dx.max(dy).min(0.0);
    out_dist + in_dist - r
}

/// Render a crisp 64x64 antialiased ARGB system tray HICON reflecting live mode & state.
unsafe fn build_tray_hicon(mode: &str, recording: bool, paused: bool) -> *mut c_void {
    let (br, bg, bb): (f32, f32, f32) = if paused {
        (107.0, 114.0, 128.0)
    } else if recording {
        if mode == "live" {
            (14.0, 165.0, 233.0)
        } else {
            (239.0, 68.0, 68.0)
        }
    } else if mode == "live" {
        (14.0, 165.0, 233.0)
    } else if mode == "cloud" {
        (79.0, 124.0, 255.0)
    } else {
        (34.0, 197.0, 132.0)
    };

    let w = 64i32;
    let h = 64i32;
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    let bars: &[(f32, f32, f32)] = &[
        (17.0, 26.0, 38.0),
        (27.0, 16.0, 48.0),
        (37.0, 20.0, 44.0),
        (47.0, 27.0, 37.0),
    ];

    for iy in 0..h {
        let py = iy as f32 + 0.5;
        for ix in 0..w {
            let px = ix as f32 + 0.5;
            let d_bg = rounded_rect_sdf(px, py, 4.0, 4.0, 60.0, 60.0, 15.0);
            let bg_cov = (0.6 - d_bg).clamp(0.0, 1.0);
            if bg_cov <= 0.0 {
                continue;
            }
            let mut bar_cov = 0.0f32;
            for &(bx, y1, y2) in bars {
                let db = rounded_rect_sdf(px, py, bx - 3.0, y1, bx + 3.0, y2, 3.0);
                bar_cov = bar_cov.max((0.6 - db).clamp(0.0, 1.0));
            }
            let r = br * (1.0 - bar_cov) + 255.0 * bar_cov;
            let g = bg * (1.0 - bar_cov) + 255.0 * bar_cov;
            let b = bb * (1.0 - bar_cov) + 255.0 * bar_cov;
            let idx = ((iy * w + ix) * 4) as usize;
            bgra[idx] = (b * bg_cov).round().clamp(0.0, 255.0) as u8;
            bgra[idx + 1] = (g * bg_cov).round().clamp(0.0, 255.0) as u8;
            bgra[idx + 2] = (r * bg_cov).round().clamp(0.0, 255.0) as u8;
            bgra[idx + 3] = (255.0 * bg_cov).round() as u8;
        }
    }

    let hdc = GetDC(null_mut());
    let bmi = BITMAPINFO {
        bmi_header: BITMAPINFOHEADER {
            bi_size: size_of::<BITMAPINFOHEADER>() as u32,
            bi_width: w,
            bi_height: -h,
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
    let hbm_color = CreateDIBSection(hdc, &bmi, 0, &mut bits_ptr, null_mut(), 0);
    ReleaseDC(null_mut(), hdc);
    if hbm_color.is_null() || bits_ptr.is_null() {
        return null_mut();
    }
    copy_nonoverlapping(bgra.as_ptr(), bits_ptr as *mut u8, bgra.len());
    let mask_bytes = vec![0u8; ((w * h) / 8) as usize];
    let hbm_mask = CreateBitmap(w, h, 1, 1, mask_bytes.as_ptr() as *const c_void);

    let ii = ICONINFO {
        f_icon: 1,
        x_hotspot: 0,
        y_hotspot: 0,
        hbm_mask,
        hbm_color,
    };
    let hicon = CreateIconIndirect(&ii);
    DeleteObject(hbm_color);
    if !hbm_mask.is_null() {
        DeleteObject(hbm_mask);
    }
    hicon
}

struct TrayWinContext {
    config_mgr: ConfigManager,
    updater: UpdateManager,
    paused: Arc<AtomicBool>,
    recording: Arc<AtomicBool>,
    on_command: Box<dyn Fn(usize) + Send + Sync>,
    current_icon: *mut c_void,
    taskbar_created_msg: u32,
}

impl TrayWinContext {
    fn compute_tooltip(&self) -> String {
        if self.paused.load(Ordering::Relaxed) {
            return "WinFlow — Paused".to_string();
        }
        let cfg = self.config_mgr.get();
        let desc = match cfg.engine_mode.as_str() {
            "live" => "Gemini Live",
            "cloud" => provider_spec(&cfg.cloud_provider).badge,
            _ => "Offline",
        };
        let lang_tag = if cfg.language == "hinglish" {
            " • Hinglish"
        } else {
            ""
        };
        format!("WinFlow — {desc}{lang_tag} (Alt+X)")
    }

    unsafe fn update_notify_icon(&mut self, hwnd: *mut c_void, add: bool) {
        let cfg = self.config_mgr.get();
        let new_icon = build_tray_hicon(
            &cfg.engine_mode,
            self.recording.load(Ordering::Relaxed),
            self.paused.load(Ordering::Relaxed),
        );
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cb_size = size_of::<NOTIFYICONDATAW>() as u32;
        nid.h_wnd = hwnd;
        nid.u_id = 1;
        nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.u_callback_message = WM_TRAY_ICON;
        nid.h_icon = new_icon;

        let tip = self.compute_tooltip();
        for (i, cu) in tip.encode_utf16().take(127).enumerate() {
            nid.sz_tip[i] = cu;
        }

        Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &nid);

        if !self.current_icon.is_null() {
            DestroyIcon(self.current_icon);
        }
        self.current_icon = new_icon;
    }

    unsafe fn show_popup_menu(&self, hwnd: *mut c_void) {
        let cfg = self.config_mgr.get();
        let hmenu = CreatePopupMenu();
        if hmenu.is_null() {
            return;
        }

        let append = |menu: *mut c_void, flags: u32, id: usize, label: &str| {
            let w = to_wide(label);
            AppendMenuW(menu, flags, id, w.as_ptr());
        };

        append(hmenu, MF_STRING, ID_OPEN_WINFLOW, "Open WinFlow");
        SetMenuDefaultItem(hmenu, ID_OPEN_WINFLOW as u32, 0);

        if let Some(ready) = self.updater.ready_update() {
            if ready.installer_path.as_ref().map(|p| p.exists()).unwrap_or(false) {
                append(
                    hmenu,
                    MF_STRING,
                    ID_INSTALL_UPDATE,
                    &format!("Install Update ({})", ready.tag_name),
                );
            }
        }

        let pause_flag = if self.paused.load(Ordering::Relaxed) {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        append(hmenu, pause_flag, ID_PAUSE, "Pause");
        AppendMenuW(hmenu, MF_SEPARATOR, 0, null());

        append(
            hmenu,
            MF_STRING | if cfg.engine_mode == "live" { MF_CHECKED } else { 0 },
            ID_MODE_LIVE,
            "Gemini Live",
        );
        append(
            hmenu,
            MF_STRING | if cfg.engine_mode == "cloud" { MF_CHECKED } else { 0 },
            ID_MODE_CLOUD,
            "Cloud",
        );
        append(
            hmenu,
            MF_STRING | if cfg.engine_mode == "local" { MF_CHECKED } else { 0 },
            ID_MODE_LOCAL,
            "Offline",
        );

        let prov_menu = CreatePopupMenu();
        for (idx, p) in SUPPORTED_PROVIDERS.iter().enumerate() {
            let checked = cfg.engine_mode == "cloud" && cfg.cloud_provider == p.id;
            append(
                prov_menu,
                MF_STRING | if checked { MF_CHECKED } else { 0 },
                ID_PROV_BASE + idx,
                p.label,
            );
        }
        let w_prov = to_wide("Provider");
        AppendMenuW(hmenu, MF_POPUP, prov_menu as usize, w_prov.as_ptr());

        let lang_menu = CreatePopupMenu();
        for (id, code, lbl) in [
            (ID_LANG_EN, "en", "English"),
            (ID_LANG_HINGLISH, "hinglish", "Hinglish"),
            (ID_LANG_HI, "hi", "Hindi"),
            (ID_LANG_AUTO, "auto", "Auto"),
        ] {
            append(
                lang_menu,
                MF_STRING | if cfg.language == code { MF_CHECKED } else { 0 },
                id,
                lbl,
            );
        }
        let w_lang = to_wide("Language");
        AppendMenuW(hmenu, MF_POPUP, lang_menu as usize, w_lang.as_ptr());

        AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
        append(
            hmenu,
            MF_STRING | if cfg.remove_fillers { MF_CHECKED } else { 0 },
            ID_TOGGLE_FILLERS,
            "Remove Filler Words",
        );

        let style_menu = CreatePopupMenu();
        for (id, code, lbl) in [
            (ID_STYLE_CLEAN, "clean", "Natural"),
            (ID_STYLE_POLISHED, "polished", "Polished"),
            (ID_STYLE_RAW, "raw", "Raw"),
        ] {
            append(
                style_menu,
                MF_STRING | if cfg.style_mode == code { MF_CHECKED } else { 0 },
                id,
                lbl,
            );
        }
        let w_style = to_wide("Style");
        AppendMenuW(hmenu, MF_POPUP, style_menu as usize, w_style.as_ptr());

        AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
        append(hmenu, MF_STRING, ID_COPY_LAST, "Copy Last");
        append(hmenu, MF_STRING, ID_OPEN_MODELS, "Offline Models");
        append(hmenu, MF_STRING, ID_OPEN_HISTORY, "History");
        append(
            hmenu,
            MF_STRING | if is_startup_enabled() { MF_CHECKED } else { 0 },
            ID_TOGGLE_STARTUP,
            "Launch at Startup",
        );
        append(hmenu, MF_STRING, ID_CHECK_UPDATES, "Check for Updates");
        AppendMenuW(hmenu, MF_SEPARATOR, 0, null());
        append(hmenu, MF_STRING, ID_QUIT, "Quit");

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            hmenu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, 0, 0, 0);
        DestroyMenu(hmenu);

        if cmd > 0 {
            (self.on_command)(cmd as usize);
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: *mut c_void,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayWinContext;
    if !ptr.is_null() {
        let ctx = &mut *ptr;
        if ctx.taskbar_created_msg != 0 && msg == ctx.taskbar_created_msg {
            ctx.update_notify_icon(hwnd, true);
            return 0;
        }
        match msg {
            WM_TRAY_ICON => {
                let ev = (l_param as u32) & 0xFFFF;
                if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                    ctx.show_popup_menu(hwnd);
                } else if ev == WM_LBUTTONDBLCLK || ev == WM_LBUTTONUP {
                    (ctx.on_command)(ID_OPEN_WINFLOW);
                }
                return 0;
            }
            WM_COMMAND => {
                let cmd_id = w_param & 0xFFFF;
                if cmd_id > 0 {
                    (ctx.on_command)(cmd_id);
                }
                return 0;
            }
            WM_TRAY_REFRESH => {
                ctx.update_notify_icon(hwnd, false);
                return 0;
            }
            WM_TRAY_QUIT => {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cb_size = size_of::<NOTIFYICONDATAW>() as u32;
                nid.h_wnd = hwnd;
                nid.u_id = 1;
                Shell_NotifyIconW(NIM_DELETE, &nid);
                if !ctx.current_icon.is_null() {
                    DestroyIcon(ctx.current_icon);
                    ctx.current_icon = null_mut();
                }
                DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, w_param, l_param)
}

#[derive(Clone)]
pub struct TrayHandle {
    hwnd: Arc<AtomicPtr<c_void>>,
}

impl TrayHandle {
    pub fn new() -> Self {
        Self {
            hwnd: Arc::new(AtomicPtr::new(null_mut())),
        }
    }

    pub fn refresh(&self) {
        let h = self.hwnd.load(Ordering::SeqCst);
        if !h.is_null() {
            unsafe {
                PostMessageW(h, WM_TRAY_REFRESH, 0, 0);
            }
        }
    }

    pub fn quit(&self) {
        let h = self.hwnd.load(Ordering::SeqCst);
        if !h.is_null() {
            unsafe {
                PostMessageW(h, WM_TRAY_QUIT, 0, 0);
            }
        }
    }
}

pub fn run_tray_message_loop(
    handle: TrayHandle,
    config_mgr: ConfigManager,
    updater: UpdateManager,
    paused: Arc<AtomicBool>,
    recording: Arc<AtomicBool>,
    on_command: Box<dyn Fn(usize) + Send + Sync>,
) {
    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls = to_wide("WinFlowRustTrayClass");
        let title = to_wide("WinFlow Tray");
        let tb_msg = RegisterWindowMessageW(to_wide("TaskbarCreated").as_ptr());

        let wc = WNDCLASSEXW {
            cb_size: size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfn_wnd_proc: tray_wnd_proc,
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: hinst,
            h_icon: null_mut(),
            h_cursor: null_mut(),
            hbr_background: null_mut(),
            lpsz_menu_name: null(),
            lpsz_class_name: cls.as_ptr(),
            h_icon_sm: null_mut(),
        };
        RegisterClassExW(&wc);

        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null_mut(),
        );
        if hwnd.is_null() {
            return;
        }

        let mut ctx = Box::new(TrayWinContext {
            config_mgr,
            updater,
            paused,
            recording,
            on_command,
            current_icon: null_mut(),
            taskbar_created_msg: tb_msg,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *ctx as *mut TrayWinContext) as isize);
        ctx.update_notify_icon(hwnd, true);
        handle.hwnd.store(hwnd, Ordering::SeqCst);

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
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
