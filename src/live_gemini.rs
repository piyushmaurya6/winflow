use crate::cleaner::{contains_devanagari, transliterate_devanagari_to_hinglish};
use crate::config::AppConfig;
use crate::injector::{is_modifier_held, type_text_at_cursor};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use native_tls::{TlsConnector, TlsStream};
use once_cell::sync::Lazy;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const GEMINI_WS_HOST: &str = "generativelanguage.googleapis.com";
const GEMINI_WS_PATH: &str =
    "/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

const LIVE_MODEL_CANDIDATES: &[(&str, &str)] = &[
    ("models/gemini-3.5-transcribe-live", "transcribe"),
    ("models/gemini-transcribe-live-1", "transcribe"),
    ("models/gemini-2.5-flash-native-audio-latest", "native_audio"),
];

static LAST_WORKING_MODEL: Lazy<Mutex<HashMap<String, (String, String)>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

static PURE_FILLERS: &[&str] = &[
    "um", "umm", "ummm", "uh", "uhh", "uhhh", "erm", "er", "hmm", "hmmm", "ah", "ahh",
];
static MULTI_WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[ \t]+").unwrap());
static NL_PARA_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\s*\bnew paragraph\b\s*[.,]?\s*").unwrap());
static NL_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\s*\bnew line\b\s*[.,]?\s*").unwrap());

fn build_live_system_instruction(cfg: &AppConfig) -> String {
    let mut parts = Vec::new();
    match cfg.language.as_str() {
        "hinglish" => parts.push(
            "Transcribe speech in natural Hinglish using ONLY standard English/Latin letters (like Apna, Bhai, Kaam, Jaldi). Never output Devanagari script.".to_string(),
        ),
        "hi" => parts.push("Transcribe speech accurately in Hindi (Devanagari script).".to_string()),
        "en" => parts.push("Transcribe speech accurately in English.".to_string()),
        _ => parts.push("Transcribe speech accurately in the spoken language.".to_string()),
    }
    let terms = cfg.custom_dictionary.trim();
    if !terms.is_empty() {
        parts.push(format!("Preferred spellings: {terms}."));
    }
    parts.join(" ")
}

fn pseudo_rand_bytes<const N: usize>(seed_salt: u64) -> [u8; N] {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E3779B97F4A7C15);
    let mut x = nanos ^ seed_salt.wrapping_mul(0xBF58476D1CE4E5B9) ^ 0x94D049BB133111EB;
    let mut out = [0u8; N];
    for b in &mut out {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *b = (x.wrapping_mul(0x2545F4914F6CDD1D) >> 56) as u8;
    }
    out
}

struct Rfc6455TlsClient {
    stream: TlsStream<TcpStream>,
    buf: Vec<u8>,
    closed: bool,
    mask_seq: u64,
}

