use crate::cleaner::is_hallucination;
use crate::config::models_dir;
use crate::models::get_model_snapshot_dir;
use once_cell::sync::OnceCell;
use ort::environment::Environment;
use ort::session::{Session, SessionInputValue};
use ort::value::{DynValue, Tensor, ValueType};
use std::borrow::Cow;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

static NEMO128_BYTES: &[u8] = include_bytes!("../../assets/onnx_preprocessors/nemo128.onnx");
static WHISPER80_BYTES: &[u8] = include_bytes!("../../assets/onnx_preprocessors/whisper80.onnx");
static WHISPER128_BYTES: &[u8] = include_bytes!("../../assets/onnx_preprocessors/whisper128.onnx");

static ORT_ENV: OnceCell<Result<Environment, String>> = OnceCell::new();

fn find_onnxruntime_dll() -> Option<PathBuf> {
    if let Ok(custom) = env::var("ORT_DYLIB_PATH") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [
                dir.join("onnxruntime.dll"),
                dir.join("runtime").join("onnxruntime.dll"),
            ] {
                if cand.is_file() {
                    return Some(cand);
                }
            }
            // Dev / repo fallback next to .venv
            for anc in dir.ancestors().take(5) {
                let venv_dll = anc
                    .join(".venv")
                    .join("Lib")
                    .join("site-packages")
                    .join("onnxruntime")
                    .join("capi")
                    .join("onnxruntime.dll");
                if venv_dll.is_file() {
                    return Some(venv_dll);
                }
            }
        }
    }
    let sys_cand = PathBuf::from(r"C:\Windows\System32\onnxruntime.dll");
    if sys_cand.is_file() {
        return Some(sys_cand);
    }
    None
}

pub fn get_ort_env() -> Result<&'static Environment, String> {
    let res = ORT_ENV.get_or_init(|| {
        let dll = find_onnxruntime_dll()
            .ok_or_else(|| "onnxruntime.dll not found alongside WinFlow.exe".to_string())?;
        let builder = ort::init_from(&dll).map_err(|e| format!("ORT load error: {e}"))?;
        builder.build().map_err(|e| format!("ORT env init error: {e}"))
    });
    match res {
        Ok(env) => Ok(env),
        Err(e) => Err(e.clone()),
    }
}

fn cpu_thread_count() -> usize {
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    logical.saturating_sub(1).clamp(2, 6)
}

// ============================================================================
// 1. NVIDIA Parakeet TDT 0.6B v3 INT8 ONNX Runner
// ============================================================================

pub struct ParakeetTdtModel {
    preprocessor: Session,
    encoder: Session,
    decoder_joint: Session,
    vocab: Vec<String>,
    vocab_size: usize,
    blank_idx: i32,
    max_tokens_per_step: usize,
    state1_shape: [usize; 3],
    state2_shape: [usize; 3],
}

