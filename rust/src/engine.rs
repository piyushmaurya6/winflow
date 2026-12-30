use crate::cleaner::{
    apply_voice_commands, build_llm_cleanup_system_prompt, build_whisper_prompt,
    clean_text_locally, contains_devanagari, is_hallucination,
    transliterate_devanagari_to_hinglish,
};
use crate::config::{models_dir, provider_spec, AppConfig};
use crate::models::{find_model_spec, is_model_downloaded, OfflineModelManager};
use crate::offline_onnx::LoadedOfflineEngine;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct TranscriptionResult {
    pub raw_text: String,
    pub final_text: String,
    pub mode_used: String,
    pub latency_ms: u64,
}

struct OpenAiCompatSpec {
    base_urls: &'static [&'static str],
    models: &'static [(&'static str, Option<(&'static str, &'static str)>)],
}

fn openai_compat_spec(provider: &str) -> Option<OpenAiCompatSpec> {
    match provider {
        "groq" => Some(OpenAiCompatSpec {
            base_urls: &["https://api.groq.com/openai/v1"],
            models: &[
                ("qwen/qwen3.8-27b", Some(("reasoning_effort", "none"))),
                ("openai/gpt-oss-20b", Some(("reasoning_effort", "low"))),
            ],
        }),
        "openai" => Some(OpenAiCompatSpec {
            base_urls: &["https://api.openai.com/v1"],
            models: &[("gpt-4o-mini", None), ("gpt-4.1-mini", None), ("gpt-4o", None)],
        }),
        "xai" => Some(OpenAiCompatSpec {
            base_urls: &["https://api.x.ai/v1"],
            models: &[
                ("grok-3-mini", None),
                ("grok-4-fast", None),
                ("grok-3-fast", None),
                ("grok-3", None),
            ],
        }),
        "nvidia" => Some(OpenAiCompatSpec {
            base_urls: &["https://integrate.api.nvidia.com/v1"],
            models: &[
                ("meta/llama-3.3-70b-instruct", None),
                ("qwen/qwen2.5-72b-instruct", None),
                ("nvidia/llama-3.1-nemotron-70b-instruct", None),
            ],
        }),
        "kimi" => Some(OpenAiCompatSpec {
            base_urls: &["https://api.moonshot.ai/v1", "https://api.moonshot.cn/v1"],
            models: &[
                ("kimi-k2-0711-preview", None),
                ("kimi-latest", None),
                ("moonshot-v1-8k", None),
            ],
        }),
        _ => None,
    }
}

fn build_multipart_wav_body(
    boundary: &str,
    fields: &[(&str, &str)],
    wav_bytes: &[u8],
) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav_bytes.len() + 1024);
    for (k, v) in fields {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
    );
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

#[derive(Clone)]
pub struct SpeechEngine {
    agent: ureq::Agent,
    local_model: Arc<Mutex<Option<LoadedOfflineEngine>>>,
    discovered_cache: Arc<Mutex<HashMap<String, (String, String)>>>,
    on_status: Option<Arc<dyn Fn(&str) + Send + Sync>>,
}

impl SpeechEngine {
    pub fn new(on_status: Option<Arc<dyn Fn(&str) + Send + Sync>>) -> Self {
        let agent = crate::config::https_agent_builder()
            .timeout_connect(Duration::from_secs(4))
            .timeout_read(Duration::from_secs(10))
            .timeout_write(Duration::from_secs(10))
            .user_agent("WinFlow/2.0.0")
            .build();
        Self {
            agent,
            local_model: Arc::new(Mutex::new(None)),
            discovered_cache: Arc::new(Mutex::new(HashMap::new())),
            on_status,
        }
    }

    fn emit_status(&self, msg: &str) {
        if let Some(ref cb) = self.on_status {
            cb(msg);
        }
    }

    pub fn needs_local_stt(&self, cfg: &AppConfig) -> bool {
        if cfg.engine_mode == "live" {
            return false;
        }
        if cfg.engine_mode != "cloud" {
            return true;
        }
        if matches!(cfg.cloud_provider.as_str(), "groq" | "gemini" | "openai") {
            return false;
        }
        if !cfg.get_api_key(Some("groq")).is_empty() || !cfg.get_api_key(Some("openai")).is_empty() {
            return false;
        }
        true
    }

    pub fn unload_local_model(&self) {
        let mut guard = self.local_model.lock().unwrap();
        *guard = None;
    }

