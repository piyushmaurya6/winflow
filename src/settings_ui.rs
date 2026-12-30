use crate::audio::list_input_devices;
use crate::config::{
    asset_ico_path, is_startup_enabled, models_dir, provider_spec, set_startup_enabled,
    updates_dir, ConfigManager, APP_VERSION,
};
use crate::injector::{get_clipboard_text, set_clipboard_text};
use crate::ipc_events::{
    check_update_event_name, create_named_event, focus_settings_event_name, is_event_openable,
    reload_event_name, settings_mutex_name, shutdown_event_name, signal_named_event,
    try_acquire_mutex, unload_model_event_name, wait_event,
};
use crate::models::{is_model_downloaded, OfflineModelManager, OFFLINE_MODEL_SPECS};
use crate::updater::{
    is_newer_version, launch_update_installer, prompt_user_to_install, verify_installer_file,
    UpdateInfo, UpdateManager,
};
use std::env;
use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::windows::WindowExtWindows,
    window::WindowBuilder,
};
use wry::WebViewBuilder;

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        dw_attribute: u32,
        pv_attribute: *const c_void,
        cb_attribute: u32,
    ) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn LoadImageW(
        hinst: *mut c_void,
        name: *const u16,
        tp: u32,
        cx: i32,
        cy: i32,
        load: u32,
    ) -> *mut c_void;
    fn SendMessageW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> isize;
    fn SetForegroundWindow(hwnd: *mut c_void) -> i32;
    fn ShowWindow(hwnd: *mut c_void, cmd: i32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: *mut c_void,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show_cmd: i32,
    ) -> *mut c_void;
}

pub struct SettingsWindowController {
    running: Arc<AtomicBool>,
}

impl SettingsWindowController {
    pub fn start<F>(config_mgr: ConfigManager, on_saved: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        let running = Arc::new(AtomicBool::new(true));
        let run_c = running.clone();
        thread::Builder::new()
            .name("WinFlow-ConfigWatch".to_string())
            .spawn(move || {
                if let Some(ev) = create_named_event(&reload_event_name(), false) {
                    while run_c.load(Ordering::Relaxed) {
                        if wait_event(&ev, 400) {
                            config_mgr.load();
                            on_saved();
                        }
                    }
                }
            })
            .ok();
        Self { running }
    }