impl ParakeetTdtModel {
    pub fn load(snap_dir: &Path) -> Result<Self, String> {
        let env = get_ort_env()?;
        let threads = cpu_thread_count();

        let pre_path = snap_dir.join("nemo128.onnx");
        let preprocessor = if pre_path.is_file() {
            Session::builder(env)
                .map_err(|e| e.to_string())?
                .with_intra_threads(2)
                .map_err(|e| e.to_string())?
                .commit_from_file(&pre_path)
                .map_err(|e| format!("Parakeet preprocessor error: {e}"))?
        } else {
            Session::builder(env)
                .map_err(|e| e.to_string())?
                .with_intra_threads(2)
                .map_err(|e| e.to_string())?
                .commit_from_memory(NEMO128_BYTES)
                .map_err(|e| format!("Embedded nemo128 error: {e}"))?
        };

        let enc_path = snap_dir.join("encoder-model.int8.onnx");
        let dec_path = snap_dir.join("decoder_joint-model.int8.onnx");
        let vocab_path = snap_dir.join("vocab.txt");

        let encoder = Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_intra_threads(threads)
            .map_err(|e| e.to_string())?
            .commit_from_file(&enc_path)
            .map_err(|e| format!("Parakeet encoder error: {e}"))?;

        let decoder_joint = Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_intra_threads(2)
            .map_err(|e| e.to_string())?
            .commit_from_file(&dec_path)
            .map_err(|e| format!("Parakeet decoder error: {e}"))?;

        let vocab_txt = fs::read_to_string(&vocab_path)
            .map_err(|e| format!("Failed reading Parakeet vocab.txt: {e}"))?;
        let mut pairs: Vec<(usize, String)> = Vec::new();
        let mut blank_idx: i32 = 0;
        for line in vocab_txt.lines() {
            let line = line.trim_end_matches(&['\r', '\n'][..]);
            if line.is_empty() {
                continue;
            }
            if let Some(sp) = line.rfind(' ') {
                let tok_raw = &line[..sp];
                if let Ok(id) = line[sp + 1..].trim().parse::<usize>() {
                    if tok_raw == "<blk>" {
                        blank_idx = id as i32;
                    }
                    pairs.push((id, tok_raw.replace('\u{2581}', " ")));
                }
            }
        }
        let max_id = pairs.iter().map(|(i, _)| *i).max().unwrap_or(0);
        let vocab_size = max_id + 1;
        let mut vocab = vec![String::new(); vocab_size];
        for (id, tok) in pairs {
            if id < vocab.len() {
                vocab[id] = tok;
            }
        }
        if blank_idx == 0 && vocab_size > 1 {
            if let Some(pos) = vocab.iter().position(|t| t == "<blk>") {
                blank_idx = pos as i32;
            } else {
                blank_idx = (vocab_size - 1) as i32;
            }
        }

        let mut s1 = [2usize, 1, 640];
        let mut s2 = [2usize, 1, 640];
        for inp in decoder_joint.inputs() {
            if let ValueType::Tensor { shape, .. } = inp.dtype() {
                if inp.name() == "input_states_1" && shape.len() == 3 {
                    s1 = [
                        shape[0].max(1) as usize,
                        1,
                        shape[2].max(1) as usize,
                    ];
                } else if inp.name() == "input_states_2" && shape.len() == 3 {
                    s2 = [
                        shape[0].max(1) as usize,
                        1,
                        shape[2].max(1) as usize,
                    ];
                }
            }
        }

        let mut max_tokens_per_step = 10usize;
        let cfg_path = snap_dir.join("config.json");
        if let Ok(raw_cfg) = fs::read_to_string(&cfg_path) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw_cfg) {
                if let Some(mt) = v.get("max_tokens_per_step").and_then(|x| x.as_u64()) {
                    max_tokens_per_step = (mt as usize).max(1);
                }
            }
        }

        Ok(Self {
            preprocessor,
            encoder,
            decoder_joint,
            vocab,
            vocab_size,
            blank_idx,
            max_tokens_per_step,
            state1_shape: s1,
            state2_shape: s2,
        })
    }

    pub fn transcribe(&mut self, samples_16k: &[f32]) -> Result<String, String> {
        if samples_16k.is_empty() {
            return Ok(String::new());
        }
        let n = samples_16k.len();
        let wf_tensor = Tensor::from_array(([1usize, n], samples_16k.to_vec()))
            .map_err(|e| format!("wf tensor: {e}"))?;
        let wf_len = Tensor::from_array(([1usize], vec![n as i64]))
            .map_err(|e| format!("wflen tensor: {e}"))?;

        let mut pre_out = self
            .preprocessor
            .run(vec![
                (Cow::Borrowed("waveforms"), SessionInputValue::from(wf_tensor)),
                (Cow::Borrowed("waveforms_lens"), SessionInputValue::from(wf_len)),
            ])
            .map_err(|e| format!("Parakeet mel run failed: {e}"))?;

        let features = pre_out
            .remove("features")
            .ok_or_else(|| "missing features".to_string())?;
        let features_lens = pre_out
            .remove("features_lens")
            .ok_or_else(|| "missing features_lens".to_string())?;

        let enc_out = self
            .encoder
            .run(vec![
                (Cow::Borrowed("audio_signal"), SessionInputValue::Owned(features)),
                (Cow::Borrowed("length"), SessionInputValue::Owned(features_lens)),
            ])
            .map_err(|e| format!("Parakeet encoder run failed: {e}"))?;

        let (enc_shape, enc_data) = enc_out["outputs"]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("enc outputs extract: {e}"))?;
        let (_, enc_lens_data) = enc_out["encoded_lengths"]
            .try_extract_tensor::<i64>()
            .map_err(|e| format!("enc lens extract: {e}"))?;

        if enc_shape.len() != 3 || enc_lens_data.is_empty() {
            return Ok(String::new());
        }
        let d_dim = enc_shape[1] as usize;
        let t_total = enc_shape[2] as usize;
        let t_valid = (enc_lens_data[0].max(0) as usize).min(t_total);
        if t_valid == 0 || d_dim == 0 {
            return Ok(String::new());
        }

        // Transpose [1, D, T] -> per-frame vector [D]
        let mut frame_vecs: Vec<Vec<f32>> = vec![vec![0.0f32; d_dim]; t_valid];
        for d in 0..d_dim {
            let row_off = d * t_total;
            for t in 0..t_valid {
                frame_vecs[t][d] = enc_data[row_off + t];
            }
        }
        drop(enc_out);

        let s1_len = self.state1_shape[0] * self.state1_shape[1] * self.state1_shape[2];
        let s2_len = self.state2_shape[0] * self.state2_shape[1] * self.state2_shape[2];
        let mut prev_s1: DynValue = Tensor::from_array((self.state1_shape, vec![0.0f32; s1_len]))
            .map_err(|e| e.to_string())?
            .into_dyn();
        let mut prev_s2: DynValue = Tensor::from_array((self.state2_shape, vec![0.0f32; s2_len]))
            .map_err(|e| e.to_string())?
            .into_dyn();

        // Determine if `targets` expects int32 or int64
        let targets_is_i64 = self
            .decoder_joint
            .inputs()
            .iter()
            .find(|i| i.name() == "targets")
            .map(|i| matches!(i.dtype(), ValueType::Tensor { ty: ort::value::TensorElementType::Int64, .. }))
            .unwrap_or(false);

        let mut tokens: Vec<usize> = Vec::new();
        let mut t = 0usize;
        let mut emitted_in_step = 0usize;

        while t < t_valid {
            let enc_step = Tensor::from_array(([1usize, d_dim, 1usize], frame_vecs[t].clone()))
                .map_err(|e| e.to_string())?;
            let last_tok = tokens
                .last()
                .map(|&x| x as i32)
                .unwrap_or(self.blank_idx);

            let (tgt_val, tgt_len_val): (SessionInputValue, SessionInputValue) = if targets_is_i64 {
                (
                    Tensor::from_array(([1usize, 1usize], vec![last_tok as i64]))
                        .map_err(|e| e.to_string())?
                        .into(),
                    Tensor::from_array(([1usize], vec![1i64]))
                        .map_err(|e| e.to_string())?
                        .into(),
                )
            } else {
                (
                    Tensor::from_array(([1usize, 1usize], vec![last_tok]))
                        .map_err(|e| e.to_string())?
                        .into(),
                    Tensor::from_array(([1usize], vec![1i32]))
                        .map_err(|e| e.to_string())?
                        .into(),
                )
            };

            let mut dec_out = self
                .decoder_joint
                .run(vec![
                    (Cow::Borrowed("encoder_outputs"), SessionInputValue::from(enc_step)),
                    (Cow::Borrowed("targets"), tgt_val),
                    (Cow::Borrowed("target_length"), tgt_len_val),
                    (Cow::Borrowed("input_states_1"), SessionInputValue::from(&prev_s1)),
                    (Cow::Borrowed("input_states_2"), SessionInputValue::from(&prev_s2)),
                ])
                .map_err(|e| format!("Parakeet TDT step error: {e}"))?;

            let (_, out_slice) = dec_out["outputs"]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;

            if out_slice.len() < self.vocab_size {
                break;
            }
            let vocab_logits = &out_slice[..self.vocab_size];
            let dur_logits = &out_slice[self.vocab_size..];

            let mut best_tok = 0usize;
            let mut best_val = f32::NEG_INFINITY;
            for (idx, &v) in vocab_logits.iter().enumerate() {
                if v > best_val {
                    best_val = v;
                    best_tok = idx;
                }
            }

            let mut step = 0usize;
            if !dur_logits.is_empty() {
                let mut best_d = 0usize;
                let mut best_dv = f32::NEG_INFINITY;
                for (idx, &v) in dur_logits.iter().enumerate() {
                    if v > best_dv {
                        best_dv = v;
                        best_d = idx;
                    }
                }
                step = best_d;
            }

            let next_s1 = dec_out.remove("output_states_1");
            let next_s2 = dec_out.remove("output_states_2");
            drop(dec_out);

            if (best_tok as i32) != self.blank_idx {
                if let (Some(ns1), Some(ns2)) = (next_s1, next_s2) {
                    prev_s1 = ns1;
                    prev_s2 = ns2;
                }
                if best_tok < self.vocab_size {
                    tokens.push(best_tok);
                }
                emitted_in_step += 1;
            }

            if step > 0 {
                t += step;
                emitted_in_step = 0;
            } else if (best_tok as i32) == self.blank_idx
                || emitted_in_step >= self.max_tokens_per_step
            {
                t += 1;
                emitted_in_step = 0;
            }
        }

        let mut text = String::new();
        for id in tokens {
            if let Some(piece) = self.vocab.get(id) {
                if !piece.starts_with("<|") && piece != "<blk>" {
                    text.push_str(piece);
                }
            }
        }
        let trimmed = text.trim().to_string();
        if is_hallucination(&trimmed) {
            Ok(String::new())
        } else {
            Ok(trimmed)
        }
    }
}

