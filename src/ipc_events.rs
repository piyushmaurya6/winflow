use std::env;
use std::ffi::c_void;
use std::ptr::{null, null_mut};

pub const EVENT_MODIFY_STATE: u32 = 0x0002;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const WAIT_OBJECT_0: u32 = 0;

#[link(name = "kernel32")]
extern "system" {
    pub fn CreateMutexW(
        attrs: *const c_void,
        initial_owner: i32,
        name: *const u16,
    ) -> *mut c_void;
    pub fn CreateEventW(
        attrs: *const c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> *mut c_void;
    pub fn OpenEventW(desired_access: u32, inherit: i32, name: *const u16) -> *mut c_void;
    pub fn SetEvent(h_event: *mut c_void) -> i32;
    pub fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
    pub fn CloseHandle(h_object: *mut c_void) -> i32;
    pub fn GetLastError() -> u32;
}

fn instance_suffix() -> String {
    env::var("WINFLOW_INSTANCE_ID").unwrap_or_default()
}

pub fn single_instance_mutex_name() -> String {
    format!("Local\\WinFlowSingleInstanceMutex{}", instance_suffix())
}
pub fn settings_mutex_name() -> String {
    format!("Local\\WinFlowSettingsWindowMutex{}", instance_suffix())
}
pub fn reload_event_name() -> String {
    format!("Local\\WinFlowReloadConfigEvent{}", instance_suffix())
}
pub fn focus_settings_event_name() -> String {
    format!("Local\\WinFlowFocusSettingsEvent{}", instance_suffix())
}
pub fn shutdown_event_name() -> String {
    format!("Local\\WinFlowShutdownEvent{}", instance_suffix())
}
pub fn check_update_event_name() -> String {
    format!("Local\\WinFlowCheckUpdateEvent{}", instance_suffix())
}
pub fn unload_model_event_name() -> String {
    format!("Local\\WinFlowUnloadModelEvent{}", instance_suffix())
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct WinHandle(pub *mut c_void);
unsafe impl Send for WinHandle {}
unsafe impl Sync for WinHandle {}

impl Drop for WinHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
            self.0 = null_mut();
        }
    }
}

pub fn try_acquire_mutex(name: &str) -> Option<WinHandle> {
    let w = to_wide(name);
    unsafe {
        let h = CreateMutexW(null(), 0, w.as_ptr());
        if h.is_null() {
            return None;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(h);
            return None;
        }
        Some(WinHandle(h))
    }
}

pub fn create_named_event(name: &str, manual_reset: bool) -> Option<WinHandle> {
    let w = to_wide(name);
    unsafe {
        let h = CreateEventW(null(), if manual_reset { 1 } else { 0 }, 0, w.as_ptr());
        if h.is_null() {
            None
        } else {
            Some(WinHandle(h))
        }
    }
}

pub fn signal_named_event(name: &str) -> bool {
    let w = to_wide(name);
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, w.as_ptr());
        if h.is_null() {
            return false;
        }
        let ok = SetEvent(h) != 0;
        CloseHandle(h);
        ok
    }
}

pub fn is_event_openable(name: &str) -> bool {
    let w = to_wide(name);
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, w.as_ptr());
        if h.is_null() {
            false
        } else {
            CloseHandle(h);
            true
        }
    }
}

pub fn wait_event(handle: &WinHandle, timeout_ms: u32) -> bool {
    if handle.0.is_null() {
        return false;
    }
    unsafe { WaitForSingleObject(handle.0, timeout_ms) == WAIT_OBJECT_0 }
}
