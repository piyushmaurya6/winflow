use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{copy_nonoverlapping, null_mut};
use std::thread;
use std::time::{Duration, Instant};

pub const INPUT_KEYBOARD: u32 = 1;
pub const KEYEVENTF_KEYUP: u32 = 0x0002;
pub const KEYEVENTF_UNICODE: u32 = 0x0004;
pub const MAGIC_EXTRA_INFO: usize = 0x57464C57; // "WFLW"

pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: i32 = 0x10;
pub const VK_CONTROL: i32 = 0x11;
pub const VK_MENU: i32 = 0x12;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_X: u32 = 0x58;
pub const VK_V: u16 = 0x56;
pub const VK_LWIN: i32 = 0x5B;
pub const VK_RWIN: i32 = 0x5C;
pub const VK_LSHIFT: u32 = 0xA0;
pub const VK_RSHIFT: u32 = 0xA1;
pub const VK_LCONTROL: u32 = 0xA2;
pub const VK_RCONTROL: u32 = 0xA3;
pub const VK_LMENU: i32 = 0xA4;
pub const VK_RMENU: i32 = 0xA5;
pub const VK_MENU_MASK: u16 = 0xE8;

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;

#[repr(C)]
#[derive(Copy, Clone)]
pub struct MOUSEINPUT {
    pub dx: i32,
    pub dy: i32,
    pub mouse_data: u32,
    pub dw_flags: u32,
    pub time: u32,
    pub dw_extra_info: usize,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct KEYBDINPUT {
    pub w_vk: u16,
    pub w_scan: u16,
    pub dw_flags: u32,
    pub time: u32,
    pub dw_extra_info: usize,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct HARDWAREINPUT {
    pub u_msg: u32,
    pub w_param_l: u16,
    pub w_param_h: u16,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub union INPUT_UNION {
    pub mi: MOUSEINPUT,
    pub ki: KEYBDINPUT,
    pub hi: HARDWAREINPUT,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct INPUT {
    pub r#type: u32,
    pub u: INPUT_UNION,
}

#[link(name = "user32")]
extern "system" {
    pub fn SendInput(c_inputs: u32, p_inputs: *const INPUT, cb_size: i32) -> u32;
    pub fn GetAsyncKeyState(v_key: i32) -> i16;
    fn OpenClipboard(h_wnd_new_owner: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(u_format: u32) -> *mut c_void;
    fn SetClipboardData(u_format: u32, h_mem: *mut c_void) -> *mut c_void;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> *mut c_void;
    fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(h_mem: *mut c_void) -> i32;
    fn GlobalFree(h_mem: *mut c_void) -> *mut c_void;
}

pub fn make_key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUT_UNION {
            ki: KEYBDINPUT {
                w_vk: vk,
                w_scan: scan,
                dw_flags: flags,
                time: 0,
                dw_extra_info: MAGIC_EXTRA_INFO,
            },
        },
    }
}

pub fn send_alt_menu_mask() {
    let inputs = [
        make_key_input(VK_MENU_MASK, 0, 0),
        make_key_input(VK_MENU_MASK, 0, KEYEVENTF_KEYUP),
    ];
    unsafe {
        SendInput(2, inputs.as_ptr(), size_of::<INPUT>() as i32);
    }
}

fn open_clipboard_retry(retries: usize, delay_ms: u64) -> bool {
    for _ in 0..retries {
        if unsafe { OpenClipboard(null_mut()) } != 0 {
            return true;
        }
        thread::sleep(Duration::from_millis(delay_ms));
    }
    false
}

pub fn get_clipboard_text() -> Option<String> {
    if !open_clipboard_retry(8, 15) {
        return None;
    }
    let out = unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_null() {
            None
        } else {
            let ptr = GlobalLock(handle) as *const u16;
            if ptr.is_null() {
                None
            } else {
                let mut len = 0usize;
                while *ptr.add(len) != 0 && len < 1_000_000 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let s = String::from_utf16_lossy(slice);
                GlobalUnlock(handle);
                Some(s)
            }
        }
    };
    unsafe {
        CloseClipboard();
    }
    out
}

pub fn set_clipboard_text(text: &str) -> bool {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * 2;
    if !open_clipboard_retry(8, 15) {
        return false;
    }
    let ok = unsafe {
        EmptyClipboard();
        let h_mem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if h_mem.is_null() {
            false
        } else {
            let ptr = GlobalLock(h_mem) as *mut u8;
            if ptr.is_null() {
                GlobalFree(h_mem);
                false
            } else {
                copy_nonoverlapping(utf16.as_ptr() as *const u8, ptr, byte_len);
                GlobalUnlock(h_mem);
                if SetClipboardData(CF_UNICODETEXT, h_mem).is_null() {
                    GlobalFree(h_mem);
                    false
                } else {
                    true
                }
            }
        }
    };
    unsafe {
        CloseClipboard();
    }
    ok
}

pub fn is_modifier_held() -> bool {
    unsafe {
        for vk in [VK_MENU, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN, VK_CONTROL] {
            if (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 {
                return true;
            }
        }
    }
    false
}

pub fn wait_for_modifiers_release(timeout_ms: u64) {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline {
        if !is_modifier_held() {
            return;
        }
        thread::sleep(Duration::from_millis(12));
    }
}

pub fn build_unicode_inputs(text: &str) -> Vec<INPUT> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut events = Vec::with_capacity(normalized.len() * 2);
    for ch in normalized.chars() {
        if ch == '\n' {
            events.push(make_key_input(VK_RETURN, 0, 0));
            events.push(make_key_input(VK_RETURN, 0, KEYEVENTF_KEYUP));
            continue;
        }
        let mut buf = [0u16; 2];
        for &cu in ch.encode_utf16(&mut buf).iter() {
            events.push(make_key_input(0, cu, KEYEVENTF_UNICODE));
            events.push(make_key_input(0, cu, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
    }
    events
}

pub fn type_text_at_cursor(text: &str, wait_for_modifiers: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    if wait_for_modifiers {
        wait_for_modifiers_release(450);
    }
    let events = build_unicode_inputs(text);
    if events.is_empty() {
        return false;
    }
    let cb = size_of::<INPUT>() as i32;
    for chunk in events.chunks(64) {
        unsafe {
            SendInput(chunk.len() as u32, chunk.as_ptr(), cb);
        }
        if events.len() > 64 {
            thread::sleep(Duration::from_millis(2));
        }
    }
    true
}

fn send_ctrl_v() {
    let inputs = [
        make_key_input(VK_CONTROL as u16, 0, 0),
        make_key_input(VK_V, 0, 0),
        make_key_input(VK_V, 0, KEYEVENTF_KEYUP),
        make_key_input(VK_CONTROL as u16, 0, KEYEVENTF_KEYUP),
    ];
    unsafe {
        SendInput(4, inputs.as_ptr(), size_of::<INPUT>() as i32);
    }
}

pub fn paste_text_at_cursor(text: &str, restore_clipboard: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    let prev_clip = if restore_clipboard {
        get_clipboard_text()
    } else {
        None
    };

    if !set_clipboard_text(text) {
        return false;
    }

    wait_for_modifiers_release(450);
    thread::sleep(Duration::from_millis(25));
    send_ctrl_v();

    if restore_clipboard {
        if let Some(prev) = prev_clip {
            thread::sleep(Duration::from_millis(140));
            let _ = set_clipboard_text(&prev);
        }
    }
    true
}
