use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct OfflineModelSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub engine: &'static str, // "whisper_onnx" or "parakeet_tdt"
    pub repo_id: &'static str,
    pub cache_dir_name: &'static str,
    pub legacy_cache_dir_name: &'static str,
    pub approx_mb: u64,
    pub approx_bytes: u64,
    pub files: &'static [&'static str],
    pub required_files: &'static [&'static str],
}

pub const OFFLINE_MODEL_SPECS: &[OfflineModelSpec] = &[
    OfflineModelSpec {
        id: "tiny",
        label: "Tiny",
        engine: "whisper_onnx",
        repo_id: "onnx-community/whisper-tiny",
        cache_dir_name: "models--onnx-community--whisper-tiny",
        legacy_cache_dir_name: "models--Systran--faster-whisper-tiny",
        approx_mb: 40,
        approx_bytes: 42_000_000,
        files: &[
            "config.json",
            "vocab.json",
            "added_tokens.json",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ],
        required_files: &[
            "config.json",
            "vocab.json",
            "added_tokens.json",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ],
    },
    OfflineModelSpec {
        id: "base",
        label: "Base",
        engine: "whisper_onnx",
        repo_id: "onnx-community/whisper-base",
        cache_dir_name: "models--onnx-community--whisper-base",
        legacy_cache_dir_name: "models--Systran--faster-whisper-base",
        approx_mb: 75,
        approx_bytes: 78_100_000,
        files: &[
            "config.json",
            "vocab.json",
            "added_tokens.json",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ],
        required_files: &[
            "config.json",
            "vocab.json",
            "added_tokens.json",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ],
    },
    OfflineModelSpec {
        id: "small",
        label: "Small",
        engine: "whisper_onnx",
        repo_id: "onnx-community/whisper-small",
        cache_dir_name: "models--onnx-community--whisper-small",
        legacy_cache_dir_name: "models--Systran--faster-whisper-small",
        approx_mb: 239,
        approx_bytes: 250_500_000,
        files: &[
            "config.json",
            "vocab.json",
            "added_tokens.json",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ],
        required_files: &[
            "config.json",
            "vocab.json",
            "added_tokens.json",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ],
    },
    OfflineModelSpec {
        id: "distil-large-v3",
        label: "Large",
        engine: "whisper_onnx",
        repo_id: "distil-whisper/distil-large-v3",
        cache_dir_name: "models--distil-whisper--distil-large-v3",
        legacy_cache_dir_name: "models--Systran--faster-distil-whisper-large-v3",
        approx_mb: 732,
        approx_bytes: 768_000_000,
        files: &[
            "config.json",
            "vocab.json",
            "added_tokens.json",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ],
        required_files: &[
            "config.json",
            "vocab.json",
            "added_tokens.json",
            "onnx/encoder_model_quantized.onnx",
            "onnx/decoder_model_merged_quantized.onnx",
        ],
    },
    OfflineModelSpec {
        id: "parakeet-tdt-0.6b-v3",
        label: "Parakeet TDT v3",
        engine: "parakeet_tdt",
        repo_id: "istupakov/parakeet-tdt-0.6b-v3-onnx",
        cache_dir_name: "models--istupakov--parakeet-tdt-0.6b-v3-onnx",
        legacy_cache_dir_name: "",
        approx_mb: 630,
        approx_bytes: 660_000_000,
        files: &[
            "config.json",
            "vocab.txt",
            "nemo128.onnx",
            "encoder-model.int8.onnx",
            "decoder_joint-model.int8.onnx",
        ],
        required_files: &[
            "encoder-model.int8.onnx",
            "decoder_joint-model.int8.onnx",
            "vocab.txt",
        ],
    },
];

pub fn find_model_spec(model_id: &str) -> Option<&'static OfflineModelSpec> {
    OFFLINE_MODEL_SPECS.iter().find(|s| s.id == model_id)
}

pub fn get_model_cache_dir(model_id: &str, models_root: &Path) -> PathBuf {
    if let Some(spec) = find_model_spec(model_id) {
        models_root.join(spec.cache_dir_name)
    } else {
        models_root.join(format!("models--onnx-community--whisper-{model_id}"))
    }
}

