use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

pub const APP_VERSION: &str = "2.0.0";
pub const RUN_REG_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
pub const RUN_REG_NAME: &str = "WinFlow";

static SHARED_TLS: once_cell::sync::Lazy<Arc<native_tls::TlsConnector>> =
    once_cell::sync::Lazy::new(|| {
        Arc::new(
            native_tls::TlsConnector::new()
                .expect("Failed to initialize Windows Schannel TLS connector"),
        )
    });

pub fn https_agent_builder() -> ureq::AgentBuilder {
    ureq::AgentBuilder::new().tls_connector(SHARED_TLS.clone())
}

#[derive(Clone, Debug)]
pub struct ProviderSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub badge: &'static str,
    pub portal_url: &'static str,
}

pub const SUPPORTED_PROVIDERS: &[ProviderSpec] = &[
    ProviderSpec { id: "groq", label: "Groq", badge: "Groq", portal_url: "https://console.groq.com/keys" },
    ProviderSpec { id: "gemini", label: "Gemini", badge: "Gemini", portal_url: "https://aistudio.google.com/apikey" },
    ProviderSpec { id: "openai", label: "GPT", badge: "GPT", portal_url: "https://platform.openai.com/api-keys" },
    ProviderSpec { id: "anthropic", label: "Claude", badge: "Claude", portal_url: "https://console.anthropic.com/settings/keys" },
    ProviderSpec { id: "xai", label: "Grok", badge: "Grok", portal_url: "https://console.x.ai/" },
    ProviderSpec { id: "nvidia", label: "NVIDIA", badge: "NVIDIA", portal_url: "https://build.nvidia.com/explore/discover" },
    ProviderSpec { id: "kimi", label: "Kimi", badge: "Kimi", portal_url: "https://platform.moonshot.ai/console/api-keys" },
    ProviderSpec { id: "custom", label: "Custom", badge: "Custom", portal_url: "https://openrouter.ai/keys" },
];

pub fn provider_spec(id: &str) -> &'static ProviderSpec {
    SUPPORTED_PROVIDERS
        .iter()
        .find(|p| p.id == id)
        .unwrap_or(&SUPPORTED_PROVIDERS[0])
}

pub fn data_root() -> PathBuf {
    if let Ok(custom) = env::var("WINFLOW_DATA_DIR") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    let local = env::var("LOCALAPPDATA").unwrap_or_else(|_| {
        env::var("USERPROFILE")
            .map(|p| format!("{p}\\AppData\\Local"))
            .unwrap_or_else(|_| ".".to_string())
    });
    PathBuf::from(local).join("WinFlow")
}

pub fn config_path() -> PathBuf {
    data_root().join("config.json")
}

pub fn models_dir() -> PathBuf {
    data_root().join("models")
}

pub fn updates_dir() -> PathBuf {
    data_root().join("updates")
}

pub fn log_path() -> PathBuf {
    data_root().join("winflow.log")
}

pub fn asset_ico_path() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p1 = dir.join("assets").join("winflow.ico");
            if p1.exists() {
                return p1;
            }
            if let Some(parent) = dir.parent() {
                let p2 = parent.join("assets").join("winflow.ico");
                if p2.exists() {
                    return p2;
                }
            }
        }
    }
    PathBuf::from("assets").join("winflow.ico")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    #[serde(default)]
    pub timestamp: String,
    #[serde(default, alias = "raw_text")]
    pub raw: String,
    #[serde(default, alias = "final_text", alias = "text")]
    pub cleaned: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub latency_ms: u64,
}