    pub fn open_settings(&self, tab_index: usize) {
        let _ = signal_named_event(&check_update_event_name());
        if signal_named_event(&focus_settings_event_name()) {
            return;
        }
        if let Ok(exe) = env::current_exe() {
            let mut cmd = Command::new(&exe);
            cmd.args(["--settings", &format!("--tab={tab_index}")]);
            if let Some(dir) = exe.parent() {
                cmd.current_dir(dir);
            }
            cmd.creation_flags(CREATE_NO_WINDOW);
            let _ = cmd.spawn();
        }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

#[derive(Clone)]
pub struct SettingsJsApi {
    pub config_mgr: ConfigManager,
    pub initial_tab: usize,
    pub model_mgr: OfflineModelManager,
    pub updater: UpdateManager,
    pub updates_root: PathBuf,
}

impl SettingsJsApi {
    pub fn new(config_mgr: ConfigManager, initial_tab: usize, models_root: PathBuf) -> Self {
        let unload_cb = Arc::new(|| {
            let _ = signal_named_event(&unload_model_event_name());
        });
        Self {
            config_mgr,
            initial_tab,
            model_mgr: OfflineModelManager::new(models_root, Some(unload_cb)),
            updater: UpdateManager::new(None, None),
            updates_root: updates_dir(),
        }
    }

    fn find_cached_ready_update(&self) -> Option<serde_json::Value> {
        let rd = fs::read_dir(&self.updates_root).ok()?;
        let mut exes: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.starts_with("WinFlow-Setup-v") && n.ends_with(".exe"))
                    .unwrap_or(false)
            })
            .collect();
        exes.sort();
        exes.reverse();
        for exe in exes {
            if let Some(stem) = exe.file_stem().and_then(|s| s.to_str()) {
                let tag = stem.replacen("WinFlow-Setup-", "", 1);
                if is_newer_version(&tag, APP_VERSION) && verify_installer_file(&exe, 0, "") {
                    return Some(serde_json::json!({
                        "tag_name": tag,
                        "installer_path": exe.to_string_lossy().to_string()
                    }));
                }
            }
        }
        None
    }

    pub fn get_state(&self) -> serde_json::Value {
        let cfg = self.config_mgr.load();
        let models_snap = self.model_mgr.get_models_snapshot(&cfg.local_model_size);
        serde_json::json!({
            "engine_mode": cfg.engine_mode,
            "cloud_provider": cfg.cloud_provider,
            "api_keys": cfg.api_keys,
            "custom_base_url": cfg.custom_base_url,
            "custom_model": cfg.custom_model,
            "local_model_size": cfg.local_model_size,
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
            "version": APP_VERSION,
            "ready_update": self.find_cached_ready_update(),
            "models_info": models_snap,
            "history": cfg.history,
            "initial_tab": self.initial_tab,
        })
    }

    pub fn save_state(&self, payload: &serde_json::Value) -> bool {
        self.config_mgr.update_from_json(payload);
        let _ = signal_named_event(&reload_event_name());
        true
    }

    fn reconcile_active_after_delete(&self) -> (String, String) {
        let cfg = self.config_mgr.load();
        let root = self.model_mgr.models_root();
        if !is_model_downloaded(&cfg.local_model_size, root) {
            let fallback = OFFLINE_MODEL_SPECS
                .iter()
                .map(|s| s.id)
                .find(|id| is_model_downloaded(id, root));
            self.config_mgr.modify(|c| {
                if let Some(fb) = fallback {
                    c.local_model_size = fb.to_string();
                } else if c.engine_mode == "local" && !c.get_api_key(None).is_empty() {
                    c.engine_mode = "cloud".to_string();
                }
            });
        }
        let updated = self.config_mgr.load();
        let _ = signal_named_event(&reload_event_name());
        (updated.local_model_size, updated.engine_mode)
    }

    pub fn delete_offline_model(&self, model_id: &str) -> serde_json::Value {
        let mut res = self.model_mgr.delete_model(model_id);
        let (new_model, new_mode) = self.reconcile_active_after_delete();
        res["state"] = serde_json::json!({
            "local_model_size": new_model,
            "engine_mode": new_mode
        });
        res["models"] =
            serde_json::to_value(self.model_mgr.get_models_snapshot(&new_model)).unwrap_or_default();
        res
    }

    pub fn delete_all_offline_models(&self) -> serde_json::Value {
        let mut res = self.model_mgr.delete_all_models();
        let (new_model, new_mode) = self.reconcile_active_after_delete();
        res["state"] = serde_json::json!({
            "local_model_size": new_model,
            "engine_mode": new_mode
        });
        res["models"] =
            serde_json::to_value(self.model_mgr.get_models_snapshot(&new_model)).unwrap_or_default();
        res
    }

    pub fn verify_and_apply_key(
        &self,
        provider: &str,
        api_key: &str,
        custom_base_url: &str,
        custom_model: &str,
        preserve_live: bool,
    ) -> serde_json::Value {
        let key = api_key.trim();
        if key.is_empty() {
            return serde_json::json!({ "ok": false, "message": "Enter an API key" });
        }

        let target_mode = if preserve_live && provider == "gemini" {
            "live"
        } else {
            "cloud"
        };
        let badge = provider_spec(provider).badge;
        let mut verified_msg = if target_mode == "live" {
            "Gemini Live active".to_string()
        } else {
            format!("{badge} active")
        };

        let agent = crate::config::https_agent_builder()
            .timeout_connect(Duration::from_millis(4500))
            .timeout_read(Duration::from_millis(4500))
            .build();

        let status_code = |res: Result<ureq::Response, ureq::Error>| -> Option<u16> {
            match res {
                Ok(r) => Some(r.status()),
                Err(ureq::Error::Status(code, _)) => Some(code),
                Err(_) => None,
            }
        };

        match provider {
            "gemini" => {
                match status_code(
                    agent
                        .get("https://generativelanguage.googleapis.com/v1beta/models")
                        .set("x-goog-api-key", key)
                        .call(),
                ) {
                    Some(400 | 401 | 403) => {
                        return serde_json::json!({ "ok": false, "message": "Invalid API key" });
                    }
                    None => verified_msg = format!("{badge} saved"),
                    _ => {}
                }
            }
            "anthropic" => {
                match status_code(
                    agent
                        .get("https://api.anthropic.com/v1/models")
                        .set("x-api-key", key)
                        .set("anthropic-version", "2023-06-01")
                        .call(),
                ) {
                    Some(401 | 403) => {
                        return serde_json::json!({ "ok": false, "message": "Invalid API key" });
                    }
                    None => verified_msg = format!("{badge} saved"),
                    _ => {}
                }
            }
            "kimi" => {
                let c1 = status_code(
                    agent
                        .get("https://api.moonshot.ai/v1/models")
                        .set("Authorization", &format!("Bearer {key}"))
                        .call(),
                );
                if matches!(c1, Some(401 | 403)) {
                    let c2 = status_code(
                        agent
                            .get("https://api.moonshot.cn/v1/models")
                            .set("Authorization", &format!("Bearer {key}"))
                            .call(),
                    );
                    if matches!(c2, Some(401 | 403)) {
                        return serde_json::json!({ "ok": false, "message": "Invalid API key" });
                    }
                } else if c1.is_none() {
                    verified_msg = format!("{badge} saved");
                }
            }
            _ => {
                let custom_base = if custom_base_url.trim().is_empty() {
                    "https://openrouter.ai/api/v1"
                } else {
                    custom_base_url.trim().trim_end_matches('/')
                };
                let url = match provider {
                    "groq" => "https://api.groq.com/openai/v1/models".to_string(),
                    "openai" => "https://api.openai.com/v1/models".to_string(),
                    "xai" => "https://api.x.ai/v1/models".to_string(),
                    "nvidia" => "https://integrate.api.nvidia.com/v1/models".to_string(),
                    "custom" => format!("{custom_base}/models"),
                    _ => "https://api.groq.com/openai/v1/models".to_string(),
                };
                match status_code(
                    agent
                        .get(&url)
                        .set("Authorization", &format!("Bearer {key}"))
                        .call(),
                ) {
                    Some(401 | 403) => {
                        return serde_json::json!({ "ok": false, "message": "Invalid API key" });
                    }
                    None => verified_msg = format!("{badge} saved"),
                    _ => {}
                }
            }
        }

        self.config_mgr.modify(|cfg| {
            cfg.engine_mode = target_mode.to_string();
            cfg.cloud_provider = provider.to_string();
            cfg.set_api_key(provider, key);
            if !custom_base_url.trim().is_empty() {
                cfg.custom_base_url = custom_base_url.trim().to_string();
            }
            cfg.custom_model = custom_model.trim().to_string();
        });
        let _ = signal_named_event(&reload_event_name());
        serde_json::json!({ "ok": true, "message": verified_msg })
    }

    pub fn dispatch_rpc(&self, method: &str, params: &serde_json::Value) -> serde_json::Value {
        match method {
            "get_state" => self.get_state(),
            "save_state" => {
                let p = params.get(0).unwrap_or(params);
                serde_json::Value::Bool(self.save_state(p))
            }
            "get_offline_models" => {
                let cfg = self.config_mgr.load();
                serde_json::to_value(self.model_mgr.get_models_snapshot(&cfg.local_model_size))
                    .unwrap_or_default()
            }
            "download_offline_model" => {
                let id = params.get(0).and_then(|v| v.as_str()).unwrap_or("");
                self.model_mgr.start_download(id)
            }
            "delete_offline_model" => {
                let id = params.get(0).and_then(|v| v.as_str()).unwrap_or("");
                self.delete_offline_model(id)
            }
            "delete_all_offline_models" => self.delete_all_offline_models(),
            "verify_and_apply_key" => {
                let prov = params.get(0).and_then(|v| v.as_str()).unwrap_or("groq");
                let key = params.get(1).and_then(|v| v.as_str()).unwrap_or("");
                let base_url = params.get(2).and_then(|v| v.as_str()).unwrap_or("");
                let model = params.get(3).and_then(|v| v.as_str()).unwrap_or("");
                let preserve_live = params.get(4).and_then(|v| v.as_bool()).unwrap_or(false);
                self.verify_and_apply_key(prov, key, base_url, model, preserve_live)
            }
            "check_update_now" => match self.updater.check_and_download_sync(true) {
                Some(info) if info.installer_path.is_some() => serde_json::json!({
                    "status": "ready",
                    "version": info.version,
                    "tag_name": info.tag_name,
                    "installer_path": info.installer_path.unwrap().to_string_lossy().to_string()
                }),
                _ => serde_json::json!({ "status": self.updater.status() }),
            },
            "check_update_silent_if_standalone" => {
                if is_event_openable(&check_update_event_name()) {
                    serde_json::json!({ "status": "delegated" })
                } else {
                    match self.updater.check_and_download_sync(false) {
                        Some(info) if info.installer_path.is_some() => serde_json::json!({
                            "status": "ready",
                            "version": info.version,
                            "tag_name": info.tag_name,
                            "installer_path": info.installer_path.unwrap().to_string_lossy().to_string()
                        }),
                        _ => serde_json::json!({ "status": self.updater.status() }),
                    }
                }
            }
            "prompt_and_install_update" => {
                let tag = params.get(0).and_then(|v| v.as_str()).unwrap_or("");
                let path_str = params.get(1).and_then(|v| v.as_str()).unwrap_or("");
                let p = PathBuf::from(path_str);
                if !p.is_file() {
                    return serde_json::Value::Bool(false);
                }
                let info = UpdateInfo {
                    version: tag.trim_start_matches(&['v', 'V'][..]).to_string(),
                    tag_name: tag.to_string(),
                    download_url: String::new(),
                    expected_size: 0,
                    expected_sha256: String::new(),
                    installer_path: Some(p.clone()),
                    html_url: String::new(),
                    release_notes: String::new(),
                };
                if prompt_user_to_install(&info) {
                    let _ = signal_named_event(&shutdown_event_name());
                    let _ = launch_update_installer(&p);
                    serde_json::Value::Bool(true)
                } else {
                    serde_json::Value::Bool(false)
                }
            }
            "get_microphones" => {
                let list: Vec<serde_json::Value> = list_input_devices()
                    .into_iter()
                    .map(|(id, name)| match id {
                        Some(i) => serde_json::json!([i, name]),
                        None => serde_json::json!([serde_json::Value::Null, name]),
                    })
                    .collect();
                serde_json::Value::Array(list)
            }
            "read_clipboard" => {
                serde_json::Value::String(get_clipboard_text().unwrap_or_default())
            }
            "copy_text" => {
                let t = params.get(0).and_then(|v| v.as_str()).unwrap_or("");
                serde_json::Value::Bool(set_clipboard_text(t))
            }
            "clear_history" => {
                self.config_mgr.clear_history();
                let _ = signal_named_event(&reload_event_name());
                serde_json::Value::Bool(true)
            }
            "open_url" => {
                if let Some(url) = params.get(0).and_then(|v| v.as_str()) {
                    if url.starts_with("https://") || url.starts_with("http://") {
                        let w_op: Vec<u16> = "open\0".encode_utf16().collect();
                        let w_url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
                        unsafe {
                            ShellExecuteW(
                                null_mut(),
                                w_op.as_ptr(),
                                w_url.as_ptr(),
                                std::ptr::null(),
                                std::ptr::null(),
                                1,
                            );
                        }
                    }
                }
                serde_json::Value::Bool(true)
            }
            "set_startup" => {
                let en = params.get(0).and_then(|v| v.as_bool()).unwrap_or(false);
                serde_json::Value::Bool(set_startup_enabled(en))
            }
            _ => serde_json::Value::Null,
        }
    }
}