// ============================================================================
// 2. Quantized ONNX Whisper (Tiny / Base / Small / Distil-Large-v3) Runner
// ============================================================================

fn build_gpt2_byte_decoder() -> HashMap<char, u8> {
    let mut bs: Vec<u8> = Vec::with_capacity(256);
    for b in b'!'..=b'~' {
        bs.push(b);
    }
    for b in 0xA1u8..=0xACu8 {
        bs.push(b);
    }
    for b in 0xAEu8..=0xFFu8 {
        bs.push(b);
    }
    let mut cs: Vec<u32> = bs.iter().map(|&b| b as u32).collect();
    let mut n = 0u32;
    for b in 0u8..=255u8 {
        if !bs.contains(&b) {
            bs.push(b);
            cs.push(256 + n);
            n += 1;
        }
    }
    let mut map = HashMap::with_capacity(256);
    for (b, c_u32) in bs.into_iter().zip(cs.into_iter()) {
        if let Some(ch) = char::from_u32(c_u32) {
            map.insert(ch, b);
        }
    }
    map
}

pub struct WhisperOnnxModel {
    preprocessor: Session,
    encoder: Session,
    decoder: Session,
    id_to_token: HashMap<i64, String>,
    token_to_id: HashMap<String, i64>,
    byte_decoder: HashMap<char, u8>,
    bos_id: i64,
    eos_id: i64,
    transcribe_id: i64,
    notimestamps_id: i64,
    past_specs: Vec<(String, String, [usize; 4])>,
}