impl Rfc6455TlsClient {
    fn connect(host: &str, path: &str, timeout: Duration) -> Result<Self, String> {
        let addr = (host, 443)
            .to_socket_addrs()
            .map_err(|e| format!("DNS error: {e}"))?
            .next()
            .ok_or_else(|| "DNS empty".to_string())?;
        let tcp = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| format!("TCP connect failed: {e}"))?;
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));

        let connector = TlsConnector::new().map_err(|e| format!("TLS init error: {e}"))?;
        let mut tls = connector
            .connect(host, tcp)
            .map_err(|e| format!("TLS handshake failed: {e}"))?;

        let key = B64.encode(pseudo_rand_bytes::<16>(0xA5A5));
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        tls.write_all(req.as_bytes())
            .map_err(|e| format!("WS send error: {e}"))?;
        tls.flush().ok();

        let mut buf = Vec::with_capacity(8192);
        let mut tmp = [0u8; 4096];
        let sep_pos = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            let n = tls
                .read(&mut tmp)
                .map_err(|e| format!("WS handshake read failed: {e}"))?;
            if n == 0 {
                return Err("WS handshake EOF".to_string());
            }
            buf.extend_from_slice(&tmp[..n]);
        };

        let hdr_str = String::from_utf8_lossy(&buf[..sep_pos]);
        let first_line = hdr_str.lines().next().unwrap_or("");
        if !first_line.contains("101") {
            return Err(format!("WS handshake rejected: {first_line}"));
        }
        buf.drain(..sep_pos + 4);

        // Short poll read timeout so single thread multiplexes writes & reads cleanly
        let _ = tls
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(25)));

        Ok(Self {
            stream: tls,
            buf,
            closed: false,
            mask_seq: 1,
        })
    }

    fn send_frame(&mut self, opcode: u8, data: &[u8]) -> Result<(), String> {
        if self.closed {
            return Err("WS closed".to_string());
        }
        self.mask_seq = self.mask_seq.wrapping_add(1);
        let mask = pseudo_rand_bytes::<4>(self.mask_seq);
        let mut frame = Vec::with_capacity(14 + data.len());
        frame.push(0x80 | opcode);
        let n = data.len();
        if n < 126 {
            frame.push(0x80 | (n as u8));
        } else if n < 65536 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(n as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(n as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, &b) in data.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }
        self.stream
            .write_all(&frame)
            .map_err(|e| format!("WS write error: {e}"))?;
        let _ = self.stream.flush();
        Ok(())
    }

    fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(0x1, text.as_bytes())
    }

    fn fill_until(&mut self, needed: usize, deadline: Instant) -> Result<bool, String> {
        let mut tmp = [0u8; 8192];
        while self.buf.len() < needed {
            if self.closed {
                return Err("WS closed".to_string());
            }
            match self.stream.read(&mut tmp) {
                Ok(0) => {
                    self.closed = true;
                    return Err("WS EOF".to_string());
                }
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(ref e)
                    if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut =>
                {
                    if Instant::now() >= deadline {
                        return Ok(false);
                    }
                }
                Err(e) => {
                    self.closed = true;
                    return Err(format!("WS read error: {e}"));
                }
            }
        }
        Ok(true)
    }

    fn recv_msg(&mut self, timeout: Duration) -> Result<Option<(String, String)>, String> {
        let deadline = Instant::now() + timeout;
        if !self.fill_until(2, deadline)? {
            return Ok(None);
        }

        let mut fragments: Vec<u8> = Vec::new();
        loop {
            let b1 = self.buf[0];
            let b2 = self.buf[1];
            self.buf.drain(..2);

            let fin = (b1 & 0x80) != 0;
            let op = b1 & 0x0F;
            let masked = (b2 & 0x80) != 0;
            let mut len = (b2 & 0x7F) as usize;

            let body_deadline = Instant::now() + Duration::from_secs(4);
            if len == 126 {
                if !self.fill_until(2, body_deadline)? {
                    return Err("WS frame header timeout".to_string());
                }
                len = u16::from_be_bytes([self.buf[0], self.buf[1]]) as usize;
                self.buf.drain(..2);
            } else if len == 127 {
                if !self.fill_until(8, body_deadline)? {
                    return Err("WS frame header timeout".to_string());
                }
                let mut arr = [0u8; 8];
                arr.copy_from_slice(&self.buf[..8]);
                len = u64::from_be_bytes(arr) as usize;
                self.buf.drain(..8);
            }

            let mut mask_key = [0u8; 4];
            if masked {
                if !self.fill_until(4, body_deadline)? {
                    return Err("WS mask timeout".to_string());
                }
                mask_key.copy_from_slice(&self.buf[..4]);
                self.buf.drain(..4);
            }

            if len > 0 {
                if !self.fill_until(len, body_deadline)? {
                    return Err("WS payload timeout".to_string());
                }
            }
            let mut payload: Vec<u8> = self.buf.drain(..len).collect();
            if masked {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= mask_key[i & 3];
                }
            }

            if op == 0x8 {
                self.closed = true;
                let code = if payload.len() >= 2 {
                    u16::from_be_bytes([payload[0], payload[1]])
                } else {
                    0
                };
                let reason = if payload.len() > 2 {
                    String::from_utf8_lossy(&payload[2..]).into_owned()
                } else {
                    String::new()
                };
                return Ok(Some(("CLOSE".to_string(), format!("{code}:{reason}"))));
            }
            if op == 0x9 {
                let _ = self.send_frame(0xA, &payload);
                if !self.fill_until(2, deadline)? {
                    return Ok(None);
                }
                continue;
            }
            if op == 0xA {
                if !self.fill_until(2, deadline)? {
                    return Ok(None);
                }
                continue;
            }

            fragments.extend_from_slice(&payload);
            if fin {
                let s = String::from_utf8_lossy(&fragments).into_owned();
                return Ok(Some(("MSG".to_string(), s)));
            }
            if !self.fill_until(2, body_deadline)? {
                return Err("WS continuation timeout".to_string());
            }
        }
    }

    fn close(&mut self) {
        if self.closed {
            return;
        }
        let code = 1000u16.to_be_bytes();
        let _ = self.send_frame(0x8, &code);
        self.closed = true;
        let _ = self.stream.shutdown();
    }
}