fn default_engine_mode() -> String { "local".to_string() }
fn default_cloud_provider() -> String { "groq".to_string() }
fn default_custom_base_url() -> String { "https://openrouter.ai/api/v1".to_string() }
fn default_local_model_size() -> String { "base".to_string() }
fn default_local_device() -> String { "auto".to_string() }
fn default_language() -> String { "en".to_string() }
fn default_hotkey_mode() -> String { "hybrid".to_string() }
fn default_hold_threshold_ms() -> u64 { 350 }
fn default_true() -> bool { true }
fn default_style_mode() -> String { "clean".to_string() }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_engine_mode")]
    pub engine_mode: String,
    #[serde(default = "default_cloud_provider")]
    pub cloud_provider: String,

    #[serde(default)]
    pub groq_api_key: String,
    #[serde(default)]
    pub gemini_api_key: String,

    #[serde(default)]
    pub api_keys: HashMap<String, String>,
    #[serde(default = "default_custom_base_url")]
    pub custom_base_url: String,
    #[serde(default)]
    pub custom_model: String,

    #[serde(default = "default_local_model_size")]
    pub local_model_size: String,
    #[serde(default = "default_local_device")]
    pub local_device: String,
    #[serde(default = "default_language")]
    pub language: String,

    #[serde(default = "default_hotkey_mode")]
    pub hotkey_mode: String,
    #[serde(default = "default_hold_threshold_ms")]
    pub hold_threshold_ms: u64,

    #[serde(default = "default_true")]
    pub remove_fillers: bool,
    #[serde(default = "default_true")]
    pub smart_formatting: bool,
    #[serde(default = "default_style_mode")]
    pub style_mode: String,
    #[serde(default)]
    pub custom_dictionary: String,

    #[serde(default = "default_true")]
    pub restore_clipboard: bool,
    #[serde(default = "default_true")]
    pub sound_cues: bool,
    #[serde(default = "default_true")]
    pub ui_sounds: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub input_device: Option<i32>,
    #[serde(default)]
    pub input_device_name: String,
    #[serde(default)]
    pub history: Vec<HistoryEntry>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            engine_mode: default_engine_mode(),
            cloud_provider: default_cloud_provider(),
            groq_api_key: String::new(),
            gemini_api_key: String::new(),
            api_keys: HashMap::new(),
            custom_base_url: default_custom_base_url(),
            custom_model: String::new(),
            local_model_size: default_local_model_size(),
            local_device: default_local_device(),
            language: default_language(),
            hotkey_mode: default_hotkey_mode(),
            hold_threshold_ms: default_hold_threshold_ms(),
            remove_fillers: true,
            smart_formatting: true,
            style_mode: default_style_mode(),
            custom_dictionary: String::new(),
            restore_clipboard: true,
            sound_cues: true,
            ui_sounds: true,
            auto_check_updates: true,
            input_device: None,
            input_device_name: String::new(),
            history: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn sync_keys(&mut self) {
        if !self.groq_api_key.trim().is_empty()
            && self.api_keys.get("groq").map(|s| s.trim().is_empty()).unwrap_or(true)
        {
            self.api_keys.insert("groq".to_string(), self.groq_api_key.trim().to_string());
        }
        if !self.gemini_api_key.trim().is_empty()
            && self.api_keys.get("gemini").map(|s| s.trim().is_empty()).unwrap_or(true)
        {
            self.api_keys.insert("gemini".to_string(), self.gemini_api_key.trim().to_string());
        }
        if let Some(gk) = self.api_keys.get("groq") {
            self.groq_api_key = gk.trim().to_string();
        }
        if let Some(mk) = self.api_keys.get("gemini") {
            self.gemini_api_key = mk.trim().to_string();
        }
    }

    pub fn get_api_key(&self, provider: Option<&str>) -> String {
        let prov = provider.unwrap_or(&self.cloud_provider);
        if let Some(v) = self.api_keys.get(prov) {
            let t = v.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
        if prov == "groq" {
            return self.groq_api_key.trim().to_string();
        }
        if prov == "gemini" {
            return self.gemini_api_key.trim().to_string();
        }
        String::new()
    }

    pub fn set_api_key(&mut self, provider: &str, key: &str) {
        let clean = key.trim().to_string();
        self.api_keys.insert(provider.to_string(), clean.clone());
        if provider == "groq" {
            self.groq_api_key = clean;
        } else if provider == "gemini" {
            self.gemini_api_key = clean;
        }
    }
}

#[derive(Clone)]
pub struct ConfigManager {
    path: PathBuf,
    inner: Arc<RwLock<AppConfig>>,
}