    pub fn preload_local_model_async(&self, cfg: AppConfig) {
        let me = self.clone();
        thread::Builder::new()
            .name("WinFlow-ModelPreload".to_string())
            .spawn(move || {
                let _ = me.ensure_local_model(&cfg, true);
            })
            .ok();
    }

    pub fn warm_cloud_connection_async(&self, cfg: AppConfig) {
        let agent = self.agent.clone();
        thread::Builder::new()
            .name("WinFlow-CloudWarm".to_string())
            .spawn(move || {
                if cfg.engine_mode == "live" {
                    let gk = cfg.get_api_key(Some("gemini"));
                    if !gk.is_empty() {
                        let _ = agent
                            .get("https://generativelanguage.googleapis.com/v1beta/models")
                            .set("x-goog-api-key", &gk)
                            .call();
                    }
                    return;
                }
                if cfg.engine_mode != "cloud" {
                    return;
                }
                let prov = cfg.cloud_provider.as_str();
                let key = cfg.get_api_key(Some(prov));
                if key.is_empty() {
                    return;
                }
                let gk = cfg.get_api_key(Some("groq"));
                if prov == "groq" || !gk.is_empty() {
                    if !gk.is_empty() {
                        let _ = agent
                            .get("https://api.groq.com/openai/v1/models")
                            .set("Authorization", &format!("Bearer {gk}"))
                            .call();
                    }
                } else if prov == "gemini" {
                    let _ = agent
                        .get("https://generativelanguage.googleapis.com/v1beta/models")
                        .set("x-goog-api-key", &key)
                        .call();
                } else if let Some(spec) = openai_compat_spec(prov) {
                    let _ = agent
                        .get(&format!("{}/models", spec.base_urls[0]))
                        .set("Authorization", &format!("Bearer {key}"))
                        .call();
                }
            })
            .ok();
    }

    fn ensure_local_model(&self, cfg: &AppConfig, silent: bool) -> Result<bool, String> {
        let wanted = cfg.local_model_size.as_str();
        {
            let guard = self.local_model.lock().unwrap();
            if let Some(ref loaded) = *guard {
                if loaded.model_id() == wanted {
                    return Ok(true);
                }
            }
        }

        let root = models_dir();
        if !is_model_downloaded(wanted, &root) {
            if silent {
                return Ok(false);
            }
            self.emit_status("Downloading model…");
            let mgr = OfflineModelManager::new(root.clone(), None);
            let _ = mgr.start_download(wanted);
            for _ in 0..900 {
                if is_model_downloaded(wanted, &root) {
                    break;
                }
                let snap = mgr.get_models_snapshot(wanted);
                if let Some(entry) = snap.models.iter().find(|m| m.id == wanted) {
                    if !entry.downloading && !entry.error.is_empty() {
                        return Err(entry.error.clone());
                    }
                }
                thread::sleep(Duration::from_millis(200));
            }
            if !is_model_downloaded(wanted, &root) {
                return Err("Offline model not downloaded — open Models tab".to_string());
            }
        }

        if !silent {
            self.emit_status("Loading model…");
        }
        let loaded = LoadedOfflineEngine::load_if_cached(wanted)?
            .ok_or_else(|| "Offline model unavailable".to_string())?;
        let mut guard = self.local_model.lock().unwrap();
        *guard = Some(loaded);
        Ok(true)
    }

    fn transcribe_local_raw(&self, samples: &[f32], cfg: &AppConfig) -> Result<String, String> {
        self.ensure_local_model(cfg, false)?;
        self.emit_status("Transcribing…");
        let mut guard = self.local_model.lock().unwrap();
        let eng = guard
            .as_mut()
            .ok_or_else(|| "Offline model unavailable".to_string())?;
        eng.transcribe(samples, &cfg.language)
    }

    fn postprocess_output(text: &str, cfg: &AppConfig) -> String {
        let mut out = text
            .trim()
            .strip_prefix("<TRANSCRIPT>")
            .unwrap_or(text.trim())
            .strip_suffix("</TRANSCRIPT>")
            .unwrap_or(text.trim())
            .trim()
            .to_string();
        if cfg.smart_formatting && cfg.style_mode != "raw" {
            out = apply_voice_commands(&out);
        }
        if cfg.language == "hinglish" && contains_devanagari(&out) {
            out = transliterate_devanagari_to_hinglish(&out);
        }
        out.trim().to_string()
    }

    fn whisper_lang_param(language: &str) -> Option<&str> {
        if matches!(language, "auto" | "hinglish" | "") {
            None
        } else {
            Some(language)
        }
    }

