use crate::config::{updates_dir, APP_VERSION};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const GITHUB_REPO: &str = "piyushmaurya6/winflow";
pub const LATEST_RELEASE_API: &str = "https://api.github.com/repos/piyushmaurya6/winflow/releases/latest";

const MB_YESNO: u32 = 0x00000004;
const MB_ICONINFORMATION: u32 = 0x00000040;
const MB_SETFOREGROUND: u32 = 0x00010000;
const MB_TOPMOST: u32 = 0x00040000;
const IDYES: i32 = 6;

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(
        hwnd: *mut c_void,
        text: *const u16,
        caption: *const u16,
        utype: u32,
    ) -> i32;
}

static SHA_BODY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)WinFlow[-_]Setup\.exe[`\s:*-]+`?([0-9a-fA-F]{64})`?").unwrap()
});

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub tag_name: String,
    pub download_url: String,
    pub expected_size: u64,
    pub expected_sha256: String,
    pub installer_path: Option<PathBuf>,
    pub html_url: String,
    pub release_notes: String,
}

pub fn parse_version(ver: &str) -> Vec<u32> {
    let cleaned = ver
        .trim()
        .trim_start_matches(|c| c == 'v' || c == 'V')
        .split('-')
        .next()
        .unwrap_or("");
    let mut parts: Vec<u32> = cleaned
        .split('.')
        .filter_map(|seg| {
            let digits: String = seg.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                None
            } else {
                digits.parse::<u32>().ok()
            }
        })
        .collect();
    while parts.len() < 3 {
        parts.push(0);
    }
    parts
}

pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    if candidate.trim().is_empty() {
        return false;
    }
    parse_version(candidate) > parse_version(current)
}

pub fn select_windows_exe_asset(assets: &[serde_json::Value]) -> Option<&serde_json::Value> {
    // 1. Exact WinFlow-Setup.exe / *-setup.exe / *_Setup.exe match
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let low = name.to_lowercase();
        if low == "winflow-setup.exe" || low.ends_with("-setup.exe") || low.ends_with("_setup.exe") {
            return Some(a);
        }
    }
    // 2. Fallback to any portable Windows .exe asset
    for a in assets {
        let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if name.to_lowercase().ends_with(".exe") {
            return Some(a);
        }
    }
    None
}

pub fn extract_release_update_info(
    rel: &serde_json::Value,
    current_version: &str,
) -> Option<UpdateInfo> {
    if rel.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
        || rel.get("prerelease").and_then(|v| v.as_bool()).unwrap_or(false)
    {
        return None;
    }

    let tag_name = rel.get("tag_name").and_then(|v| v.as_str())?.trim();
    if !is_newer_version(tag_name, current_version) {
        return None;
    }

    let assets = rel.get("assets").and_then(|v| v.as_array())?;
    let chosen = select_windows_exe_asset(assets)?;
    let dl_url = chosen
        .get("browser_download_url")
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();
    if dl_url.is_empty() {
        return None;
    }

    let expected_size = chosen.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
    let mut expected_sha = String::new();
    if let Some(dig) = chosen.get("digest").and_then(|v| v.as_str()) {
        let d = dig.trim();
        if let Some(rest) = d.strip_prefix("sha256:").or_else(|| d.strip_prefix("SHA256:")) {
            if rest.trim().len() == 64 {
                expected_sha = rest.trim().to_lowercase();
            }
        }
    }

    let body = rel.get("body").and_then(|v| v.as_str()).unwrap_or("");
    if expected_sha.is_empty() {
        if let Some(caps) = SHA_BODY_RE.captures(body) {
            expected_sha = caps[1].to_lowercase();
        }
    }

    let pv = parse_version(tag_name);
    let clean_ver = format!("{}.{}.{}", pv[0], pv[1], pv[2]);
    let norm_tag = if tag_name.starts_with('v') || tag_name.starts_with('V') {
        tag_name.to_string()
    } else {
        format!("v{clean_ver}")
    };

    Some(UpdateInfo {
        version: clean_ver,
        tag_name: norm_tag,
        download_url: dl_url,
        expected_size,
        expected_sha256: expected_sha,
        installer_path: None,
        html_url: rel
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or("https://github.com/piyushmaurya6/winflow/releases/latest")
            .to_string(),
        release_notes: body.lines().take(12).collect::<Vec<_>>().join("\n"),
    })
}

pub fn verify_installer_file(path: &Path, expected_size: u64, expected_sha256: &str) -> bool {
    let meta = match fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        _ => return false,
    };
    if meta.len() < 4096 {
        return false;
    }
    if expected_size > 0 && meta.len() != expected_size {
        return false;
    }

    let mut f = match File::open(path) {
        Ok(file) => file,
        Err(_) => return false,
    };
    let mut first = [0u8; 2];
    if f.read_exact(&mut first).is_err() || &first != b"MZ" {
        return false;
    }
    if expected_sha256.trim().is_empty() {
        return true;
    }

    let mut hasher = Sha256::new();
    hasher.update(first);
    let mut buf = vec![0u8; 262144];
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(_) => return false,
        }
    }
    let hex = format!("{:x}", hasher.finalize());
    hex.eq_ignore_ascii_case(expected_sha256.trim())
}

pub fn prompt_user_to_install(info: &UpdateInfo) -> bool {
    let notes_snippet = info.release_notes.trim();
    let msg = if notes_snippet.is_empty() {
        format!(
            "WinFlow {} has been downloaded and verified.\n\nUpdate and restart WinFlow now?",
            info.tag_name
        )
    } else {
        format!(
            "WinFlow {} is ready to install:\n\n{}\n\nUpdate and restart WinFlow now?",
            info.tag_name, notes_snippet
        )
    };
    let w_msg: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
    let w_cap: Vec<u16> = "WinFlow Update\0".encode_utf16().collect();
    let ans = unsafe {
        MessageBoxW(
            null_mut(),
            w_msg.as_ptr(),
            w_cap.as_ptr(),
            MB_YESNO | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND,
        )
    };
    ans == IDYES
}

pub fn launch_update_installer(installer_path: &Path) -> bool {
    if !installer_path.is_file() {
        return false;
    }
    let mut cmd = Command::new(installer_path);
    cmd.arg("--auto-update");
    if let Some(p) = installer_path.parent() {
        cmd.current_dir(p);
    }
    cmd.spawn().is_ok()
}

struct UpdaterState {
    busy: bool,
    last_auto_check: Option<Instant>,
    pub status: String,
    pub ready_update: Option<UpdateInfo>,
    prompted_tags: HashSet<String>,
}

#[derive(Clone)]
pub struct UpdateManager {
    current_version: String,
    api_url: String,
    updates_root: PathBuf,
    min_auto_interval: Duration,
    state: Arc<Mutex<UpdaterState>>,
    on_ready: Option<Arc<dyn Fn(UpdateInfo, bool) + Send + Sync>>,
    on_toast: Option<Arc<dyn Fn(&str, bool) + Send + Sync>>,
}

impl UpdateManager {
    pub fn new(
        on_ready: Option<Arc<dyn Fn(UpdateInfo, bool) + Send + Sync>>,
        on_toast: Option<Arc<dyn Fn(&str, bool) + Send + Sync>>,
    ) -> Self {
        Self::with_custom(
            APP_VERSION.to_string(),
            LATEST_RELEASE_API.to_string(),
            updates_dir(),
            Duration::from_secs(90),
            on_ready,
            on_toast,
        )
    }

    pub fn with_custom(
        current_version: String,
        api_url: String,
        updates_root: PathBuf,
        min_auto_interval: Duration,
        on_ready: Option<Arc<dyn Fn(UpdateInfo, bool) + Send + Sync>>,
        on_toast: Option<Arc<dyn Fn(&str, bool) + Send + Sync>>,
    ) -> Self {
        Self {
            current_version,
            api_url,
            updates_root,
            min_auto_interval,
            state: Arc::new(Mutex::new(UpdaterState {
                busy: false,
                last_auto_check: None,
                status: "idle".to_string(),
                ready_update: None,
                prompted_tags: HashSet::new(),
            })),
            on_ready,
            on_toast,
        }
    }

    pub fn status(&self) -> String {
        self.state.lock().unwrap().status.clone()
    }

    pub fn ready_update(&self) -> Option<UpdateInfo> {
        self.state.lock().unwrap().ready_update.clone()
    }

    pub fn has_prompted(&self, tag: &str) -> bool {
        self.state.lock().unwrap().prompted_tags.contains(tag)
    }

    pub fn mark_prompted(&self, tag: &str) {
        self.state.lock().unwrap().prompted_tags.insert(tag.to_string());
    }

    pub fn check_for_updates_async(&self, manual: bool, delay: Duration) {
        {
            let mut st = self.state.lock().unwrap();
            if st.busy {
                return;
            }
            if !manual {
                if let Some(ref info) = st.ready_update {
                    if let Some(ref p) = info.installer_path {
                        if p.exists() && !st.prompted_tags.contains(&info.tag_name) {
                            if let Some(ref cb) = self.on_ready {
                                let cb_c = cb.clone();
                                let info_c = info.clone();
                                thread::spawn(move || cb_c(info_c, false));
                            }
                            return;
                        }
                    }
                }
                if let Some(last) = st.last_auto_check {
                    if last.elapsed() < self.min_auto_interval {
                        return;
                    }
                }
            }
            st.busy = true;
        }

        let me = self.clone();
        thread::Builder::new()
            .name("WinFlow-AutoUpdater".to_string())
            .spawn(move || {
                if !delay.is_zero() {
                    thread::sleep(delay);
                }
                let _ = me.perform_check_and_download(manual);
                me.state.lock().unwrap().busy = false;
            })
            .ok();
    }

    pub fn check_and_download_sync(&self, manual: bool) -> Option<UpdateInfo> {
        self.perform_check_and_download(manual)
    }

    fn perform_check_and_download(&self, manual: bool) -> Option<UpdateInfo> {
        {
            let mut st = self.state.lock().unwrap();
            if !manual {
                st.last_auto_check = Some(Instant::now());
            }
            st.status = "checking".to_string();
        }

        let agent = crate::config::https_agent_builder()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(120))
            .user_agent(&format!("WinFlow/{}", self.current_version))
            .build();

        let resp = match agent
            .get(&self.api_url)
            .set("Accept", "application/vnd.github+json")
            .call()
        {
            Ok(r) => r,
            Err(e) => {
                crate::log_info(&format!("Update check skipped/offline: {e}"));
                self.state.lock().unwrap().status = "error".to_string();
                if manual {
                    if let Some(ref cb) = self.on_toast {
                        cb("Couldn't check updates", true);
                    }
                }
                return None;
            }
        };

        let rel_json: serde_json::Value = match resp.into_json() {
            Ok(j) => j,
            Err(_) => {
                self.state.lock().unwrap().status = "error".to_string();
                return None;
            }
        };

        let mut info = match extract_release_update_info(&rel_json, &self.current_version) {
            Some(i) => i,
            None => {
                self.state.lock().unwrap().status = "up_to_date".to_string();
                if manual {
                    if let Some(ref cb) = self.on_toast {
                        cb(&format!("Up to date (v{})", self.current_version), false);
                    }
                }
                return None;
            }
        };

        let safe_tag: String = info
            .tag_name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            .collect();
        let _ = fs::create_dir_all(&self.updates_root);
        let final_path = self.updates_root.join(format!("WinFlow-Setup-{safe_tag}.exe"));

        if verify_installer_file(&final_path, info.expected_size, &info.expected_sha256) {
            info.installer_path = Some(final_path);
            {
                let mut st = self.state.lock().unwrap();
                st.status = "ready".to_string();
                st.ready_update = Some(info.clone());
            }
            if let Some(ref cb) = self.on_ready {
                cb(info.clone(), manual);
            }
            return Some(info);
        }

        self.state.lock().unwrap().status = "downloading".to_string();
        if manual {
            if let Some(ref cb) = self.on_toast {
                cb(&format!("Downloading {}…", info.tag_name), false);
            }
        }

        let part_path = self
            .updates_root
            .join(format!("WinFlow-Setup-{safe_tag}.exe.part.{}", std::process::id()));

        let dl_res = (|| -> Result<(), String> {
            let dl_resp = agent.get(&info.download_url).call().map_err(|e| e.to_string())?;
            let mut reader = dl_resp.into_reader();
            let mut out_f = File::create(&part_path).map_err(|e| e.to_string())?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 262144];
            loop {
                let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                out_f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                hasher.update(&buf[..n]);
            }
            out_f.flush().map_err(|e| e.to_string())?;
            drop(out_f);

            if !info.expected_sha256.is_empty() {
                let got = format!("{:x}", hasher.finalize());
                if !got.eq_ignore_ascii_case(&info.expected_sha256) {
                    return Err(format!(
                        "SHA-256 mismatch for {}: expected {}, got {}",
                        info.tag_name, info.expected_sha256, got
                    ));
                }
            }
            if !verify_installer_file(&part_path, info.expected_size, "") {
                return Err("PE validation failed".to_string());
            }
            fs::rename(&part_path, &final_path).map_err(|e| e.to_string())?;
            Ok(())
        })();

        if let Err(err) = dl_res {
            crate::log_info(&format!("Update download error: {err}"));
            let _ = fs::remove_file(&part_path);
            self.state.lock().unwrap().status = "error".to_string();
            if manual {
                if let Some(ref cb) = self.on_toast {
                    cb("Update verification failed", true);
                }
            }
            return None;
        }

        // Cleanup older cached installers
        if let Ok(rd) = fs::read_dir(&self.updates_root) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p != final_path {
                    if let Some(n) = p.file_name().and_then(|s| s.to_str()) {
                        if n.starts_with("WinFlow-Setup-") {
                            let _ = fs::remove_file(&p);
                        }
                    }
                }
            }
        }

        info.installer_path = Some(final_path);
        {
            let mut st = self.state.lock().unwrap();
            st.status = "ready".to_string();
            st.ready_update = Some(info.clone());
        }
        if let Some(ref cb) = self.on_ready {
            cb(info.clone(), manual);
        }
        Some(info)
    }
}