impl ConfigManager {
    pub fn new(path: PathBuf) -> Self {
        let mgr = Self {
            path,
            inner: Arc::new(RwLock::new(AppConfig::default())),
        };
        mgr.load();
        mgr
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self) -> AppConfig {
        self.inner.read().unwrap().clone()
    }

    pub fn load(&self) -> AppConfig {
        let mut cfg = if self.path.exists() {
            match fs::read_to_string(&self.path) {
                Ok(raw) => serde_json::from_str::<AppConfig>(&raw).unwrap_or_default(),
                Err(_) => AppConfig::default(),
            }
        } else {
            let mut c = AppConfig::default();
            let env_pairs = [
                ("groq", env::var("GROQ_API_KEY").unwrap_or_default()),
                (
                    "gemini",
                    env::var("GEMINI_API_KEY")
                        .or_else(|_| env::var("GOOGLE_API_KEY"))
                        .unwrap_or_default(),
                ),
                ("openai", env::var("OPENAI_API_KEY").unwrap_or_default()),
                ("anthropic", env::var("ANTHROPIC_API_KEY").unwrap_or_default()),
                ("xai", env::var("XAI_API_KEY").unwrap_or_default()),
                ("nvidia", env::var("NVIDIA_API_KEY").unwrap_or_default()),
                ("kimi", env::var("MOONSHOT_API_KEY").unwrap_or_default()),
            ];
            for (prov, val) in env_pairs {
                if !val.trim().is_empty() {
                    c.set_api_key(prov, val.trim());
                    if c.engine_mode == "local" {
                        c.cloud_provider = prov.to_string();
                        c.engine_mode = "cloud".to_string();
                    }
                }
            }
            c
        };
        cfg.sync_keys();
        {
            let mut guard = self.inner.write().unwrap();
            *guard = cfg.clone();
        }
        if !self.path.exists() {
            self.save();
        }
        cfg
    }

    pub fn save(&self) {
        let mut cfg = self.inner.write().unwrap();
        cfg.sync_keys();
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = self.path.with_extension("tmp");
        if let Ok(json_txt) = serde_json::to_string_pretty(&*cfg) {
            if fs::write(&tmp, json_txt).is_ok() {
                let _ = fs::rename(&tmp, &self.path);
            }
        }
    }

    pub fn modify<F: FnOnce(&mut AppConfig)>(&self, f: F) {
        {
            let mut guard = self.inner.write().unwrap();
            f(&mut guard);
            guard.sync_keys();
        }
        self.save();
    }

    pub fn update_from_json(&self, payload: &serde_json::Value) {
        self.modify(|cfg| {
            if let Some(v) = payload.get("engine_mode").and_then(|v| v.as_str()) {
                cfg.engine_mode = v.to_string();
            }
            if let Some(v) = payload.get("cloud_provider").and_then(|v| v.as_str()) {
                cfg.cloud_provider = v.to_string();
            }
            if let Some(obj) = payload.get("api_keys").and_then(|v| v.as_object()) {
                for (k, val) in obj {
                    if SUPPORTED_PROVIDERS.iter().any(|p| p.id == k) {
                        if let Some(s) = val.as_str() {
                            cfg.set_api_key(k, s);
                        }
                    }
                }
            }
            if let Some(v) = payload.get("custom_base_url").and_then(|v| v.as_str()) {
                if !v.trim().is_empty() {
                    cfg.custom_base_url = v.trim().to_string();
                }
            }
            if let Some(v) = payload.get("custom_model").and_then(|v| v.as_str()) {
                cfg.custom_model = v.trim().to_string();
            }
            if let Some(v) = payload.get("local_model_size").and_then(|v| v.as_str()) {
                cfg.local_model_size = v.to_string();
            }
            if let Some(v) = payload.get("language").and_then(|v| v.as_str()) {
                cfg.language = v.to_string();
            }
            if let Some(v) = payload.get("hotkey_mode").and_then(|v| v.as_str()) {
                cfg.hotkey_mode = v.to_string();
            }
            if let Some(v) = payload.get("remove_fillers").and_then(|v| v.as_bool()) {
                cfg.remove_fillers = v;
            }
            if let Some(v) = payload.get("smart_formatting").and_then(|v| v.as_bool()) {
                cfg.smart_formatting = v;
            }
            if let Some(v) = payload.get("style_mode").and_then(|v| v.as_str()) {
                cfg.style_mode = v.to_string();
            }
            if let Some(v) = payload.get("custom_dictionary").and_then(|v| v.as_str()) {
                cfg.custom_dictionary = v.to_string();
            }
            if let Some(v) = payload.get("restore_clipboard").and_then(|v| v.as_bool()) {
                cfg.restore_clipboard = v;
            }
            if let Some(v) = payload.get("sound_cues").and_then(|v| v.as_bool()) {
                cfg.sound_cues = v;
            }
            if let Some(v) = payload.get("ui_sounds").and_then(|v| v.as_bool()) {
                cfg.ui_sounds = v;
            }
            if let Some(v) = payload.get("auto_check_updates").and_then(|v| v.as_bool()) {
                cfg.auto_check_updates = v;
            }
            if let Some(v) = payload.get("input_device") {
                if v.is_null() {
                    cfg.input_device = None;
                } else if let Some(n) = v.as_i64() {
                    cfg.input_device = Some(n as i32);
                }
            }
            if let Some(v) = payload.get("input_device_name").and_then(|v| v.as_str()) {
                cfg.input_device_name = v.to_string();
            }
        });
    }