    fn stt_groq_whisper(
        &self,
        wav_bytes: &[u8],
        cfg: &AppConfig,
        api_key: &str,
    ) -> Result<String, String> {
        self.emit_status("Transcribing…");
        let boundary = "----WinFlowRustBoundary7MA4YWxk";
        let mut fields: Vec<(&str, String)> = vec![
            ("model", "whisper-large-v3-turbo".to_string()),
            ("response_format", "json".to_string()),
            ("temperature", "0".to_string()),
        ];
        if let Some(l) = Self::whisper_lang_param(&cfg.language) {
            fields.push(("language", l.to_string()));
        }
        if let Some(p) = build_whisper_prompt(&cfg.language, &cfg.custom_dictionary) {
            fields.push(("prompt", p));
        }
        let borrowed: Vec<(&str, &str)> = fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let body = build_multipart_wav_body(boundary, &borrowed, wav_bytes);

        let resp = self
            .agent
            .post("https://api.groq.com/openai/v1/audio/transcriptions")
            .set("Authorization", &format!("Bearer {api_key}"))
            .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
            .send_bytes(&body)
            .map_err(|e| format!("Groq STT error: {e}"))?;

        let json: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
        let raw = json
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        Ok(if is_hallucination(&raw) { String::new() } else { raw })
    }

    fn stt_openai_whisper(
        &self,
        wav_bytes: &[u8],
        cfg: &AppConfig,
        api_key: &str,
    ) -> Result<String, String> {
        self.emit_status("Transcribing…");
        let boundary = "----WinFlowRustBoundaryOpenAI9X";
        let mut last_err = "OpenAI STT error".to_string();

        for model_name in ["gpt-4o-mini-transcribe", "whisper-1"] {
            let mut fields: Vec<(&str, String)> = vec![
                ("model", model_name.to_string()),
                ("response_format", "json".to_string()),
            ];
            if let Some(l) = Self::whisper_lang_param(&cfg.language) {
                fields.push(("language", l.to_string()));
            }
            if let Some(p) = build_whisper_prompt(&cfg.language, &cfg.custom_dictionary) {
                fields.push(("prompt", p));
            }
            let borrowed: Vec<(&str, &str)> =
                fields.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let body = build_multipart_wav_body(boundary, &borrowed, wav_bytes);

            match self
                .agent
                .post("https://api.openai.com/v1/audio/transcriptions")
                .set("Authorization", &format!("Bearer {api_key}"))
                .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
                .send_bytes(&body)
            {
                Ok(resp) => {
                    if let Ok(json) = resp.into_json::<serde_json::Value>() {
                        let raw = json
                            .get("text")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        return Ok(if is_hallucination(&raw) { String::new() } else { raw });
                    }
                }
                Err(ureq::Error::Status(code, _)) if code == 401 || code == 403 => {
                    return Err("Invalid OpenAI API key".to_string());
                }
                Err(e) => last_err = format!("OpenAI STT error: {e}"),
            }
        }
        Err(last_err)
    }