impl WhisperOnnxModel {
    pub fn load(snap_dir: &Path) -> Result<Self, String> {
        let env = get_ort_env()?;
        let threads = cpu_thread_count();

        let cfg_raw = fs::read_to_string(snap_dir.join("config.json"))
            .map_err(|e| format!("Whisper config.json error: {e}"))?;
        let cfg_json: serde_json::Value =
            serde_json::from_str(&cfg_raw).map_err(|e| e.to_string())?;
        let mel_bins = cfg_json
            .get("num_mel_bins")
            .and_then(|v| v.as_u64())
            .unwrap_or(80);
        let mel_bytes = if mel_bins == 128 {
            WHISPER128_BYTES
        } else {
            WHISPER80_BYTES
        };

        let preprocessor = Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_intra_threads(2)
            .map_err(|e| e.to_string())?
            .commit_from_memory(mel_bytes)
            .map_err(|e| format!("Whisper mel init error: {e}"))?;

        let enc_path = snap_dir.join("onnx").join("encoder_model_quantized.onnx");
        let dec_path = snap_dir
            .join("onnx")
            .join("decoder_model_merged_quantized.onnx");

        let encoder = Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_intra_threads(threads)
            .map_err(|e| e.to_string())?
            .commit_from_file(&enc_path)
            .map_err(|e| format!("Whisper encoder load error: {e}"))?;

        let decoder = Session::builder(env)
            .map_err(|e| e.to_string())?
            .with_intra_threads(threads)
            .map_err(|e| e.to_string())?
            .commit_from_file(&dec_path)
            .map_err(|e| format!("Whisper decoder load error: {e}"))?;

        let mut token_to_id: HashMap<String, i64> = serde_json::from_str(
            &fs::read_to_string(snap_dir.join("vocab.json"))
                .map_err(|e| format!("Whisper vocab.json: {e}"))?,
        )
        .map_err(|e| e.to_string())?;

        if let Ok(added_raw) = fs::read_to_string(snap_dir.join("added_tokens.json")) {
            if let Ok(added_map) = serde_json::from_str::<HashMap<String, i64>>(&added_raw) {
                for (k, v) in added_map {
                    token_to_id.insert(k, v);
                }
            }
        }
        let id_to_token: HashMap<i64, String> =
            token_to_id.iter().map(|(k, &v)| (v, k.clone())).collect();

        let bos_id = *token_to_id
            .get("<|startoftranscript|>")
            .ok_or_else(|| "Missing <|startoftranscript|>".to_string())?;
        let eos_id = *token_to_id
            .get("<|endoftext|>")
            .ok_or_else(|| "Missing <|endoftext|>".to_string())?;
        let transcribe_id = *token_to_id.get("<|transcribe|>").unwrap_or(&50359);
        let notimestamps_id = *token_to_id.get("<|notimestamps|>").unwrap_or(&50363);

        let fallback_heads = cfg_json
            .get("decoder_attention_heads")
            .and_then(|v| v.as_u64())
            .unwrap_or(6) as usize;
        let d_model = cfg_json
            .get("d_model")
            .and_then(|v| v.as_u64())
            .unwrap_or(384) as usize;
        let fallback_head_dim = (d_model / fallback_heads.max(1)).max(64);

        let mut past_specs = Vec::new();
        for inp in decoder.inputs() {
            if inp.name().starts_with("past_key_values.") {
                let mut heads = fallback_heads;
                let mut hdim = fallback_head_dim;
                if let ValueType::Tensor { shape, .. } = inp.dtype() {
                    if shape.len() == 4 {
                        if shape[1] > 0 {
                            heads = shape[1] as usize;
                        }
                        if shape[3] > 0 {
                            hdim = shape[3] as usize;
                        }
                    }
                }
                let present_name = inp.name().replacen("past_key_values.", "present.", 1);
                past_specs.push((inp.name().to_string(), present_name, [1usize, heads, 0usize, hdim]));
            }
        }

        Ok(Self {
            preprocessor,
            encoder,
            decoder,
            id_to_token,
            token_to_id,
            byte_decoder: build_gpt2_byte_decoder(),
            bos_id,
            eos_id,
            transcribe_id,
            notimestamps_id,
            past_specs,
        })
    }