fn apply_win11_mica_and_icon(hwnd_isize: isize) {
    let hwnd = hwnd_isize as *mut c_void;
    if hwnd.is_null() {
        return;
    }
    unsafe {
        // DWMWA_USE_IMMERSIVE_DARK_MODE = 20
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, 20, &dark as *const i32 as *const c_void, 4);
        // DWMWA_WINDOW_CORNER_PREFERENCE = 33 -> DWMWCP_ROUND = 2
        let round: i32 = 2;
        let _ = DwmSetWindowAttribute(hwnd, 33, &round as *const i32 as *const c_void, 4);
        // DWMWA_SYSTEMBACKDROP_TYPE = 38 -> DWMSBT_MAINWINDOW (Mica) = 2
        let mica: i32 = 2;
        let _ = DwmSetWindowAttribute(hwnd, 38, &mica as *const i32 as *const c_void, 4);
        // DWMWA_CAPTION_COLOR = 35 -> #0B0E16 (COLORREF 0x00160E0B)
        let cap_col: u32 = 0x00160E0B;
        let _ = DwmSetWindowAttribute(hwnd, 35, &cap_col as *const u32 as *const c_void, 4);

        let ico = asset_ico_path();
        if ico.is_file() {
            let wide: Vec<u16> = ico
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let hbig = LoadImageW(null_mut(), wide.as_ptr(), 1, 32, 32, 0x0010);
            let hsm = LoadImageW(null_mut(), wide.as_ptr(), 1, 16, 16, 0x0010);
            if !hbig.is_null() {
                SendMessageW(hwnd, 0x0080, 1, hbig as isize);
            }
            if !hsm.is_null() {
                SendMessageW(hwnd, 0x0080, 0, hsm as isize);
            }
        }
    }
}