    fn transcribe_gemini(
        &self,
        wav_bytes: &[u8],
        cfg: &AppConfig,
        api_key: &str,
    ) -> Result<(String, String), String> {
        self.emit_status("Transcribing…");
        let b64_audio = B64.encode(wav_bytes);
        let instruction = if cfg.style_mode == "raw" && cfg.language != "hinglish" {
            "Transcribe this speech audio verbatim. If there is no intelligible speech, output NOTHING. Output ONLY the transcript with no quotes or extra commentary.".to_string()
        } else {
            format!(
                "{}\nIf the audio is silent or contains no intelligible words, return an empty string.",
                build_llm_cleanup_system_prompt(
                    cfg.remove_fillers,
                    cfg.smart_formatting,
                    &cfg.style_mode,
                    &cfg.custom_dictionary,
                    &cfg.language
                )
            )
        };

        let payload = serde_json::json!({
            "contents": [{
                "parts": [
                    { "text": instruction },
                    { "inline_data": { "mime_type": "audio/wav", "data": b64_audio } }
                ]
            }],
            "generationConfig": { "temperature": 0.1 }
        });

        let mut last_err = "Gemini error".to_string();
        for model_id in ["gemini-3.5-flash-lite", "gemini-3.1-flash-lite", "gemini-2.5-flash"] {
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model_id}:generateContent"
            );
            match self
                .agent
                .post(&url)
                .set("x-goog-api-key", api_key)
                .send_json(payload.clone())
            {
                Ok(resp) => {
                    let body: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
                    let mut out = String::new();
                    if let Some(parts) = body
                        .get("candidates")
                        .and_then(|c| c.get(0))
                        .and_then(|c0| c0.get("content"))
                        .and_then(|cnt| cnt.get("parts"))
                        .and_then(|p| p.as_array())
                    {
                        for p in parts {
                            if let Some(t) = p.get("text").and_then(|x| x.as_str()) {
                                out.push_str(t);
                            }
                        }
                    }
                    let trimmed = out.trim().to_string();
                    if is_hallucination(&trimmed) {
                        return Ok((String::new(), String::new()));
                    }
                    let clean = Self::postprocess_output(&trimmed, cfg);
                    return Ok((clean.clone(), clean));
                }
                Err(ureq::Error::Status(code, _)) if code == 401 || code == 403 => {
                    return Err("Invalid Gemini API key".to_string());
                }
                Err(e) => last_err = format!("Gemini error: {e}"),
            }
        }
        Err(last_err)
    }

    fn discover_chat_model(&self, base_url: &str, api_key: &str) -> Option<String> {
        let resp = self
            .agent
            .get(&format!("{base_url}/models"))
            .set("Authorization", &format!("Bearer {api_key}"))
            .call()
            .ok()?;
        let json: serde_json::Value = resp.into_json().ok()?;
        let arr = json.get("data")?.as_array()?;
        let mut ids: Vec<String> = Vec::new();
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                let low = id.to_lowercase();
                if ![
                    "whisper", "embed", "tts", "dall-e", "image", "moderation", "guard", "rerank",
                ]
                .iter()
                .any(|skip| low.contains(skip))
                {
                    ids.push(id.to_string());
                }
            }
        }
        for kw in ["mini", "flash", "turbo", "fast", "haiku", "kimi", "grok", "instruct"] {
            if let Some(found) = ids.iter().find(|m| m.to_lowercase().contains(kw)) {
                return Some(found.clone());
            }
        }
        ids.into_iter().next()
    }

    fn chat_openai_compatible(
        &self,
        raw_text: &str,
        sys_prompt: &str,
        api_key: &str,
        base_urls: &[String],
        candidates: &[(String, Option<(&str, &str)>)],
        cache_key: &str,
    ) -> Option<String> {
        let mut urls = base_urls.to_vec();
        let mut cands = candidates.to_vec();

        if let Some((cu, cm)) = self.discovered_cache.lock().unwrap().get(cache_key).cloned() {
            urls.retain(|u| u != &cu);
            urls.insert(0, cu);
            cands.retain(|(m, _)| m != &cm);
            cands.insert(0, (cm, None));
        }

        for base_url in &urls {
            let mut auth_failed = false;
            for (model_id, extra) in &cands {
                if model_id.is_empty() {
                    continue;
                }
                let mut body = serde_json::json!({
                    "model": model_id,
                    "temperature": 0.1,
                    "max_tokens": 800,
                    "messages": [
                        { "role": "system", "content": sys_prompt },
                        { "role": "user", "content": format!("<TRANSCRIPT>\n{raw_text}\n</TRANSCRIPT>") }
                    ]
                });
                if let Some((ek, ev)) = extra {
                    body[*ek] = serde_json::Value::String((*ev).to_string());
                }

                match self
                    .agent
                    .post(&format!("{base_url}/chat/completions"))
                    .set("Authorization", &format!("Bearer {api_key}"))
                    .send_json(body)
                {
                    Ok(resp) => {
                        if let Ok(j) = resp.into_json::<serde_json::Value>() {
                            if let Some(txt) = j
                                .get("choices")
                                .and_then(|c| c.get(0))
                                .and_then(|c0| c0.get("message"))
                                .and_then(|m| m.get("content"))
                                .and_then(|t| t.as_str())
                            {
                                let trimmed = txt.trim();
                                if !trimmed.is_empty() {
                                    self.discovered_cache
                                        .lock()
                                        .unwrap()
                                        .insert(cache_key.to_string(), (base_url.clone(), model_id.clone()));
                                    return Some(trimmed.to_string());
                                }
                            }
                        }
                    }
                    Err(ureq::Error::Status(code, _)) if code == 401 || code == 403 => {
                        auth_failed = true;
                        break;
                    }
                    Err(_) => continue,
                }
            }
            if auth_failed {
                continue;
            }
            if let Some(disc) = self.discover_chat_model(base_url, api_key) {
                let body = serde_json::json!({
                    "model": disc,
                    "temperature": 0.1,
                    "max_tokens": 800,
                    "messages": [
                        { "role": "system", "content": sys_prompt },
                        { "role": "user", "content": format!("<TRANSCRIPT>\n{raw_text}\n</TRANSCRIPT>") }
                    ]
                });
                if let Ok(resp) = self
                    .agent
                    .post(&format!("{base_url}/chat/completions"))
                    .set("Authorization", &format!("Bearer {api_key}"))
                    .send_json(body)
                {
                    if let Ok(j) = resp.into_json::<serde_json::Value>() {
                        if let Some(txt) = j
                            .get("choices")
                            .and_then(|c| c.get(0))
                            .and_then(|c0| c0.get("message"))
                            .and_then(|m| m.get("content"))
                            .and_then(|t| t.as_str())
                        {
                            let trimmed = txt.trim();
                            if !trimmed.is_empty() {
                                self.discovered_cache
                                    .lock()
                                    .unwrap()
                                    .insert(cache_key.to_string(), (base_url.clone(), disc));
                                return Some(trimmed.to_string());
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn chat_anthropic(
        &self,
        raw_text: &str,
        sys_prompt: &str,
        api_key: &str,
        custom_model: &str,
    ) -> Result<Option<String>, String> {
        let mut models = vec![
            "claude-haiku-4-5".to_string(),
            "claude-3-5-haiku-latest".to_string(),
            "claude-sonnet-4-5".to_string(),
            "claude-3-7-sonnet-latest".to_string(),
        ];
        if !custom_model.trim().is_empty() {
            models.insert(0, custom_model.trim().to_string());
        }
        if let Some((_, cm)) = self.discovered_cache.lock().unwrap().get("anthropic").cloned() {
            models.insert(0, cm);
        }

        for model_id in models {
            let body = serde_json::json!({
                "model": model_id,
                "max_tokens": 800,
                "temperature": 0.1,
                "system": sys_prompt,
                "messages": [{
                    "role": "user",
                    "content": format!("<TRANSCRIPT>\n{raw_text}\n</TRANSCRIPT>")
                }]
            });
            match self
                .agent
                .post("https://api.anthropic.com/v1/messages")
                .set("x-api-key", api_key)
                .set("anthropic-version", "2023-06-01")
                .send_json(body)
            {
                Ok(resp) => {
                    if let Ok(j) = resp.into_json::<serde_json::Value>() {
                        if let Some(blocks) = j.get("content").and_then(|c| c.as_array()) {
                            let mut txt = String::new();
                            for b in blocks {
                                if b.get("type").and_then(|t| t.as_str()) == Some("text") {
                                    if let Some(t) = b.get("text").and_then(|x| x.as_str()) {
                                        txt.push_str(t);
                                    }
                                }
                            }
                            let trimmed = txt.trim().to_string();
                            if !trimmed.is_empty() {
                                self.discovered_cache
                                    .lock()
                                    .unwrap()
                                    .insert("anthropic".to_string(), ("anthropic".to_string(), model_id));
                                return Ok(Some(trimmed));
                            }
                        }
                    }
                }
                Err(ureq::Error::Status(code, _)) if code == 401 || code == 403 => {
                    return Err("Invalid Anthropic Claude API key".to_string());
                }
                Err(_) => continue,
            }
        }
        Ok(None)
    }

    fn polish_with_provider(
        &self,
        raw_text: &str,
        cfg: &AppConfig,
        provider: &str,
        api_key: &str,
    ) -> Result<String, String> {
        if raw_text.is_empty() {
            return Ok(String::new());
        }
        if cfg.language != "hinglish"
            && (cfg.style_mode == "raw" || (!cfg.remove_fillers && !cfg.smart_formatting))
        {
            return Ok(raw_text.to_string());
        }

        self.emit_status("Polishing…");
        let sys_prompt = build_llm_cleanup_system_prompt(
            cfg.remove_fillers,
            cfg.smart_formatting,
            &cfg.style_mode,
            &cfg.custom_dictionary,
            &cfg.language,
        );

        let cleaned = if provider == "anthropic" {
            self.chat_anthropic(raw_text, &sys_prompt, api_key, &cfg.custom_model)?
        } else if provider == "custom" {
            let base = cfg
                .custom_base_url
                .trim()
                .trim_end_matches('/')
                .to_string();
            let base = if base.is_empty() {
                "https://openrouter.ai/api/v1".to_string()
            } else {
                base
            };
            let cands = if !cfg.custom_model.trim().is_empty() {
                vec![(cfg.custom_model.trim().to_string(), None)]
            } else {
                vec![
                    ("openai/gpt-4o-mini".to_string(), None),
                    ("deepseek-chat".to_string(), None),
                ]
            };
            self.chat_openai_compatible(
                raw_text,
                &sys_prompt,
                api_key,
                &[base.clone()],
                &cands,
                &format!("custom:{base}"),
            )
        } else if let Some(spec) = openai_compat_spec(provider) {
            let urls: Vec<String> = spec.base_urls.iter().map(|s| s.to_string()).collect();
            let mut cands: Vec<(String, Option<(&str, &str)>)> = spec
                .models
                .iter()
                .map(|(m, e)| (m.to_string(), *e))
                .collect();
            if !cfg.custom_model.trim().is_empty() && provider != "groq" {
                cands.insert(0, (cfg.custom_model.trim().to_string(), None));
            }
            self.chat_openai_compatible(raw_text, &sys_prompt, api_key, &urls, &cands, provider)
        } else {
            None
        };

        if let Some(c) = cleaned {
            return Ok(Self::postprocess_output(&c, cfg));
        }
        Ok(clean_text_locally(
            raw_text,
            cfg.remove_fillers,
            cfg.smart_formatting,
            &cfg.style_mode,
            &cfg.custom_dictionary,
            &cfg.language,
        ))
    }

    fn stt_hybrid_raw(
        &self,
        samples: &[f32],
        wav_bytes: &[u8],
        cfg: &AppConfig,
    ) -> Result<String, String> {
        let gk = cfg.get_api_key(Some("groq"));
        if !gk.is_empty() {
            if let Ok(r) = self.stt_groq_whisper(wav_bytes, cfg, &gk) {
                return Ok(r);
            }
        }
        let ok = cfg.get_api_key(Some("openai"));
        if !ok.is_empty() {
            if let Ok(r) = self.stt_openai_whisper(wav_bytes, cfg, &ok) {
                return Ok(r);
            }
        }
        self.transcribe_local_raw(samples, cfg)
    }

    pub fn process_audio(
        &self,
        samples: &[f32],
        wav_bytes: &[u8],
        cfg: &AppConfig,
    ) -> Result<TranscriptionResult, String> {
        let t0 = Instant::now();
        let (raw_text, final_text, mut mode_used) = if cfg.engine_mode == "cloud" {
            let prov = cfg.cloud_provider.as_str();
            let key = cfg.get_api_key(Some(prov));
            let spec = provider_spec(prov);
            if key.is_empty() {
                return Err(format!("Missing {} API key", spec.label));
            }
            match prov {
                "gemini" => {
                    let (r, f) = self.transcribe_gemini(wav_bytes, cfg, &key)?;
                    (r, f, "Cloud (Gemini)".to_string())
                }
                "groq" => {
                    let r = self.stt_groq_whisper(wav_bytes, cfg, &key)?;
                    let f = self.polish_with_provider(&r, cfg, "groq", &key)?;
                    (r, f, "Cloud (Groq)".to_string())
                }
                "openai" => {
                    let r = self.stt_openai_whisper(wav_bytes, cfg, &key)?;
                    let f = self.polish_with_provider(&r, cfg, "openai", &key)?;
                    (r, f, "Cloud (OpenAI)".to_string())
                }
                _ => {
                    let r = self.stt_hybrid_raw(samples, wav_bytes, cfg)?;
                    let f = self.polish_with_provider(&r, cfg, prov, &key)?;
                    (r, f, format!("Cloud ({})", spec.label))
                }
            }
        } else {
            let raw = self.transcribe_local_raw(samples, cfg)?;
            let fin = if raw.is_empty() {
                String::new()
            } else {
                clean_text_locally(
                    &raw,
                    cfg.remove_fillers,
                    cfg.smart_formatting,
                    &cfg.style_mode,
                    &cfg.custom_dictionary,
                    &cfg.language,
                )
            };
            let tag = find_model_spec(&cfg.local_model_size)
                .map(|s| s.label)
                .unwrap_or(&cfg.local_model_size);
            (raw, fin, format!("Local ({tag}/CPU)"))
        };

        if cfg.language == "hinglish" && !final_text.is_empty() {
            mode_used = format!("{mode_used} • Hinglish");
        }

        Ok(TranscriptionResult {
            raw_text,
            final_text,
            mode_used,
            latency_ms: t0.elapsed().as_millis() as u64,
        })
    }
}