    fn decode_chunk(&mut self, samples_chunk: &[f32], language: &str) -> Result<String, String> {
        // Pad/truncate chunk to 30s (480,000 samples at 16 kHz) as Whisper encoder expects 3000 mel frames
        const CHUNK_SAMPLES: usize = 16000 * 30;
        let mut padded = vec![0.0f32; CHUNK_SAMPLES];
        let copy_n = samples_chunk.len().min(CHUNK_SAMPLES);
        padded[..copy_n].copy_from_slice(&samples_chunk[..copy_n]);

        let wf = Tensor::from_array(([1usize, CHUNK_SAMPLES], padded)).map_err(|e| e.to_string())?;
        let wf_len = Tensor::from_array(([1usize], vec![CHUNK_SAMPLES as i64]))
            .map_err(|e| e.to_string())?;

        let mut pre_out = self
            .preprocessor
            .run(vec![
                (Cow::Borrowed("waveforms"), SessionInputValue::from(wf)),
                (Cow::Borrowed("waveforms_lens"), SessionInputValue::from(wf_len)),
            ])
            .map_err(|e| format!("Whisper mel run error: {e}"))?;

        let input_features = pre_out
            .remove("features")
            .ok_or_else(|| "missing mel features".to_string())?;

        let mut enc_out = self
            .encoder
            .run(vec![(
                Cow::Borrowed("input_features"),
                SessionInputValue::Owned(input_features),
            )])
            .map_err(|e| format!("Whisper encoder run error: {e}"))?;

        let enc_hidden = enc_out
            .remove("last_hidden_state")
            .ok_or_else(|| "missing last_hidden_state".to_string())?;

        // Resolve language token (explicit en/hi, or 1-step auto-detect from logits after <|startoftranscript|>)
        let lang_tok = match language {
            "en" => self.token_to_id.get("<|en|>").copied(),
            "hi" => self.token_to_id.get("<|hi|>").copied(),
            _ => None,
        };

        let mut kv_state: Vec<DynValue> = Vec::with_capacity(self.past_specs.len());
        for (_, _, shp) in &self.past_specs {
            kv_state.push(
                Tensor::from_array((*shp, Vec::<f32>::new()))
                    .map_err(|e| e.to_string())?
                    .into_dyn(),
            );
        }

        let resolved_lang = match lang_tok {
            Some(id) => id,
            None => {
                // Run 1 step on [bos_id] to pick highest language token <|xx|>
                let mut detect_inputs: Vec<(Cow<str>, SessionInputValue)> =
                    Vec::with_capacity(3 + self.past_specs.len());
                detect_inputs.push((
                    Cow::Borrowed("input_ids"),
                    Tensor::from_array(([1usize, 1usize], vec![self.bos_id]))
                        .map_err(|e| e.to_string())?
                        .into(),
                ));
                detect_inputs.push((
                    Cow::Borrowed("encoder_hidden_states"),
                    SessionInputValue::from(&enc_hidden),
                ));
                if !self.past_specs.is_empty() {
                    detect_inputs.push((
                        Cow::Borrowed("use_cache_branch"),
                        Tensor::from_array(([1usize], vec![false]))
                            .map_err(|e| e.to_string())?
                            .into(),
                    ));
                    for ((past_name, _, _), val) in self.past_specs.iter().zip(kv_state.iter()) {
                        detect_inputs
                            .push((Cow::Borrowed(past_name.as_str()), SessionInputValue::from(val)));
                    }
                }
                let det_out = self
                    .decoder
                    .run(detect_inputs)
                    .map_err(|e| format!("Whisper lang detect error: {e}"))?;
                let (l_shape, l_data) = det_out["logits"]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| e.to_string())?;
                let vocab_n = *l_shape.last().unwrap_or(&0) as usize;
                let mut best_lang = self.token_to_id.get("<|en|>").copied().unwrap_or(50259);
                let mut best_score = f32::NEG_INFINITY;
                for (tok_str, &tid) in &self.token_to_id {
                    if tok_str.starts_with("<|")
                        && tok_str.ends_with("|>")
                        && tok_str.len() >= 6
                        && tok_str.len() <= 7
                        && !tok_str.contains("transcribe")
                    {
                        let idx = tid as usize;
                        if idx < vocab_n && l_data[idx] > best_score {
                            best_score = l_data[idx];
                            best_lang = tid;
                        }
                    }
                }
                best_lang
            }
        };