pub fn get_legacy_cache_dir(model_id: &str, models_root: &Path) -> Option<PathBuf> {
    find_model_spec(model_id).and_then(|s| {
        if s.legacy_cache_dir_name.is_empty() {
            None
        } else {
            Some(models_root.join(s.legacy_cache_dir_name))
        }
    })
}

pub fn get_model_snapshot_dir(model_id: &str, models_root: &Path) -> Option<PathBuf> {
    let spec = find_model_spec(model_id)?;
    let cache_dir = models_root.join(spec.cache_dir_name);
    if !cache_dir.exists() {
        return None;
    }

    let has_all = |dir: &Path| -> bool {
        spec.required_files
            .iter()
            .all(|rel| dir.join(rel).is_file())
    };

    if has_all(&cache_dir) {
        return Some(cache_dir);
    }

    let snaps = cache_dir.join("snapshots");
    if snaps.is_dir() {
        if let Ok(entries) = fs::read_dir(&snaps) {
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();
            dirs.reverse();
            for cand in dirs {
                if has_all(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    None
}

pub fn is_model_downloaded(model_id: &str, models_root: &Path) -> bool {
    get_model_snapshot_dir(model_id, models_root).is_some()
}

pub fn get_dir_size_bytes(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(cur) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&cur) {
            for entry in rd.flatten() {
                let p = entry.path();
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        total += meta.len();
                    } else if meta.is_dir() {
                        stack.push(p);
                    }
                }
            }
        }
    }
    total
}