pub struct LiveTranscriptAccumulator {
    pub language: String,
    pub remove_fillers: bool,
    pub smart_formatting: bool,
    pub style_mode: String,
    prev_tokens: Vec<String>,
    emitted_norm: Vec<String>,
    full_parts: Vec<String>,
    last_char: Option<char>,
    utterance_started: bool,
    delta_buf: String,
}

impl LiveTranscriptAccumulator {
    pub fn new(language: &str, remove_fillers: bool, smart_formatting: bool, style_mode: &str) -> Self {
        Self {
            language: language.to_string(),
            remove_fillers,
            smart_formatting,
            style_mode: style_mode.to_string(),
            prev_tokens: Vec::new(),
            emitted_norm: Vec::new(),
            full_parts: Vec::new(),
            last_char: None,
            utterance_started: false,
            delta_buf: String::new(),
        }
    }

    pub fn full_text(&self) -> String {
        self.full_parts.join("").trim().to_string()
    }

    fn token_key(tok: &str) -> String {
        tok.trim_matches(|c: char| ".,!?;:'\"()[]-—…।".contains(c))
            .to_lowercase()
    }

    fn is_closing_punct(c: char) -> bool {
        ".,!?;:)]}%”’".contains(c)
    }

    fn normalize_for_lang(&self, text: &str) -> String {
        let mut out = text.trim().to_string();
        if out.is_empty() {
            return out;
        }
        if self.language == "hinglish" && contains_devanagari(&out) {
            out = transliterate_devanagari_to_hinglish(&out);
        }
        MULTI_WS_RE.replace_all(&out, " ").trim().to_string()
    }

    fn format_new_tokens(&mut self, tokens: &[String]) -> String {
        if tokens.is_empty() {
            return String::new();
        }
        let mut raw_piece = tokens.join(" ");
        if self.smart_formatting && self.style_mode != "raw" {
            raw_piece = NL_PARA_RE.replace_all(&raw_piece, "\n\n").into_owned();
            raw_piece = NL_LINE_RE.replace_all(&raw_piece, "\n").into_owned();
        }

        let mut out_chunks: Vec<String> = Vec::new();
        let mut cur = String::new();
        let mut in_nl = false;
        let mut segments: Vec<String> = Vec::new();
        for ch in raw_piece.chars() {
            let is_n = ch == '\n';
            if !cur.is_empty() && is_n != in_nl {
                segments.push(std::mem::take(&mut cur));
            }
            in_nl = is_n;
            cur.push(ch);
        }
        if !cur.is_empty() {
            segments.push(cur);
        }

        for seg in segments {
            if seg.starts_with('\n') {
                if let Some(last) = out_chunks.last_mut() {
                    while last.ends_with(' ') {
                        last.pop();
                    }
                }
                out_chunks.push(seg);
                self.last_char = Some('\n');
                self.utterance_started = false;
                continue;
            }

            let mut filtered: Vec<String> = Vec::new();
            for w in seg.split_whitespace() {
                let k = Self::token_key(w);
                if self.remove_fillers && self.style_mode != "raw" && PURE_FILLERS.contains(&k.as_str()) {
                    continue;
                }
                filtered.push(w.to_string());
            }
            if filtered.is_empty() {
                continue;
            }

            if !self.utterance_started {
                let mut chs = filtered[0].chars();
                if let Some(f) = chs.next() {
                    if f.is_lowercase() {
                        filtered[0] = f.to_uppercase().collect::<String>() + chs.as_str();
                    }
                }
            }
            self.utterance_started = true;

            let mut piece = filtered.join(" ");
            let first_ch = piece.chars().next().unwrap_or(' ');
            if let Some(lc) = self.last_char {
                if !lc.is_whitespace() && !Self::is_closing_punct(first_ch) {
                    piece.insert(0, ' ');
                }
            }
            self.last_char = piece.chars().last();
            out_chunks.push(piece);
        }

        let emitted = out_chunks.join("");
        if !emitted.is_empty() {
            self.full_parts.push(emitted.clone());
        }
        emitted
    }