        let mut tokens: Vec<i64> = vec![
            self.bos_id,
            resolved_lang,
            self.transcribe_id,
            self.notimestamps_id,
        ];
        let prompt_len = tokens.len();

        for step_idx in 0..224usize {
            let use_cache = step_idx > 0 && !self.past_specs.is_empty();
            let feed_ids: Vec<i64> = if use_cache {
                vec![*tokens.last().unwrap()]
            } else {
                tokens.clone()
            };

            let mut inputs: Vec<(Cow<str>, SessionInputValue)> =
                Vec::with_capacity(3 + self.past_specs.len());
            inputs.push((
                Cow::Borrowed("input_ids"),
                Tensor::from_array(([1usize, feed_ids.len()], feed_ids))
                    .map_err(|e| e.to_string())?
                    .into(),
            ));
            if !use_cache {
                inputs.push((
                    Cow::Borrowed("encoder_hidden_states"),
                    SessionInputValue::from(&enc_hidden),
                ));
            } else {
                // Merged ONNX graph still expects encoder_hidden_states input slot bound
                inputs.push((
                    Cow::Borrowed("encoder_hidden_states"),
                    SessionInputValue::from(&enc_hidden),
                ));
            }
            if !self.past_specs.is_empty() {
                inputs.push((
                    Cow::Borrowed("use_cache_branch"),
                    Tensor::from_array(([1usize], vec![use_cache]))
                        .map_err(|e| e.to_string())?
                        .into(),
                ));
                for ((past_name, _, _), val) in self.past_specs.iter().zip(kv_state.iter()) {
                    inputs.push((Cow::Borrowed(past_name.as_str()), SessionInputValue::from(val)));
                }
            }

            let mut out = self
                .decoder
                .run(inputs)
                .map_err(|e| format!("Whisper decode step error: {e}"))?;

            let next_id = {
                let (l_shape, l_data) = out["logits"]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| e.to_string())?;
                let vocab_n = *l_shape.last().unwrap_or(&0) as usize;
                if vocab_n == 0 || l_data.len() < vocab_n {
                    break;
                }
                let last_row = &l_data[l_data.len() - vocab_n..];
                let mut best_i = 0usize;
                let mut best_v = f32::NEG_INFINITY;
                for (i, &v) in last_row.iter().enumerate() {
                    if v > best_v {
                        best_v = v;
                        best_i = i;
                    }
                }
                best_i as i64
            };