enum UiUserEvent {
    IpcReply { id: u64, json_result: String },
    FocusWindow,
    Shutdown,
}

pub const IPC_BRIDGE_JS: &str = r#"
(function() {
  let _seq = 1;
  const _pending = new Map();
  window.__wfResolve = function(id, value) {
    const entry = _pending.get(id);
    if (entry) {
      _pending.delete(id);
      entry.resolve(value);
    }
  };
  function callRpc(method, args) {
    return new Promise((resolve, reject) => {
      const id = _seq++;
      _pending.set(id, { resolve, reject });
      window.ipc.postMessage(JSON.stringify({ id, method, params: args }));
    });
  }
  const apiProxy = new Proxy({}, {
    get(_, prop) {
      return (...args) => callRpc(String(prop), args);
    }
  });
  window.pywebview = { api: apiProxy };
  window.addEventListener("DOMContentLoaded", () => {
    window.dispatchEvent(new CustomEvent("pywebviewready"));
  });
})();
"#;

pub const MINIMALIST_HTML: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<title>WinFlow</title>
<style>
  :root {
    --bg: rgba(9, 11, 17, 0.88);
    --bg-top: rgba(16, 20, 31, 0.84);
    --surface: rgba(20, 24, 36, 0.86);
    --surface-top: rgba(27, 32, 47, 0.90);
    --well: rgba(8, 10, 16, 0.88);
    --border: rgba(255, 255, 255, 0.088);
    --border-strong: rgba(255, 255, 255, 0.175);
    --bevel: rgba(255, 255, 255, 0.10);
    --text: #f5f7fc;
    --text-secondary: #9aa3bc;
    --text-muted: #67718a;
    --accent-fg: #080a10;
    --blue: #5b8eff;
    --blue-lip: #2952c2;
    --green: #34d399;
    --red: #fb7185;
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
      radial-gradient(560px circle at 16% -12%, rgba(92, 142, 255, 0.14), transparent 56%),
      radial-gradient(460px circle at 90% 2%, rgba(168, 85, 247, 0.09), transparent 52%),
      linear-gradient(180deg, var(--bg-top) 0%, var(--bg) 56%);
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

  .header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 14px 20px 12px;
    flex-shrink: 0;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .orb-emblem {
    width: 30px;
    height: 30px;
    border-radius: 50%;
    position: relative;
    display: flex;
    align-items: center;
    justify-content: center;
    box-shadow:
      0 0 14px rgba(139, 92, 246, 0.34),
      0 4px 10px rgba(0, 0, 0, 0.45);
    transition: transform 200ms var(--ease-out);
  }
  .orb-emblem canvas {
    width: 30px;
    height: 30px;
    display: block;
    border-radius: 50%;
  }

  .brand-title {
    font-size: 15px;
    font-weight: 700;
    letter-spacing: -0.022em;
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
    background: linear-gradient(180deg, rgba(24, 29, 42, 0.92) 0%, rgba(16, 19, 28, 0.92) 100%);
    border: 1px solid rgba(255, 255, 255, 0.095);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.08),
      0 2px 6px rgba(0, 0, 0, 0.35);
    color: var(--text-secondary);
  }

  .status-dot {
    width: 6.5px;
    height: 6.5px;
    border-radius: 50%;
    background: var(--green);
    box-shadow: 0 0 8px rgba(52, 211, 153, 0.75);
  }
  .status-dot.cloud {
    background: var(--blue);
    box-shadow: 0 0 8px rgba(91, 142, 255, 0.78);
  }
  .status-dot.live {
    background: #38bdf8;
    box-shadow: 0 0 9px rgba(56, 189, 248, 0.88);
  }

  .icon-btn {
    height: 30px;
    padding: 0 11px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.098);
    background: linear-gradient(180deg, #212737 0%, #161a25 100%);
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 11.5px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.115),
      0 2px 0 #090b11,
      0 5px 12px rgba(0, 0, 0, 0.34);
    transition: transform 130ms var(--ease-out), box-shadow 130ms var(--ease-out), color 130ms ease, border-color 130ms ease;
  }
  .icon-btn:active {
    transform: translateY(1px) scale(0.97);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.38), 0 0.5px 0 #090b11;
  }
  .icon-btn:disabled {
    opacity: 0.45;
    cursor: default;
    transform: none;
  }

  .btn-danger-3d {
    color: #fda4af;
    border-color: rgba(251, 113, 133, 0.25);
    background: linear-gradient(180deg, rgba(127, 29, 48, 0.48) 0%, rgba(69, 17, 28, 0.58) 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 190, 200, 0.16),
      0 2px 0 rgba(48, 10, 19, 0.9),
      0 5px 12px rgba(0, 0, 0, 0.34);
  }

  .btn-accent-3d {
    color: #ffffff;
    border-color: rgba(125, 165, 255, 0.50);
    background: linear-gradient(180deg, #5d90ff 0%, #3766e3 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.32),
      0 2px 0 var(--blue-lip),
      0 6px 14px rgba(59, 104, 242, 0.32);
  }

  .btn-active-3d {
    color: #6ee7b7;
    border-color: rgba(52, 211, 153, 0.45);
    background: linear-gradient(180deg, rgba(20, 83, 62, 0.68) 0%, rgba(12, 52, 39, 0.78) 100%);
    box-shadow:
      inset 0 1px 0 rgba(167, 243, 208, 0.22),
      0 2px 0 #092c21,
      0 5px 12px rgba(16, 185, 129, 0.18);
  }

  .nav-wrap {
    padding: 0 20px 12px;
    flex-shrink: 0;
  }

  .segmented-nav {
    position: relative;
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.068);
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
    background: linear-gradient(180deg, #283044 0%, #1a1f2d 100%);
    border: 1px solid rgba(255, 255, 255, 0.135);
    border-radius: 7.5px;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.17),
      0 2px 0 #0b0d14,
      0 5px 12px rgba(0, 0, 0, 0.45);
    transition: transform 185ms var(--ease-out);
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
  .nav-tab:active { transform: scale(0.97); }
  .nav-tab.active {
    color: var(--text);
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.45);
  }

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
    animation: paneEnter 145ms var(--ease-out);
  }
  .pane.active { display: flex; }

  @keyframes paneEnter {
    from { opacity: 0; transform: translateY(4px) scale(0.99); }
    to { opacity: 1; transform: translateY(0) scale(1); }
  }

  .card {
    position: relative;
    overflow: hidden;
    background:
      radial-gradient(280px circle at var(--mx, 50%) var(--my, 0%), rgba(120, 160, 255, 0.075), transparent 65%),
      linear-gradient(180deg, var(--surface-top) 0%, var(--surface) 100%);
    border: 1px solid var(--border);
    border-radius: 13px;
    padding: 12px 14px;
    box-shadow:
      inset 0 1px 0 var(--bevel),
      inset 0 -1px 0 rgba(0, 0, 0, 0.35),
      0 3px 0 rgba(5, 6, 10, 0.72),
      0 10px 26px rgba(0, 0, 0, 0.38);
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
    color: #82a9ff;
    font-family: inherit;
    font-size: 11.5px;
    font-weight: 600;
    cursor: pointer;
    padding: 2px 5px;
    border-radius: 5px;
    transition: opacity 120ms ease, transform 110ms var(--ease-out);
  }
  .text-link:active { transform: scale(0.97); }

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
    box-shadow: 0 0 7px rgba(56, 189, 248, 0.85);
    flex-shrink: 0;
  }

  .mode-btn {
    height: 38px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.088);
    background: linear-gradient(180deg, #1d2230 0%, #131722 100%);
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
      inset 0 1px 0 rgba(255, 255, 255, 0.095),
      0 3px 0 #080a10,
      0 6px 12px rgba(0, 0, 0, 0.34);
    transition: transform 120ms var(--ease-out), box-shadow 120ms var(--ease-out), border-color 140ms ease, color 140ms ease;
  }
  .mode-btn:active {
    transform: translateY(1.5px) scale(0.975);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.4), 0 1px 0 #080a10;
  }
  .mode-btn.selected {
    color: #ffffff;
    background: linear-gradient(180deg, rgba(90, 141, 255, 0.35) 0%, rgba(45, 86, 198, 0.29) 100%);
    border-color: rgba(114, 160, 255, 0.68);
    box-shadow:
      inset 0 1px 0 rgba(205, 224, 255, 0.32),
      0 3px 0 rgba(24, 46, 108, 0.95),
      0 8px 20px rgba(72, 120, 255, 0.24);
  }
  .mode-btn.selected.live-sel {
    color: #e0f2fe;
    background: linear-gradient(180deg, rgba(56, 189, 248, 0.35) 0%, rgba(14, 116, 174, 0.31) 100%);
    border-color: rgba(82, 200, 255, 0.74);
    box-shadow:
      inset 0 1px 0 rgba(205, 242, 255, 0.34),
      0 3px 0 #0c4a6e,
      0 8px 20px rgba(56, 189, 248, 0.25);
  }
  .mode-btn.selected.local-sel {
    color: #ecfdf5;
    background: linear-gradient(180deg, rgba(52, 211, 153, 0.31) 0%, rgba(20, 118, 84, 0.29) 100%);
    border-color: rgba(52, 211, 153, 0.64);
    box-shadow:
      inset 0 1px 0 rgba(190, 250, 226, 0.28),
      0 3px 0 rgba(10, 62, 44, 0.95),
      0 8px 20px rgba(52, 211, 153, 0.20);
  }

  .pill-group {
    display: inline-flex;
    background: var(--well);
    border: 1px solid rgba(255, 255, 255, 0.068);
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
    transition: transform 115ms var(--ease-out), background-color 130ms ease, color 130ms ease, box-shadow 130ms ease;
  }
  .pill-opt:active { transform: scale(0.965); }
  .pill-opt.active {
    background: linear-gradient(180deg, #2d3448 0%, #1d2230 100%);
    border-color: rgba(255, 255, 255, 0.145);
    color: var(--text);
    font-weight: 600;
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.16),
      0 2px 0 #090b11,
      0 3px 8px rgba(0, 0, 0, 0.36);
  }

  .provider-grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 7px;
  }

  .prov-chip {
    height: 32px;
    padding: 0 8px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.088);
    background: linear-gradient(180deg, #1c212e 0%, #131721 100%);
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
      inset 0 1px 0 rgba(255, 255, 255, 0.088),
      0 2.5px 0 #080a10,
      0 4px 10px rgba(0, 0, 0, 0.32);
    transition: transform 115ms var(--ease-out), box-shadow 115ms var(--ease-out), border-color 130ms ease, color 130ms ease;
  }
  .prov-chip:active {
    transform: translateY(1.2px) scale(0.97);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.42), 0 0.5px 0 #080a10;
  }
  .prov-chip.active {
    background: linear-gradient(180deg, rgba(90, 141, 255, 0.31) 0%, rgba(44, 82, 186, 0.26) 100%);
    border-color: rgba(114, 160, 255, 0.68);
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
    box-shadow: 0 0 6px rgba(52, 211, 153, 0.80);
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
    border: 1px solid rgba(255, 255, 255, 0.085);
    border-radius: 9px;
    padding: 0 5px 0 11px;
    height: 36px;
    box-shadow:
      inset 0 2px 5px rgba(0, 0, 0, 0.62),
      0 1px 0 rgba(255, 255, 255, 0.045);
    transition: border-color 140ms ease, box-shadow 140ms ease;
  }
  .input-box:focus-within {
    border-color: rgba(96, 148, 255, 0.75);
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
    background: linear-gradient(180deg, #262c3d 0%, #1a1e2a 100%);
    border: 1px solid rgba(255, 255, 255, 0.095);
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 11px;
    font-weight: 600;
    height: 24px;
    padding: 0 8.5px;
    border-radius: 6px;
    cursor: pointer;
    margin-left: 4px;
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.12), 0 1.5px 0 #080a10;
    transition: transform 110ms var(--ease-out), color 120ms ease;
  }
  .mini-btn:active { transform: translateY(1px) scale(0.96); }

  .btn-primary {
    height: 36px;
    padding: 0 16px;
    border-radius: 9px;
    border: 1px solid rgba(255, 255, 255, 0.68);
    background: linear-gradient(180deg, #ffffff 0%, #dfe6f4 100%);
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
    transition: transform 115ms var(--ease-out), box-shadow 115ms var(--ease-out);
  }
  .btn-primary:active {
    transform: translateY(1.5px) scale(0.97);
    box-shadow: inset 0 1px 2px rgba(0, 0, 0, 0.14), 0 1px 0 #9aa6be;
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
    transition: background-color 160ms ease, border-color 160ms ease, box-shadow 160ms ease, transform 110ms var(--ease-out);
  }
  .switch:active { transform: scale(0.96); }
  .switch.on {
    background: linear-gradient(180deg, #4b82ff 0%, #3160db 100%);
    border-color: rgba(135, 175, 255, 0.68);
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
    box-shadow: 0 2px 4px rgba(0, 0, 0, 0.50), inset 0 1px 0 #ffffff;
    transition: transform 160ms var(--ease-out);
  }
  .switch.on::after { transform: translateX(17px); }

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
  select.clean-select:focus { border-color: rgba(96, 148, 255, 0.68); }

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
    border: 1px solid rgba(255, 255, 255, 0.085);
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
      radial-gradient(240px circle at var(--mx, 50%) var(--my, 0%), rgba(120, 160, 255, 0.065), transparent 65%),
      linear-gradient(180deg, var(--surface-top) 0%, var(--surface) 100%);
    border: 1px solid var(--border);
    box-shadow:
      inset 0 1px 0 var(--bevel),
      0 3px 0 rgba(5, 6, 10, 0.72),
      0 8px 20px rgba(0, 0, 0, 0.36);
  }
  .model-row.is-active { border-color: rgba(52, 211, 153, 0.44); }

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
    box-shadow: 0 0 9px rgba(52, 211, 153, 0.75);
  }
  .model-orb.busy {
    background: var(--blue);
    box-shadow: 0 0 10px rgba(90, 141, 255, 0.85);
    animation: orbPulse 1.1s ease-in-out infinite;
  }
  @keyframes orbPulse {
    0%, 100% { transform: scale(1); opacity: 1; }
    50% { transform: scale(1.25); opacity: 0.75; }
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
    border: 1px solid rgba(255, 255, 255, 0.075);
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

  .footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 11px 20px 14px;
    border-top: 1px solid rgba(255, 255, 255, 0.075);
    background: linear-gradient(180deg, rgba(11, 13, 20, 0.88) 0%, rgba(7, 9, 14, 0.96) 100%);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.035);
    flex-shrink: 0;
  }

  .kbd-hint {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: 11.5px;
    color: var(--text-muted);
  }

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

  @media (hover: hover) and (pointer: fine) {
    .orb-emblem:hover { transform: scale(1.06); }
    .icon-btn:hover { color: var(--text); border-color: var(--border-strong); transform: translateY(-1px); }
    .btn-danger-3d:hover { color: #ffe4e6; border-color: rgba(251, 113, 133, 0.50); }
    .btn-accent-3d:hover { color: #ffffff; border-color: rgba(165, 195, 255, 0.75); }
    .nav-tab:hover { color: var(--text); }
    .text-link:hover { opacity: 0.88; text-decoration: underline; }
    .mode-btn:hover { color: var(--text); border-color: var(--border-strong); transform: translateY(-1px); }
    .pill-opt:hover { color: var(--text); }
    .prov-chip:hover { color: var(--text); border-color: var(--border-strong); transform: translateY(-1px); }
    .mini-btn:hover { color: var(--text); }
    .btn-primary:hover { transform: translateY(-1px); }
  }

  @media (prefers-reduced-motion: reduce) {
    .pane { animation: none; }
    .nav-pill-bg, .switch::after { transition-duration: 0ms; }
  }
</style>
</head>
<body>
<div class="app">
  <header class="header">
    <div class="brand">
      <div class="orb-emblem">
        <canvas id="miniGlassOrb" width="60" height="60"></canvas>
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

    <section class="pane" id="pane-1">
      <div class="card">
        <div class="row" style="padding:0">
          <div style="display:flex;align-items:center;gap:9px">
            <span class="row-title">Storage</span>
            <span class="storage-pill" id="modelsTotalBadge">0 MB used</span>
          </div>
          <button class="icon-btn btn-danger-3d" id="btnDeleteAllModels" style="display:none" onclick="deleteAllModels()">Delete All</button>
        </div>
      </div>
      <div id="modelsList" style="display:flex;flex-direction:column;gap:9px"></div>
    </section>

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

    <section class="pane" id="pane-3">
      <div id="historyContainer" style="display:flex;flex-direction:column;gap:8px"></div>
    </section>
  </main>

  <footer class="footer">
    <div class="kbd-hint">
      <kbd>Alt</kbd> + <kbd>X</kbd>
      <span style="opacity:0.35;margin:0 2px">•</span>
      <span id="appVerLabel">v2.0.0</span>
      <button class="text-link" id="btnCheckUpdate" style="margin-left:3px" onclick="handleUpdateClick()">Check Update</button>
    </div>
    <button class="btn-primary" id="btnSaveAll" style="height:33px;padding:0 17px" onclick="saveAllSettings(true)">Save</button>
  </footer>
</div>

<script>
  // Cohesive miniature 3D Liquid-Glass Siri Orb header emblem
  (function initMiniOrb() {
    const cvs = document.getElementById("miniGlassOrb");
    if (!cvs) return;
    const ctx = cvs.getContext("2d");
    let phi = 0;
    function drawOrb() {
      ctx.clearRect(0, 0, 60, 60);
      ctx.save();
      ctx.beginPath();
      ctx.arc(30, 30, 28, 0, Math.PI * 2);
      ctx.clip();

      const core = ctx.createRadialGradient(28, 28, 4, 30, 30, 28);
      core.addColorStop(0, "#0d0b1e");
      core.addColorStop(0.65, "#191338");
      core.addColorStop(1, "#312468");
      ctx.fillStyle = core;
      ctx.fillRect(0, 0, 60, 60);

      ctx.globalCompositeOperation = "screen";
      const lobes = [
        { r: 19, a: phi, col: "rgba(56, 214, 255, 0.85)" },
        { r: 18, a: -phi * 1.1 + 2.1, col: "rgba(168, 85, 247, 0.85)" },
        { r: 17, a: phi * 0.9 + 4.2, col: "rgba(244, 96, 194, 0.88)" }
      ];
      for (const l of lobes) {
        const lx = 30 + Math.cos(l.a) * 11;
        const ly = 30 + Math.sin(l.a) * 11;
        const g = ctx.createRadialGradient(lx, ly, 1, lx, ly, l.r);
        g.addColorStop(0, l.col);
        g.addColorStop(1, "rgba(0,0,0,0)");
        ctx.fillStyle = g;
        ctx.fillRect(0, 0, 60, 60);
      }

      const spec = ctx.createRadialGradient(20, 18, 1, 22, 20, 16);
      spec.addColorStop(0, "rgba(255,255,255,0.72)");
      spec.addColorStop(0.4, "rgba(255,255,255,0.12)");
      spec.addColorStop(1, "rgba(255,255,255,0)");
      ctx.fillStyle = spec;
      ctx.fillRect(0, 0, 60, 60);

      ctx.globalCompositeOperation = "source-over";
      ctx.strokeStyle = "rgba(216, 236, 255, 0.55)";
      ctx.lineWidth = 2.2;
      ctx.beginPath();
      ctx.arc(30, 30, 27, 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();

      phi += 0.035;
      requestAnimationFrame(drawOrb);
    }
    drawOrb();
  })();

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
    version: "2.0.0",
    ready_update: null,
    models_info: null,
    history: []
  };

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

    document.getElementById("swFillers").classList.toggle("on", !!state.remove_fillers);
    document.getElementById("swSmartFmt").classList.toggle("on", !!state.smart_formatting);
    document.getElementById("swClipboard").classList.toggle("on", !!state.restore_clipboard);
    document.getElementById("swCues").classList.toggle("on", !!state.sound_cues);
    document.getElementById("swStartup").classList.toggle("on", !!state.startup);
    document.getElementById("swAutoUpdate").classList.toggle("on", state.auto_check_updates !== false);

    document.getElementById("appVerLabel").textContent = `v${state.version || "2.0.0"}`;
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
    await window.pywebview.api.download_offline_model(modelId);
    await refreshModels();
  }

  async function deleteModel(modelId, btn) {
    uiTone("delete");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "…";
    }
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
      await window.pywebview.api.clear_history();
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

  function toggleBool(key) {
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

  function populateMicOptions(mics) {
    const sel = document.getElementById("micSelect");
    sel.innerHTML = "";
    let matched = false;
    (mics || []).forEach(([id, name]) => {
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
  }

  async function refreshMicrophones() {
    try {
      const mics = await window.pywebview.api.get_microphones();
      populateMicOptions(mics);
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

    await window.pywebview.api.save_state(state);
    renderUI();

    if (explicitClick) {
      uiTone("apply");
      const btn = document.getElementById("btnSaveAll");
      btn.textContent = "Saved";
      setTimeout(() => { btn.textContent = "Save"; }, 1000);
    }
  }

  function hydrateInitial(initial, initialMics) {
    Object.assign(state, initial || {});
    if (!state.api_keys) state.api_keys = {};
    syncKeyInputFromProvider();
    if (Array.isArray(initialMics)) {
      populateMicOptions(initialMics);
    }
    renderUI();
    if (initial && typeof initial.initial_tab === "number" && initial.initial_tab > 0) {
      const ind = document.getElementById("navIndicator");
      ind.style.transition = "none";
      switchTab(initial.initial_tab, true);
      void ind.offsetWidth;
      ind.style.transition = "";
    }
    if (getProviderKey(state.cloud_provider) && state.engine_mode === "cloud") {
      setFeedback("Active", "ok");
    } else {
      setFeedback("");
    }
  }

  if (window.__WF_INITIAL_STATE) {
    hydrateInitial(window.__WF_INITIAL_STATE, window.__WF_INITIAL_MICS);
  }

  window.addEventListener("pywebviewready", async () => {
    if (!window.__WF_INITIAL_STATE) {
      const initial = await window.pywebview.api.get_state();
      hydrateInitial(initial, null);
      await refreshMicrophones();
      await refreshModels();
    }
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        if (window.ipc && window.ipc.postMessage) {
          window.ipc.postMessage(JSON.stringify({ id: 0, method: "__reveal_window", params: [] }));
        }
      });
    });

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
"##;

pub fn run_standalone_settings_window(
    initial_tab: usize,
    cfg_path: PathBuf,
    custom_models_dir: Option<PathBuf>,
    auto_close_ms: Option<u64>,
) -> i32 {
    let _mutex = match try_acquire_mutex(&settings_mutex_name()) {
        Some(m) => m,
        None => {
            let _ = signal_named_event(&focus_settings_event_name());
            return 0;
        }
    };

    let focus_ev = create_named_event(&focus_settings_event_name(), false);
    let shutdown_ev = create_named_event(&shutdown_event_name(), true);

    let cm = ConfigManager::new(cfg_path);
    let m_dir = custom_models_dir.unwrap_or_else(models_dir);
    let api = SettingsJsApi::new(cm, initial_tab, m_dir);

    let event_loop = EventLoopBuilder::<UiUserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = match WindowBuilder::new()
        .with_title("WinFlow")
        .with_inner_size(LogicalSize::new(520.0, 684.0))
        .with_min_inner_size(LogicalSize::new(470.0, 500.0))
        .with_transparent(true)
        .with_visible(false)
        .build(&event_loop)
    {
        Ok(w) => w,
        Err(e) => {
            crate::log_info(&format!("Failed creating Settings window: {e}"));
            return 1;
        }
    };

    let hwnd_isize = window.hwnd();
    apply_win11_mica_and_icon(hwnd_isize);

    let wv2_data_dir = crate::config::data_root().join("webview2");
    let _ = fs::create_dir_all(&wv2_data_dir);
    let mut web_context = wry::WebContext::new(Some(wv2_data_dir));

    let init_state_json =
        serde_json::to_string(&api.get_state()).unwrap_or_else(|_| "{}".to_string());
    let init_mics_json = serde_json::to_string(&api.dispatch_rpc(
        "get_microphones",
        &serde_json::Value::Null,
    ))
    .unwrap_or_else(|_| "[]".to_string());
    let init_script = format!(
        "window.__WF_INITIAL_STATE = {init_state_json};\nwindow.__WF_INITIAL_MICS = {init_mics_json};\n{IPC_BRIDGE_JS}"
    );
    let full_html = MINIMALIST_HTML.replacen(
        "<script>",
        &format!("<script>\n{init_script}\n"),
        1,
    );

    let proxy_ipc = proxy.clone();
    let api_ipc = api.clone();
    let webview = match WebViewBuilder::with_web_context(&mut web_context)
        .with_transparent(true)
        .with_html(&full_html)
        .with_ipc_handler(move |req| {
            let body = req.body().clone();
            let api_c = api_ipc.clone();
            let prx = proxy_ipc.clone();
            thread::spawn(move || {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
                    let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
                    let method = v.get("method").and_then(|x| x.as_str()).unwrap_or("");
                    if method == "__reveal_window" {
                        let _ = prx.send_event(UiUserEvent::FocusWindow);
                        return;
                    }
                    let params = v
                        .get("params")
                        .cloned()
                        .unwrap_or(serde_json::Value::Array(Vec::new()));
                    let out = api_c.dispatch_rpc(method, &params);
                    let json_result = serde_json::to_string(&out).unwrap_or_else(|_| "null".to_string());
                    let _ = prx.send_event(UiUserEvent::IpcReply { id, json_result });
                }
            });
        })
        .build(&window)
    {
        Ok(wv) => wv,
        Err(e) => {
            crate::log_info(&format!("Failed creating WebView2 instance: {e}"));
            return 1;
        }
    };

    // Fallback reveal timer so window never remains hidden even on slow cold WebView2 boot
    let proxy_reveal = proxy.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(850));
        let _ = proxy_reveal.send_event(UiUserEvent::FocusWindow);
    });

    let alive = Arc::new(AtomicBool::new(true));
    let alive_w = alive.clone();
    let proxy_w = proxy.clone();
    thread::spawn(move || {
        while alive_w.load(Ordering::Relaxed) {
            if let Some(ref sev) = shutdown_ev {
                if wait_event(sev, 0) {
                    let _ = proxy_w.send_event(UiUserEvent::Shutdown);
                    break;
                }
            }
            if let Some(ref fev) = focus_ev {
                if wait_event(fev, 250) {
                    let _ = proxy_w.send_event(UiUserEvent::FocusWindow);
                }
            } else {
                thread::sleep(Duration::from_millis(250));
            }
        }
    });

    if let Some(ms) = auto_close_ms {
        let proxy_close = proxy.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(ms));
            let _ = proxy_close.send_event(UiUserEvent::Shutdown);
        });
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                alive.store(false, Ordering::SeqCst);
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UiUserEvent::IpcReply { id, json_result }) => {
                let js = format!("window.__wfResolve({id}, {json_result});");
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UiUserEvent::FocusWindow) => {
                window.set_minimized(false);
                window.set_visible(true);
                window.set_focus();
                unsafe {
                    ShowWindow(hwnd_isize as *mut c_void, 9); // SW_RESTORE
                    SetForegroundWindow(hwnd_isize as *mut c_void);
                }
            }
            Event::UserEvent(UiUserEvent::Shutdown) => {
                alive.store(false, Ordering::SeqCst);
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

pub fn parse_settings_cli_and_run(args: &[String]) -> Option<i32> {
    if !args.iter().any(|a| a == "--settings") {
        return None;
    }
    let mut tab: usize = 0;
    let mut cfg_p = crate::config::config_path();
    let mut models_p: Option<PathBuf> = None;
    let mut auto_close: Option<u64> = None;

    for a in args {
        if let Some(rest) = a.strip_prefix("--tab=") {
            tab = rest.parse::<usize>().unwrap_or(0).min(3);
        } else if let Some(rest) = a.strip_prefix("--config=") {
            cfg_p = PathBuf::from(rest);
        } else if let Some(rest) = a.strip_prefix("--models-dir=") {
            models_p = Some(PathBuf::from(rest));
        } else if let Some(rest) = a.strip_prefix("--auto-close-ms=") {
            auto_close = rest.parse::<u64>().ok();
        }
    }
    Some(run_standalone_settings_window(tab, cfg_p, models_p, auto_close))
}
