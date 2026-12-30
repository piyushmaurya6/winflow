use crate::injector::{
    send_alt_menu_mask, GetAsyncKeyState, MAGIC_EXTRA_INFO, VK_CONTROL, VK_ESCAPE, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    VK_X,
};
use once_cell::sync::OnceCell;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const WH_KEYBOARD_LL: i32 = 13;
pub const WM_KEYDOWN: usize = 0x0100;
pub const WM_KEYUP: usize = 0x0101;
pub const WM_SYSKEYDOWN: usize = 0x0104;
pub const WM_SYSKEYUP: usize = 0x0105;
pub const WM_QUIT: u32 = 0x0012;
pub const LLKHF_ALTDOWN: u32 = 0x0020;

#[repr(C)]
#[derive(Copy, Clone, Debug)]
pub struct KBDLLHOOKSTRUCT {
    pub vk_code: u32,
    pub scan_code: u32,
    pub flags: u32,
    pub time: u32,
    pub dw_extra_info: usize,
}

#[repr(C)]
pub struct MSG {
    pub hwnd: *mut c_void,
    pub message: u32,
    pub w_param: usize,
    pub l_param: isize,
    pub time: u32,
    pub pt_x: i32,
    pub pt_y: i32,
}

type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

#[link(name = "user32")]
extern "system" {
    fn SetWindowsHookExW(
        id_hook: i32,
        lpfn: HookProc,
        hmod: *mut c_void,
        dw_thread_id: u32,
    ) -> *mut c_void;
    fn CallNextHookEx(hhk: *mut c_void, n_code: i32, w_param: usize, l_param: isize) -> isize;
    fn UnhookWindowsHookEx(hhk: *mut c_void) -> i32;
    fn GetMessageW(lp_msg: *mut MSG, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HotkeyEvent {
    Start(String),
    ModeChanged(String),
    Stop,
    Cancel,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookState {
    Idle,
    PendingHybrid,
    Holding,
    Toggled,
}

pub struct HookCore {
    pub lalt_down: bool,
    pub ralt_down: bool,
    pub alt_down_ts: Option<Instant>,
    pub ctrl_down: bool,
    pub shift_down: bool,
    pub win_down: bool,
    pub swallowing_x: bool,
    pub press_time: Instant,
    pub state: HookState,
}

impl Default for HookCore {
    fn default() -> Self {
        Self {
            lalt_down: false,
            ralt_down: false,
            alt_down_ts: None,
            ctrl_down: false,
            shift_down: false,
            win_down: false,
            swallowing_x: false,
            press_time: Instant::now(),
            state: HookState::Idle,
        }
    }
}

pub struct AltXHotkeyState {
    pub core: Mutex<HookCore>,
    pub tx: mpsc::Sender<HotkeyEvent>,
    pub get_mode: Box<dyn Fn() -> String + Send + Sync>,
    pub get_hold_ms: Box<dyn Fn() -> u64 + Send + Sync>,
    pub is_paused: Box<dyn Fn() -> bool + Send + Sync>,
    pub send_mask_key: bool,
}

impl AltXHotkeyState {
    pub fn is_recording(&self) -> bool {
        let g = self.core.lock().unwrap();
        matches!(g.state, HookState::PendingHybrid | HookState::Holding | HookState::Toggled)
    }

    pub fn reset_state(&self) {
        let mut g = self.core.lock().unwrap();
        g.state = HookState::Idle;
    }

    fn is_pure_alt_down(core: &mut HookCore, flags: u32) -> bool {
        if core.ctrl_down || core.shift_down || core.win_down {
            return false;
        }
        if (flags & LLKHF_ALTDOWN) != 0 {
            return true;
        }
        if core.lalt_down || core.ralt_down {
            if let Some(ts) = core.alt_down_ts {
                if ts.elapsed() < Duration::from_secs(10) {
                    return true;
                }
            }
            let alt_async = unsafe {
                ((GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0)
                    || ((GetAsyncKeyState(VK_LMENU) as u16 & 0x8000) != 0)
                    || ((GetAsyncKeyState(VK_RMENU) as u16 & 0x8000) != 0)
            };
            if !alt_async {
                core.lalt_down = false;
                core.ralt_down = false;
                return false;
            }
            return true;
        }
        unsafe {
            ((GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_LMENU) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_RMENU) as u16 & 0x8000) != 0)
        }
    }

    fn handle_chord_release(&self, core: &mut HookCore) {
        match core.state {
            HookState::PendingHybrid => {
                let thresh = Duration::from_millis((self.get_hold_ms)().max(150));
                if core.press_time.elapsed() < thresh {
                    core.state = HookState::Toggled;
                    let _ = self.tx.send(HotkeyEvent::ModeChanged("toggled".to_string()));
                } else {
                    core.state = HookState::Idle;
                    let _ = self.tx.send(HotkeyEvent::Stop);
                }
            }
            HookState::Holding => {
                core.state = HookState::Idle;
                let _ = self.tx.send(HotkeyEvent::Stop);
            }
            _ => {}
        }
    }

    /// Returns true (`1`) when the keystroke must be swallowed, false (`0`) when passed through.
    pub fn process_key_event(&self, msg: usize, kb: &KBDLLHOOKSTRUCT) -> bool {
        if (self.is_paused)() || kb.dw_extra_info == MAGIC_EXTRA_INFO {
            return false;
        }

        let vk = kb.vk_code;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;

        let mut core = self.core.lock().unwrap();

        if vk == VK_LMENU as u32 || vk == VK_MENU as u32 {
            if is_down && !core.lalt_down {
                core.alt_down_ts = Some(Instant::now());
            }
            core.lalt_down = is_down;
            if is_up && core.swallowing_x {
                self.handle_chord_release(&mut core);
            }
            return false;
        }

        if vk == VK_RMENU as u32 {
            if is_down && !core.ralt_down {
                core.alt_down_ts = Some(Instant::now());
            }
            core.ralt_down = is_down;
            if is_up && core.swallowing_x {
                self.handle_chord_release(&mut core);
            }
            return false;
        }

        if vk == VK_CONTROL as u32 || vk == VK_LCONTROL || vk == VK_RCONTROL {
            core.ctrl_down = is_down;
            return false;
        }
        if vk == VK_SHIFT as u32 || vk == VK_LSHIFT || vk == VK_RSHIFT {
            core.shift_down = is_down;
            return false;
        }
        if vk == VK_LWIN as u32 || vk == VK_RWIN as u32 {
            core.win_down = is_down;
            return false;
        }

        if vk == VK_X {
            if is_down {
                if core.swallowing_x
                    && core.state == HookState::Idle
                    && core.press_time.elapsed() > Duration::from_secs(3)
                {
                    core.swallowing_x = false;
                }

                if core.swallowing_x {
                    if core.state == HookState::PendingHybrid {
                        let thresh = Duration::from_millis((self.get_hold_ms)().max(150));
                        if core.press_time.elapsed() >= thresh {
                            core.state = HookState::Holding;
                            let _ = self.tx.send(HotkeyEvent::ModeChanged("holding".to_string()));
                        }
                    }
                    return true;
                }

                if Self::is_pure_alt_down(&mut core, kb.flags) {
                    core.swallowing_x = true;
                    let do_mask = self.send_mask_key;
                    let mode = (self.get_mode)();
                    match core.state {
                        HookState::Toggled => {
                            core.state = HookState::Idle;
                            let _ = self.tx.send(HotkeyEvent::Stop);
                        }
                        HookState::Idle => {
                            core.press_time = Instant::now();
                            if mode == "toggle" {
                                core.state = HookState::Toggled;
                                let _ = self.tx.send(HotkeyEvent::Start("toggled".to_string()));
                            } else if mode == "hold" {
                                core.state = HookState::Holding;
                                let _ = self.tx.send(HotkeyEvent::Start("holding".to_string()));
                            } else {
                                core.state = HookState::PendingHybrid;
                                let _ = self.tx.send(HotkeyEvent::Start("hybrid".to_string()));
                            }
                        }
                        _ => {}
                    }
                    drop(core);
                    if do_mask {
                        send_alt_menu_mask();
                    }
                    return true;
                }
            } else if is_up && core.swallowing_x {
                core.swallowing_x = false;
                self.handle_chord_release(&mut core);
                return true;
            }
            return false;
        }

        if vk == VK_ESCAPE && is_down {
            if matches!(core.state, HookState::PendingHybrid | HookState::Holding | HookState::Toggled)
            {
                core.state = HookState::Idle;
                let _ = self.tx.send(HotkeyEvent::Cancel);
                return true;
            }
        }

        false
    }
}

static GLOBAL_HOOK_STATE: OnceCell<Arc<AltXHotkeyState>> = OnceCell::new();

unsafe extern "system" fn low_level_keyboard_proc(
    n_code: i32,
    w_param: usize,
    l_param: isize,
) -> isize {
    if n_code >= 0 && l_param != 0 {
        if let Some(st) = GLOBAL_HOOK_STATE.get() {
            let kb = &*(l_param as *const KBDLLHOOKSTRUCT);
            if st.process_key_event(w_param, kb) {
                return 1;
            }
        }
    }
    CallNextHookEx(null_mut(), n_code, w_param, l_param)
}

pub struct AltXHotkeyListener {
    pub state: Arc<AltXHotkeyState>,
    running: Arc<AtomicBool>,
    hook_tid: Arc<AtomicU32>,
}

impl AltXHotkeyListener {
    pub fn start<FStart, FStop, FCancel, FMode>(
        on_start: FStart,
        on_stop: FStop,
        on_cancel: FCancel,
        on_mode_changed: FMode,
        get_mode: Box<dyn Fn() -> String + Send + Sync>,
        get_hold_ms: Box<dyn Fn() -> u64 + Send + Sync>,
        is_paused: Box<dyn Fn() -> bool + Send + Sync>,
    ) -> Self
    where
        FStart: Fn(String) + Send + 'static,
        FStop: Fn() + Send + 'static,
        FCancel: Fn() + Send + 'static,
        FMode: Fn(String) + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<HotkeyEvent>();
        let state = Arc::new(AltXHotkeyState {
            core: Mutex::new(HookCore::default()),
            tx,
            get_mode,
            get_hold_ms,
            is_paused,
            send_mask_key: true,
        });
        let _ = GLOBAL_HOOK_STATE.set(state.clone());

        let running = Arc::new(AtomicBool::new(true));
        let hook_tid = Arc::new(AtomicU32::new(0));

        let run_worker = running.clone();
        thread::Builder::new()
            .name("WinFlow-HotkeyWorker".to_string())
            .spawn(move || {
                while run_worker.load(Ordering::Relaxed) {
                    match rx.recv() {
                        Ok(HotkeyEvent::Start(m)) => on_start(m),
                        Ok(HotkeyEvent::ModeChanged(m)) => on_mode_changed(m),
                        Ok(HotkeyEvent::Stop) => on_stop(),
                        Ok(HotkeyEvent::Cancel) => on_cancel(),
                        Ok(HotkeyEvent::Quit) | Err(_) => break,
                    }
                }
            })
            .ok();

        let run_hook = running.clone();
        let tid_ref = hook_tid.clone();
        thread::Builder::new()
            .name("WinFlow-KeyboardHook".to_string())
            .spawn(move || unsafe {
                tid_ref.store(GetCurrentThreadId(), Ordering::SeqCst);
                let hhook = SetWindowsHookExW(WH_KEYBOARD_LL, low_level_keyboard_proc, null_mut(), 0);
                if hhook.is_null() {
                    crate::log_info("ERROR: SetWindowsHookExW failed for WH_KEYBOARD_LL");
                    return;
                }
                crate::log_info(&format!(
                    "Installed WH_KEYBOARD_LL hook for Alt+X (handle={:?})",
                    hhook
                ));
                let mut msg = MSG {
                    hwnd: null_mut(),
                    message: 0,
                    w_param: 0,
                    l_param: 0,
                    time: 0,
                    pt_x: 0,
                    pt_y: 0,
                };
                while run_hook.load(Ordering::Relaxed) {
                    let res = GetMessageW(&mut msg, null_mut(), 0, 0);
                    if res <= 0 {
                        break;
                    }
                }
                UnhookWindowsHookEx(hhook);
            })
            .ok();

        Self {
            state,
            running,
            hook_tid,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.state.is_recording()
    }

    pub fn reset_state(&self) {
        self.state.reset_state();
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        let _ = self.state.tx.send(HotkeyEvent::Quit);
        let tid = self.hook_tid.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
    }
}