            // Update KV cache tensors (keep cross-attention cache from step 0 when use_cache=true returns empty 0-len cross tensors)
            for (idx, (_, present_name, _)) in self.past_specs.iter().enumerate() {
                if let Some(next_val) = out.remove(present_name) {
                    let non_empty = match next_val.dtype() {
                        ValueType::Tensor { shape, .. } => shape.iter().all(|&d| d > 0),
                        _ => false,
                    };
                    if non_empty || !use_cache {
                        kv_state[idx] = next_val;
                    }
                }
            }
            drop(out);

            if next_id == self.eos_id {
                break;
            }
            tokens.push(next_id);
        }

        let mut bpe_str = String::new();
        for &tid in &tokens[prompt_len..] {
            if let Some(tok) = self.id_to_token.get(&tid) {
                if !tok.starts_with("<|") {
                    bpe_str.push_str(tok);
                }
            }
        }
        let mut utf8_bytes = Vec::with_capacity(bpe_str.len());
        for ch in bpe_str.chars() {
            if let Some(&b) = self.byte_decoder.get(&ch) {
                utf8_bytes.push(b);
            }
        }
        Ok(String::from_utf8_lossy(&utf8_bytes).trim().to_string())
    }

    pub fn transcribe(&mut self, samples_16k: &[f32], language: &str) -> Result<String, String> {
        if samples_16k.is_empty() {
            return Ok(String::new());
        }
        let mut pieces = Vec::new();
        // Process in 28-second windows for long utterances
        for chunk in samples_16k.chunks(16000 * 28) {
            let txt = self.decode_chunk(chunk, language)?;
            if !txt.is_empty() && !is_hallucination(&txt) {
                pieces.push(txt);
            }
        }
        let joined = pieces.join(" ").trim().to_string();
        if is_hallucination(&joined) {
            Ok(String::new())
        } else {
            Ok(joined)
        }
    }
}

// ============================================================================
// Unified Cached Offline Model Holder
// ============================================================================

pub enum LoadedOfflineEngine {
    Parakeet(String, ParakeetTdtModel),
    Whisper(String, WhisperOnnxModel),
}

impl LoadedOfflineEngine {
    pub fn model_id(&self) -> &str {
        match self {
            Self::Parakeet(id, _) | Self::Whisper(id, _) => id,
        }
    }

    pub fn load_if_cached(model_id: &str) -> Result<Option<Self>, String> {
        let root = models_dir();
        let snap = match get_model_snapshot_dir(model_id, &root) {
            Some(s) => s,
            None => return Ok(None),
        };
        if model_id == "parakeet-tdt-0.6b-v3" {
            let m = ParakeetTdtModel::load(&snap)?;
            Ok(Some(Self::Parakeet(model_id.to_string(), m)))
        } else {
            let m = WhisperOnnxModel::load(&snap)?;
            Ok(Some(Self::Whisper(model_id.to_string(), m)))
        }
    }

    pub fn transcribe(&mut self, samples_16k: &[f32], language: &str) -> Result<String, String> {
        match self {
            Self::Parakeet(_, m) => m.transcribe(samples_16k),
            Self::Whisper(_, m) => m.transcribe(samples_16k, language),
        }
    }
}