    pub fn add_history(&self, raw: &str, cleaned: &str, mode_label: &str, latency_ms: u64) {
        let ts = format_local_timestamp();
        self.modify(|cfg| {
            cfg.history.insert(
                0,
                HistoryEntry {
                    timestamp: ts,
                    raw: raw.to_string(),
                    cleaned: cleaned.to_string(),
                    mode: mode_label.to_string(),
                    latency_ms,
                },
            );
            cfg.history.truncate(30);
        });
    }

    pub fn clear_history(&self) {
        self.modify(|cfg| cfg.history.clear());
    }

    pub fn has_gemini_key(&self) -> bool {
        !self.get().get_api_key(Some("gemini")).is_empty()
    }

    pub fn has_active_cloud_key(&self) -> bool {
        let cfg = self.get();
        if cfg.engine_mode == "live" {
            !cfg.get_api_key(Some("gemini")).is_empty()
        } else {
            !cfg.get_api_key(None).is_empty()
        }
    }
}

fn format_local_timestamp() -> String {
    #[repr(C)]
    struct SystemTimeWin {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    extern "system" {
        fn GetLocalTime(lp: *mut SystemTimeWin);
    }
    unsafe {
        let mut st = SystemTimeWin {
            year: 2026,
            month: 1,
            day_of_week: 0,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        GetLocalTime(&mut st);
        if st.year >= 2020 {
            return format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                st.year, st.month, st.day, st.hour, st.minute, st.second
            );
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_startup_enabled() -> bool {
    unsafe {
        let subkey = to_wide(RUN_REG_PATH);
        let name = to_wide(RUN_REG_NAME);
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let mut data_len: u32 = 0;
        let rc = RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut data_len,
        );
        RegCloseKey(hkey);
        rc == 0 && data_len > 2
    }
}

pub fn set_startup_enabled(enable: bool) -> bool {
    unsafe {
        let subkey = to_wide(RUN_REG_PATH);
        let name = to_wide(RUN_REG_NAME);
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) != 0 {
            return false;
        }
        let ok = if enable {
            if let Ok(exe) = env::current_exe() {
                let cmd = format!("\"{}\"", exe.display());
                let wide = to_wide(&cmd);
                RegSetValueExW(
                    hkey,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    wide.as_ptr() as *const u8,
                    (wide.len() * 2) as u32,
                ) == 0
            } else {
                false
            }
        } else {
            let rc = RegDeleteValueW(hkey, name.as_ptr());
            rc == 0 || rc == 2 // ERROR_FILE_NOT_FOUND
        };
        RegCloseKey(hkey);
        ok
    }
}