    pub fn feed_interim(&mut self, text: &str) -> String {
        let norm = self.normalize_for_lang(text);
        if norm.is_empty() {
            return String::new();
        }
        let curr_tokens: Vec<String> = norm.split_whitespace().map(|s| s.to_string()).collect();
        if curr_tokens.is_empty() {
            return String::new();
        }

        let mut agree_len = 0usize;
        for (a, b) in self.prev_tokens.iter().zip(curr_tokens.iter()) {
            let ka = Self::token_key(a);
            let kb = Self::token_key(b);
            if (!ka.is_empty() && ka == kb) || a.eq_ignore_ascii_case(b) {
                agree_len += 1;
            } else {
                break;
            }
        }

        let prev_keys: Vec<String> = self.prev_tokens.iter().map(|t| Self::token_key(t)).collect();
        let curr_keys: Vec<String> = curr_tokens.iter().map(|t| Self::token_key(t)).collect();
        let confirmed_len = if !self.prev_tokens.is_empty() && curr_keys == prev_keys {
            curr_tokens.len()
        } else {
            agree_len.min(curr_tokens.len().saturating_sub(1))
        };

        self.prev_tokens = curr_tokens.clone();
        let already = self.emitted_norm.len();
        if confirmed_len <= already {
            return String::new();
        }

        let new_tokens = &curr_tokens[already..confirmed_len];
        for t in new_tokens {
            self.emitted_norm.push(Self::token_key(t));
        }
        self.format_new_tokens(new_tokens)
    }

    pub fn feed_final(&mut self, text: &str) -> String {
        let norm = self.normalize_for_lang(text);
        if norm.is_empty() {
            self.prev_tokens.clear();
            self.emitted_norm.clear();
            self.utterance_started = false;
            return String::new();
        }

        let final_tokens: Vec<String> = norm.split_whitespace().map(|s| s.to_string()).collect();
        let final_keys: Vec<String> = final_tokens.iter().map(|t| Self::token_key(t)).collect();
        let mut matched = 0usize;

        if !self.emitted_norm.is_empty() {
            for (a, b) in self.emitted_norm.iter().zip(final_keys.iter()) {
                if a == b {
                    matched += 1;
                } else {
                    break;
                }
            }
            if matched < self.emitted_norm.len() {
                let last_em = &self.emitted_norm[self.emitted_norm.len() - 1];
                let s_start = self.emitted_norm.len().saturating_sub(3);
                let s_end = (self.emitted_norm.len() + 3).min(final_keys.len());
                let mut anchored = false;
                if s_end > s_start {
                    for idx in (s_start..s_end).rev() {
                        if &final_keys[idx] == last_em {
                            matched = idx + 1;
                            anchored = true;
                            break;
                        }
                    }
                }
                if !anchored {
                    matched = self.emitted_norm.len().min(final_tokens.len());
                }
            }
        }

        let emitted = self.format_new_tokens(&final_tokens[matched..]);
        self.prev_tokens.clear();
        self.emitted_norm.clear();
        self.utterance_started = false;
        emitted
    }

    pub fn feed_delta(&mut self, chunk: &str) -> String {
        if chunk.is_empty() {
            return String::new();
        }
        self.delta_buf.push_str(chunk);
        if let Some(last_ws) = self.delta_buf.rfind(char::is_whitespace) {
            let split_at = last_ws + self.delta_buf[last_ws..].chars().next().unwrap().len_utf8();
            let ready = self.delta_buf[..split_at].to_string();
            self.delta_buf = self.delta_buf[split_at..].to_string();
            let norm = self.normalize_for_lang(&ready);
            if norm.is_empty() {
                return String::new();
            }
            let toks: Vec<String> = norm.split_whitespace().map(|s| s.to_string()).collect();
            return self.format_new_tokens(&toks);
        }
        String::new()
    }

    pub fn flush_delta(&mut self) -> String {
        if self.delta_buf.trim().is_empty() {
            self.delta_buf.clear();
            return String::new();
        }
        let raw = std::mem::take(&mut self.delta_buf);
        let norm = self.normalize_for_lang(&raw);
        if norm.is_empty() {
            return String::new();
        }
        let toks: Vec<String> = norm.split_whitespace().map(|s| s.to_string()).collect();
        self.format_new_tokens(&toks)
    }
}