pub fn format_bytes(num_bytes: u64) -> String {
    if num_bytes == 0 {
        return "0 MB".to_string();
    }
    let mb = num_bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1000.0 {
        format!("{:.2} GB", num_bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if mb >= 100.0 {
        format!("{:.0} MB", mb)
    } else {
        format!("{:.1} MB", mb)
    }
}

fn format_approx_mb(mb: u64) -> String {
    if mb >= 1000 {
        format!("~{:.1} GB", mb as f64 / 1024.0)
    } else {
        format!("~{mb} MB")
    }
}

fn remove_dir_with_retries(target: &Path, attempts: usize) -> bool {
    if !target.exists() {
        return true;
    }
    for i in 0..attempts {
        if fs::remove_dir_all(target).is_ok() || !target.exists() {
            return true;
        }
        if i + 1 < attempts {
            thread::sleep(Duration::from_millis(140));
        }
    }
    !target.exists()
}

#[derive(Clone, Debug, Default)]
struct DlState {
    active: bool,
    progress: u8,
    error: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelEntrySnapshot {
    pub id: String,
    pub label: String,
    pub downloaded: bool,
    pub size_bytes: u64,
    pub size_label: String,
    pub has_files: bool,
    pub active: bool,
    pub downloading: bool,
    pub progress: u8,
    pub error: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelsSnapshot {
    pub models: Vec<ModelEntrySnapshot>,
    pub total_bytes: u64,
    pub total_label: String,
    pub downloaded_count: usize,
}

#[derive(Clone)]
pub struct OfflineModelManager {
    models_root: PathBuf,
    downloads: Arc<Mutex<HashMap<String, DlState>>>,
    on_unload: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl OfflineModelManager {
    pub fn new(models_root: PathBuf, on_unload: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        Self {
            models_root,
            downloads: Arc::new(Mutex::new(HashMap::new())),
            on_unload,
        }
    }

    pub fn models_root(&self) -> &Path {
        &self.models_root
    }

    pub fn get_models_snapshot(&self, active_model_id: &str) -> ModelsSnapshot {
        let mut models_out = Vec::with_capacity(OFFLINE_MODEL_SPECS.len());
        let mut total_bytes = 0u64;
        let mut downloaded_count = 0usize;

        let dl_map = self.downloads.lock().unwrap().clone();

        for spec in OFFLINE_MODEL_SPECS {
            let cache_dir = get_model_cache_dir(spec.id, &self.models_root);
            let legacy_dir = get_legacy_cache_dir(spec.id, &self.models_root);
            let downloaded = is_model_downloaded(spec.id, &self.models_root);

            let mut size_bytes = get_dir_size_bytes(&cache_dir);
            if let Some(ref leg) = legacy_dir {
                size_bytes += get_dir_size_bytes(leg);
            }

            let dl = dl_map.get(spec.id).cloned().unwrap_or_default();
            total_bytes += size_bytes;
            if downloaded {
                downloaded_count += 1;
            }

            let size_label = if size_bytes > 0 {
                format_bytes(size_bytes)
            } else {
                format_approx_mb(spec.approx_mb)
            };

            let has_files = size_bytes > 0
                || cache_dir.exists()
                || legacy_dir.map(|p| p.exists()).unwrap_or(false);

            models_out.push(ModelEntrySnapshot {
                id: spec.id.to_string(),
                label: spec.label.to_string(),
                downloaded,
                size_bytes,
                size_label,
                has_files,
                active: spec.id == active_model_id,
                downloading: dl.active,
                progress: dl.progress,
                error: dl.error,
            });
        }

        ModelsSnapshot {
            models: models_out,
            total_bytes,
            total_label: format_bytes(total_bytes),
            downloaded_count,
        }
    }

    pub fn start_download(&self, model_id: &str) -> serde_json::Value {
        let spec = match find_model_spec(model_id) {
            Some(s) => s.clone(),
            None => return serde_json::json!({ "ok": false, "message": "Unknown model" }),
        };

        {
            let mut map = self.downloads.lock().unwrap();
            let entry = map.entry(spec.id.to_string()).or_default();
            if entry.active {
                return serde_json::json!({ "ok": true, "message": "Downloading" });
            }
            if is_model_downloaded(spec.id, &self.models_root) {
                entry.progress = 100;
                entry.error.clear();
                return serde_json::json!({ "ok": true, "message": "Already downloaded" });
            }
            entry.active = true;
            entry.progress = 2;
            entry.error.clear();
        }

        let root = self.models_root.clone();
        let dl_arc = self.downloads.clone();
        thread::Builder::new()
            .name(format!("WinFlow-DL-{}", spec.id))
            .spawn(move || {
                let snap_dir = root.join(spec.cache_dir_name).join("snapshots").join("main");
                let res = Self::download_all_files(&spec, &snap_dir, &dl_arc);
                let mut map = dl_arc.lock().unwrap();
                let st = map.entry(spec.id.to_string()).or_default();
                st.active = false;
                match res {
                    Ok(()) => {
                        st.progress = 100;
                        st.error.clear();
                    }
                    Err(err) => {
                        crate::log_info(&format!("Model download failed ({}): {}", spec.id, err));
                        st.progress = 0;
                        st.error = "Download failed".to_string();
                    }
                }
            })
            .ok();

        serde_json::json!({ "ok": true, "message": "Downloading" })
    }

    fn download_all_files(
        spec: &OfflineModelSpec,
        snap_dir: &Path,
        dl_arc: &Arc<Mutex<HashMap<String, DlState>>>,
    ) -> Result<(), String> {
        fs::create_dir_all(snap_dir).map_err(|e| e.to_string())?;
        let mut downloaded_total = 0u64;
        let expected_total = spec.approx_bytes.max(1);

        let agent = crate::config::https_agent_builder()
            .timeout_connect(Duration::from_secs(12))
            .timeout_read(Duration::from_secs(120))
            .user_agent("WinFlow/2.0.0")
            .build();

        for rel_file in spec.files {
            let dest = snap_dir.join(rel_file);
            if dest.is_file() {
                if let Ok(m) = dest.metadata() {
                    if m.len() > 0 {
                        downloaded_total += m.len();
                        continue;
                    }
                }
            }
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let part = dest.with_extension("part");
            let url = format!("https://huggingface.co/{}/resolve/main/{}", spec.repo_id, rel_file);
            let resp = agent.get(&url).call().map_err(|e| e.to_string())?;
            let mut reader = resp.into_reader();
            let mut out_f = File::create(&part).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 131072];
            loop {
                let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                out_f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                downloaded_total += n as u64;
                let pct = (((downloaded_total as f64 / expected_total as f64) * 100.0).round() as u8)
                    .clamp(3, 98);
                if let Ok(mut map) = dl_arc.lock() {
                    if let Some(st) = map.get_mut(spec.id) {
                        st.progress = pct;
                    }
                }
            }
            out_f.flush().map_err(|e| e.to_string())?;
            drop(out_f);
            fs::rename(&part, &dest).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn request_unload(&self) {
        if let Some(ref cb) = self.on_unload {
            cb();
            thread::sleep(Duration::from_millis(160));
        }
    }

    fn delete_single_unlocked(&self, spec: &OfflineModelSpec) -> (bool, u64) {
        let cache_dir = get_model_cache_dir(spec.id, &self.models_root);
        let lock_dir = self.models_root.join(".locks").join(spec.cache_dir_name);
        let legacy_dir = get_legacy_cache_dir(spec.id, &self.models_root);
        let legacy_lock = if !spec.legacy_cache_dir_name.is_empty() {
            Some(self.models_root.join(".locks").join(spec.legacy_cache_dir_name))
        } else {
            None
        };

        let mut before = get_dir_size_bytes(&cache_dir);
        if let Some(ref leg) = legacy_dir {
            before += get_dir_size_bytes(leg);
        }

        let mut ok = remove_dir_with_retries(&cache_dir, 8) && remove_dir_with_retries(&lock_dir, 4);
        if let Some(ref leg) = legacy_dir {
            ok = remove_dir_with_retries(leg, 8) && ok;
        }
        if let Some(ref ll) = legacy_lock {
            ok = remove_dir_with_retries(ll, 4) && ok;
        }

        let mut after = get_dir_size_bytes(&cache_dir);
        if let Some(ref leg) = legacy_dir {
            after += get_dir_size_bytes(leg);
        }
        let freed = before.saturating_sub(after);
        if ok {
            if let Ok(mut map) = self.downloads.lock() {
                map.insert(spec.id.to_string(), DlState::default());
            }
        }
        (ok, freed)
    }

    pub fn delete_model(&self, model_id: &str) -> serde_json::Value {
        let spec = match find_model_spec(model_id) {
            Some(s) => s,
            None => {
                return serde_json::json!({
                    "ok": false, "message": "Unknown model", "freed_bytes": 0, "freed_label": "0 MB"
                })
            }
        };

        let busy = self
            .downloads
            .lock()
            .unwrap()
            .get(spec.id)
            .map(|d| d.active)
            .unwrap_or(false);
        if busy {
            return serde_json::json!({
                "ok": false, "message": "Download in progress", "freed_bytes": 0, "freed_label": "0 MB"
            });
        }

        self.request_unload();
        let (ok, freed) = self.delete_single_unlocked(spec);
        if !ok {
            return serde_json::json!({
                "ok": false,
                "message": "Files in use — try again",
                "freed_bytes": freed,
                "freed_label": format_bytes(freed)
            });
        }
        serde_json::json!({
            "ok": true,
            "freed_bytes": freed,
            "freed_label": format_bytes(freed)
        })
    }

    pub fn delete_all_models(&self) -> serde_json::Value {
        self.request_unload();
        let mut total_freed = 0u64;
        let mut any_failed = false;

        for spec in OFFLINE_MODEL_SPECS {
            let busy = self
                .downloads
                .lock()
                .unwrap()
                .get(spec.id)
                .map(|d| d.active)
                .unwrap_or(false);
            if busy {
                continue;
            }
            let (ok, freed) = self.delete_single_unlocked(spec);
            total_freed += freed;
            if !ok {
                any_failed = true;
            }
        }

        if any_failed {
            serde_json::json!({
                "ok": false,
                "message": "Some files in use",
                "freed_bytes": total_freed,
                "freed_label": format_bytes(total_freed)
            })
        } else {
            serde_json::json!({
                "ok": true,
                "freed_bytes": total_freed,
                "freed_label": format_bytes(total_freed)
            })
        }
    }
}