pub struct GeminiLiveSession {
    audio_tx: mpsc::Sender<Option<Vec<u8>>>,
    typing_tx: mpsc::Sender<Option<String>>,
    cancelled: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    full_text_out: Arc<Mutex<String>>,
    model_used_out: Arc<Mutex<String>>,
    error_out: Arc<Mutex<Option<String>>>,
    worker_handle: Mutex<Option<thread::JoinHandle<()>>>,
    typer_handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl GeminiLiveSession {
    pub fn start(
        api_key: String,
        cfg: AppConfig,
        on_typed: Option<Arc<dyn Fn(&str) + Send + Sync>>,
    ) -> Arc<Self> {
        let (audio_tx, audio_rx) = mpsc::channel::<Option<Vec<u8>>>();
        let (typing_tx, typing_rx) = mpsc::channel::<Option<String>>();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopping = Arc::new(AtomicBool::new(false));
        let full_text_out = Arc::new(Mutex::new(String::new()));
        let model_used_out = Arc::new(Mutex::new(String::new()));
        let error_out = Arc::new(Mutex::new(None));

        let cancel_typer = cancelled.clone();
        let typer_h = thread::Builder::new()
            .name("WinFlow-LiveTyper".to_string())
            .spawn(move || {
                let mut pending = String::new();
                let use_real_input = on_typed.is_none();
                while !cancel_typer.load(Ordering::Relaxed) {
                    match typing_rx.recv_timeout(Duration::from_millis(25)) {
                        Ok(Some(chunk)) => pending.push_str(&chunk),
                        Ok(None) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                    if pending.is_empty() {
                        continue;
                    }
                    if use_real_input && is_modifier_held() {
                        continue;
                    }
                    let chunk = std::mem::take(&mut pending);
                    if let Some(ref cb) = on_typed {
                        cb(&chunk);
                    } else {
                        type_text_at_cursor(&chunk, false);
                    }
                }
                if !cancel_typer.load(Ordering::Relaxed) && !pending.is_empty() {
                    if use_real_input {
                        let dl = Instant::now() + Duration::from_millis(550);
                        while Instant::now() < dl && is_modifier_held() {
                            thread::sleep(Duration::from_millis(15));
                        }
                    }
                    if let Some(ref cb) = on_typed {
                        cb(&pending);
                    } else {
                        type_text_at_cursor(&pending, false);
                    }
                }
            })
            .ok();

        let cancel_w = cancelled.clone();
        let full_w = full_text_out.clone();
        let model_w = model_used_out.clone();
        let err_w = error_out.clone();
        let typing_tx_w = typing_tx.clone();

        let worker_h = thread::Builder::new()
            .name("WinFlow-GeminiLive".to_string())
            .spawn(move || {
                let mut acc = LiveTranscriptAccumulator::new(
                    &cfg.language,
                    cfg.remove_fillers,
                    cfg.smart_formatting,
                    &cfg.style_mode,
                );
                let res = Self::run_ws_loop(
                    &api_key,
                    &cfg,
                    &mut acc,
                    audio_rx,
                    &typing_tx_w,
                    &cancel_w,
                    &model_w,
                );
                if let Err(e) = res {
                    if !cancel_w.load(Ordering::Relaxed) {
                        *err_w.lock().unwrap() = Some(e);
                    }
                }
                let tail = acc.flush_delta();
                if !tail.is_empty() {
                    let _ = typing_tx_w.send(Some(tail));
                }
                *full_w.lock().unwrap() = acc.full_text();
            })
            .ok();

        Arc::new(Self {
            audio_tx,
            typing_tx,
            cancelled,
            stopping,
            full_text_out,
            model_used_out,
            error_out,
            worker_handle: Mutex::new(worker_h),
            typer_handle: Mutex::new(typer_h),
        })
    }

    fn candidate_order(api_key: &str) -> Vec<(String, String)> {
        let mut hasher = Sha256::new();
        hasher.update(api_key.as_bytes());
        let key_hash = format!("{:x}", hasher.finalize())[..12].to_string();

        let mut ordered: Vec<(String, String)> = LIVE_MODEL_CANDIDATES
            .iter()
            .map(|(m, p)| (m.to_string(), p.to_string()))
            .collect();

        if let Some(cached) = LAST_WORKING_MODEL.lock().unwrap().get(&key_hash).cloned() {
            if let Some(pos) = ordered.iter().position(|x| x == &cached) {
                ordered.remove(pos);
                ordered.insert(0, cached);
            }
        }
        ordered
    }

    fn connect_ws(
        api_key: &str,
        cfg: &AppConfig,
        cancelled: &AtomicBool,
    ) -> Result<(Rfc6455TlsClient, String, String), String> {
        let path = format!("{GEMINI_WS_PATH}?key={}", api_key.trim());
        let sys_instr = build_live_system_instruction(cfg);
        let mut hasher = Sha256::new();
        hasher.update(api_key.as_bytes());
        let key_hash = format!("{:x}", hasher.finalize())[..12].to_string();

        let mut last_err = "Could not connect to Gemini Live".to_string();
        for (model_id, protocol) in Self::candidate_order(api_key) {
            if cancelled.load(Ordering::Relaxed) {
                return Err("Cancelled".to_string());
            }
            match Rfc6455TlsClient::connect(GEMINI_WS_HOST, &path, Duration::from_secs(6)) {
                Ok(mut ws) => {
                    let setup_json = if protocol == "transcribe" {
                        serde_json::json!({
                            "setup": {
                                "model": model_id,
                                "inputAudioTranscription": {},
                                "systemInstruction": { "parts": [{ "text": sys_instr }] }
                            }
                        })
                    } else {
                        serde_json::json!({
                            "setup": {
                                "model": model_id,
                                "generationConfig": { "responseModalities": ["AUDIO"] },
                                "inputAudioTranscription": {},
                                "systemInstruction": { "parts": [{ "text": "Do not speak or reply. Remain silent." }] }
                            }
                        })
                    };
                    if let Err(e) = ws.send_text(&setup_json.to_string()) {
                        last_err = e;
                        ws.close();
                        continue;
                    }
                    match ws.recv_msg(Duration::from_secs(5)) {
                        Ok(Some((kind, payload))) if kind == "MSG" => {
                            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&payload) {
                                if v.get("setupComplete").is_some() {
                                    LAST_WORKING_MODEL
                                        .lock()
                                        .unwrap()
                                        .insert(key_hash, (model_id.clone(), protocol.clone()));
                                    return Ok((ws, model_id, protocol));
                                }
                            }
                            last_err = format!("{model_id}: unexpected handshake response");
                            ws.close();
                        }
                        Ok(other) => {
                            last_err = format!("{model_id}: handshake closed ({other:?})");
                            ws.close();
                        }
                        Err(e) => {
                            last_err = e;
                            ws.close();
                        }
                    }
                }
                Err(e) => last_err = e,
            }
        }
        Err(last_err)
    }

    fn send_audio_chunk(ws: &mut Rfc6455TlsClient, pcm: &[u8]) -> Result<(), String> {
        let b64 = B64.encode(pcm);
        let msg = serde_json::json!({
            "realtimeInput": {
                "audio": {
                    "mimeType": "audio/pcm;rate=16000",
                    "data": b64
                }
            }
        });
        ws.send_text(&msg.to_string())
    }

    fn handle_server_payload(
        payload: &str,
        protocol: &str,
        acc: &mut LiveTranscriptAccumulator,
        typing_tx: &mpsc::Sender<Option<String>>,
    ) -> bool {
        let v: serde_json::Value = match serde_json::from_str(payload) {
            Ok(val) => val,
            Err(_) => return false,
        };
        if let Some(sc) = v.get("serverContent") {
            if protocol == "transcribe" {
                if let Some(txt) = sc
                    .get("interimInputTranscription")
                    .and_then(|o| o.get("text"))
                    .and_then(|t| t.as_str())
                {
                    if !txt.is_empty() {
                        let d = acc.feed_interim(txt);
                        if !d.is_empty() {
                            let _ = typing_tx.send(Some(d));
                        }
                    }
                }
            }
            if let Some(txt) = sc
                .get("inputTranscription")
                .and_then(|o| o.get("text"))
                .and_then(|t| t.as_str())
            {
                if !txt.is_empty() {
                    let d = if protocol == "transcribe" {
                        acc.feed_final(txt)
                    } else {
                        acc.feed_delta(txt)
                    };
                    if !d.is_empty() {
                        let _ = typing_tx.send(Some(d));
                    }
                }
            }
            if sc.get("generationComplete").and_then(|b| b.as_bool()).unwrap_or(false) {
                return true;
            }
        }
        v.get("voiceActivity")
            .and_then(|va| va.get("type"))
            .and_then(|t| t.as_str())
            == Some("ACTIVITY_END")
    }

    fn run_ws_loop(
        api_key: &str,
        cfg: &AppConfig,
        acc: &mut LiveTranscriptAccumulator,
        audio_rx: mpsc::Receiver<Option<Vec<u8>>>,
        typing_tx: &mpsc::Sender<Option<String>>,
        cancelled: &AtomicBool,
        model_out: &Mutex<String>,
    ) -> Result<(), String> {
        let (mut ws, model_id, protocol) = Self::connect_ws(api_key, cfg, cancelled)?;
        *model_out.lock().unwrap() = model_id;

        let mut pending: Vec<u8> = Vec::with_capacity(32000);
        let mut got_stop = false;
        let mut stream_ended = false;
        let mut last_send = Instant::now();
        let mut end_deadline: Option<Instant> = None;
        let mut settle_until: Option<Instant> = None;

        while !cancelled.load(Ordering::Relaxed) {
            if !got_stop {
                while let Ok(item) = audio_rx.try_recv() {
                    match item {
                        Some(bytes) => pending.extend_from_slice(&bytes),
                        None => {
                            got_stop = true;
                            break;
                        }
                    }
                }
            }

            if !pending.is_empty()
                && (got_stop || pending.len() >= 3200 || last_send.elapsed() >= Duration::from_millis(100))
            {
                if got_stop {
                    for ch in pending.chunks(16000) {
                        Self::send_audio_chunk(&mut ws, ch)?;
                    }
                    pending.clear();
                } else {
                    Self::send_audio_chunk(&mut ws, &pending)?;
                    pending.clear();
                }
                last_send = Instant::now();
            }

            if got_stop && !stream_ended {
                let silence = vec![0u8; 10240];
                Self::send_audio_chunk(&mut ws, &silence)?;
                ws.send_text(r#"{"realtimeInput":{"audioStreamEnd":true}}"#)?;
                stream_ended = true;
                end_deadline = Some(Instant::now() + Duration::from_millis(2400));
            }

            match ws.recv_msg(Duration::from_millis(25)) {
                Ok(Some((kind, payload))) => {
                    if kind == "CLOSE" {
                        break;
                    }
                    if kind == "MSG" {
                        let done = Self::handle_server_payload(&payload, &protocol, acc, typing_tx);
                        if stream_ended && done {
                            let cap = Instant::now() + Duration::from_millis(150);
                            settle_until = Some(match (settle_until, end_deadline) {
                                (Some(s), Some(ed)) => s.min(cap).min(ed),
                                (None, Some(ed)) => cap.min(ed),
                                _ => cap,
                            });
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    ws.close();
                    if stream_ended && !acc.full_text().is_empty() {
                        return Ok(());
                    }
                    return Err(e);
                }
            }

            if stream_ended {
                let cutoff = settle_until.or(end_deadline).unwrap_or_else(Instant::now);
                if Instant::now() >= cutoff {
                    break;
                }
            }
        }

        ws.close();
        Ok(())
    }

    pub fn push_pcm16(&self, pcm: &[u8]) {
        if !self.cancelled.load(Ordering::Relaxed)
            && !self.stopping.load(Ordering::Relaxed)
            && !pcm.is_empty()
        {
            let _ = self.audio_tx.send(Some(pcm.to_vec()));
        }
    }

    pub fn finish_and_flush(&self) -> (String, Option<String>, String) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.audio_tx.send(None);
        if let Some(h) = self.worker_handle.lock().unwrap().take() {
            let _ = h.join();
        }
        let _ = self.typing_tx.send(None);
        if let Some(h) = self.typer_handle.lock().unwrap().take() {
            let _ = h.join();
        }
        let txt = self.full_text_out.lock().unwrap().clone();
        let err = self.error_out.lock().unwrap().clone();
        let mdl = self.model_used_out.lock().unwrap().clone();
        (txt, err, mdl)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.audio_tx.send(None);
        let _ = self.typing_tx.send(None);
    }
}
