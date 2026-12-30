use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const TARGET_SR: u32 = 16000;
const WAVE_FORMAT_PCM: u16 = 1;
const CALLBACK_FUNCTION: u32 = 0x00030000;
const WIM_DATA: u32 = 0x03C0;
const WAVE_MAPPER: u32 = 0xFFFFFFFF;
const DRVM_MAPPER_PREFERRED_GET: u32 = 0x2015;

#[repr(C)]
#[derive(Copy, Clone)]
struct WAVEFORMATEX {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WAVEHDR {
    lp_data: *mut u8,
    dw_buffer_length: u32,
    dw_bytes_recorded: u32,
    dw_user: usize,
    dw_flags: u32,
    dw_loops: u32,
    lp_next: *mut WAVEHDR,
    reserved: usize,
}

#[repr(C)]
struct WAVEINCAPSW {
    w_mid: u16,
    w_pid: u16,
    v_driver_version: u32,
    sz_pname: [u16; 32],
    dw_formats: u32,
    w_channels: u16,
    w_reserved1: u16,
}

#[link(name = "winmm")]
extern "system" {
    fn waveInGetNumDevs() -> u32;
    fn waveInGetDevCapsW(u_device_id: usize, pwic: *mut WAVEINCAPSW, cbwic: u32) -> u32;
    fn waveInMessage(hwi: usize, u_msg: u32, dw1: *mut u32, dw2: *mut u32) -> u32;
    fn waveInOpen(
        phwi: *mut *mut c_void,
        u_device_id: u32,
        pwfx: *const WAVEFORMATEX,
        dw_callback: usize,
        dw_instance: usize,
        fdw_open: u32,
    ) -> u32;
    fn waveInPrepareHeader(hwi: *mut c_void, pwh: *mut WAVEHDR, cbwh: u32) -> u32;
    fn waveInUnprepareHeader(hwi: *mut c_void, pwh: *mut WAVEHDR, cbwh: u32) -> u32;
    fn waveInAddBuffer(hwi: *mut c_void, pwh: *mut WAVEHDR, cbwh: u32) -> u32;
    fn waveInStart(hwi: *mut c_void) -> u32;
    fn waveInReset(hwi: *mut c_void) -> u32;
    fn waveInClose(hwi: *mut c_void) -> u32;
}

pub fn get_live_wavein_devices() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let count = waveInGetNumDevs();
        for i in 0..count {
            let mut caps = WAVEINCAPSW {
                w_mid: 0,
                w_pid: 0,
                v_driver_version: 0,
                sz_pname: [0u16; 32],
                dw_formats: 0,
                w_channels: 0,
                w_reserved1: 0,
            };
            if waveInGetDevCapsW(i as usize, &mut caps, size_of::<WAVEINCAPSW>() as u32) == 0 {
                let len = caps.sz_pname.iter().position(|&c| c == 0).unwrap_or(32);
                let name = String::from_utf16_lossy(&caps.sz_pname[..len]).trim().to_string();
                let low = name.to_lowercase();
                if !name.is_empty()
                    && !low.contains("microsoft sound mapper")
                    && !low.contains("primary sound capture")
                {
                    out.push((i, name));
                }
            }
        }
    }
    out
}

pub fn list_input_devices() -> Vec<(Option<i32>, String)> {
    let mut res = vec![(None, "System Default Microphone".to_string())];
    for (id, name) in get_live_wavein_devices() {
        res.push((Some(id as i32), name));
    }
    res
}

pub fn resample_to_16k(samples: &[f32], src_rate: u32) -> Vec<f32> {
    if src_rate == TARGET_SR || samples.is_empty() {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as f64) * (TARGET_SR as f64 / src_rate as f64)).round() as usize;
    let out_len = out_len.max(1);
    let mut out = Vec::with_capacity(out_len);
    let ratio = (samples.len() as f64) / (out_len as f64);
    for i in 0..out_len {
        let pos = (i as f64) * ratio;
        let idx = (pos.floor() as usize).min(samples.len() - 1);
        let frac = (pos - idx as f64) as f32;
        let s0 = samples[idx];
        let s1 = samples[(idx + 1).min(samples.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

pub fn encode_wav_16k(samples: &[f32]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&TARGET_SR.to_le_bytes());
    buf.extend_from_slice(&(TARGET_SR * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let pcm = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        buf.extend_from_slice(&pcm.to_le_bytes());
    }
    buf
}

struct StreamShared {
    active: AtomicBool,
    src_rate: u32,
    channels: u16,
    samples_mono: Mutex<Vec<f32>>,
    level_bits: Arc<AtomicU32>,
    on_pcm16: Option<Arc<dyn Fn(&[u8]) + Send + Sync>>,
}

struct ActiveWaveStream {
    hwi: *mut c_void,
    shared: Box<StreamShared>,
    headers: Vec<Box<WAVEHDR>>,
    _buffers: Vec<Vec<u8>>,
}

unsafe impl Send for ActiveWaveStream {}

unsafe extern "system" fn wave_in_callback(
    hwi: *mut c_void,
    u_msg: u32,
    dw_instance: usize,
    dw_param1: usize,
    _dw_param2: usize,
) {
    if u_msg != WIM_DATA || dw_instance == 0 || dw_param1 == 0 {
        return;
    }
    let shared = &*(dw_instance as *const StreamShared);
    if !shared.active.load(Ordering::Acquire) {
        return;
    }
    let hdr = &mut *(dw_param1 as *mut WAVEHDR);
    let recorded_bytes = hdr.dw_bytes_recorded as usize;
    if recorded_bytes >= 2 && !hdr.lp_data.is_null() {
        let i16_count = recorded_bytes / 2;
        let pcm_slice = std::slice::from_raw_parts(hdr.lp_data as *const i16, i16_count);
        let ch = (shared.channels as usize).max(1);
        let frames = i16_count / ch;

        if frames > 0 {
            let mut chunk = Vec::with_capacity(frames);
            let mut sq_sum = 0.0f64;
            for f in 0..frames {
                let mut acc = 0.0f32;
                for c in 0..ch {
                    acc += (pcm_slice[f * ch + c] as f32) / 32768.0;
                }
                let mono = acc / (ch as f32);
                sq_sum += (mono as f64) * (mono as f64);
                chunk.push(mono);
            }

            let rms = ((sq_sum / frames as f64).sqrt() as f32) + 1e-8;
            let scaled = (rms * 8.5).min(1.0);
            let prev = f32::from_bits(shared.level_bits.load(Ordering::Relaxed));
            let next = 0.52 * prev + 0.48 * scaled;
            shared.level_bits.store(next.to_bits(), Ordering::Relaxed);

            if let Some(ref cb) = shared.on_pcm16 {
                let c16k = if shared.src_rate != TARGET_SR {
                    resample_to_16k(&chunk, shared.src_rate)
                } else {
                    chunk.clone()
                };
                let mut bytes = Vec::with_capacity(c16k.len() * 2);
                for s in c16k {
                    let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
                cb(&bytes);
            }

            if let Ok(mut guard) = shared.samples_mono.lock() {
                guard.extend_from_slice(&chunk);
            }
        }
    }

    if shared.active.load(Ordering::Acquire) {
        let _ = waveInAddBuffer(hwi, hdr as *mut WAVEHDR, size_of::<WAVEHDR>() as u32);
    }
}

pub struct AudioRecorder {
    stream: Mutex<Option<ActiveWaveStream>>,
    cancelled: AtomicBool,
    level_bits: Arc<AtomicU32>,
}

impl AudioRecorder {
    pub fn new() -> Self {
        Self {
            stream: Mutex::new(None),
            cancelled: AtomicBool::new(false),
            level_bits: Arc::new(AtomicU32::new(0.0f32.to_bits())),
        }
    }

    pub fn current_level(&self) -> f32 {
        f32::from_bits(self.level_bits.load(Ordering::Relaxed))
    }

    pub fn level_handle(&self) -> Arc<AtomicU32> {
        self.level_bits.clone()
    }

    fn candidate_device_ids(preferred_idx: Option<i32>, preferred_name: &str) -> Vec<u32> {
        let live = get_live_wavein_devices();
        let mut cands: Vec<u32> = Vec::new();

        let pref_clean = preferred_name.trim().to_lowercase();
        if !pref_clean.is_empty() {
            let prefix: String = pref_clean.chars().take(26).collect();
            for (id, name) in &live {
                let nl = name.to_lowercase();
                let np: String = nl.chars().take(26).collect();
                if nl == pref_clean || nl.starts_with(&prefix) || pref_clean.starts_with(&np) {
                    if !cands.contains(id) {
                        cands.push(*id);
                    }
                }
            }
        }

        if let Some(idx) = preferred_idx {
            if idx >= 0 {
                let u = idx as u32;
                if live.iter().any(|(id, _)| *id == u) && !cands.contains(&u) {
                    cands.push(u);
                }
            }
        }

        // System preferred waveIn endpoint + WAVE_MAPPER + all remaining connected mics
        unsafe {
            let mut pref_id: u32 = WAVE_MAPPER;
            let mut flags: u32 = 0;
            if waveInMessage(
                WAVE_MAPPER as usize,
                DRVM_MAPPER_PREFERRED_GET,
                &mut pref_id,
                &mut flags,
            ) == 0
                && pref_id != WAVE_MAPPER
                && !cands.contains(&pref_id)
            {
                cands.push(pref_id);
            }
        }
        cands.push(WAVE_MAPPER);
        for (id, _) in live {
            if !cands.contains(&id) {
                cands.push(id);
            }
        }
        cands
    }

    fn try_open_device(
        dev_id: u32,
        level_bits: Arc<AtomicU32>,
        on_pcm16: Option<Arc<dyn Fn(&[u8]) + Send + Sync>>,
    ) -> Option<ActiveWaveStream> {
        for &sr in &[16000u32, 48000, 44100, 8000] {
            for &ch in &[1u16, 2u16] {
                let block_align = ch * 2;
                let wfx = WAVEFORMATEX {
                    w_format_tag: WAVE_FORMAT_PCM,
                    n_channels: ch,
                    n_samples_per_sec: sr,
                    n_avg_bytes_per_sec: sr * (block_align as u32),
                    n_block_align: block_align,
                    w_bits_per_sample: 16,
                    cb_size: 0,
                };

                let shared = Box::new(StreamShared {
                    active: AtomicBool::new(true),
                    src_rate: sr,
                    channels: ch,
                    samples_mono: Mutex::new(Vec::with_capacity((sr as usize) * 12)),
                    level_bits: level_bits.clone(),
                    on_pcm16: on_pcm16.clone(),
                });

                let mut hwi: *mut c_void = null_mut();
                let rc = unsafe {
                    waveInOpen(
                        &mut hwi,
                        dev_id,
                        &wfx,
                        wave_in_callback as *const () as usize,
                        (&*shared as *const StreamShared) as usize,
                        CALLBACK_FUNCTION,
                    )
                };
                if rc != 0 || hwi.is_null() {
                    continue;
                }

                // Queue 6 rolling ~64ms capture buffers
                let frames_per_buf = ((sr as f32 * 0.064) as usize).max(256);
                let buf_bytes = frames_per_buf * (block_align as usize);
                let mut buffers: Vec<Vec<u8>> = Vec::with_capacity(6);
                let mut headers: Vec<Box<WAVEHDR>> = Vec::with_capacity(6);
                let mut ok = true;

                for _ in 0..6 {
                    let mut b = vec![0u8; buf_bytes];
                    let mut hdr = Box::new(WAVEHDR {
                        lp_data: b.as_mut_ptr(),
                        dw_buffer_length: buf_bytes as u32,
                        dw_bytes_recorded: 0,
                        dw_user: 0,
                        dw_flags: 0,
                        dw_loops: 0,
                        lp_next: null_mut(),
                        reserved: 0,
                    });
                    unsafe {
                        if waveInPrepareHeader(hwi, &mut *hdr, size_of::<WAVEHDR>() as u32) != 0
                            || waveInAddBuffer(hwi, &mut *hdr, size_of::<WAVEHDR>() as u32) != 0
                        {
                            ok = false;
                        }
                    }
                    buffers.push(b);
                    headers.push(hdr);
                }

                if ok && unsafe { waveInStart(hwi) } == 0 {
                    return Some(ActiveWaveStream {
                        hwi,
                        shared,
                        headers,
                        _buffers: buffers,
                    });
                }

                shared.active.store(false, Ordering::Release);
                unsafe {
                    waveInReset(hwi);
                    for hdr in &mut headers {
                        waveInUnprepareHeader(hwi, &mut **hdr, size_of::<WAVEHDR>() as u32);
                    }
                    waveInClose(hwi);
                }
            }
        }
        None
    }

    pub fn start(
        &self,
        preferred_idx: Option<i32>,
        preferred_name: &str,
        on_waiting: Option<&dyn Fn(&str)>,
        should_abort: Option<&dyn Fn() -> bool>,
        on_pcm16: Option<Arc<dyn Fn(&[u8]) + Send + Sync>>,
    ) -> Result<(), String> {
        self.cancelled.store(false, Ordering::SeqCst);

        // Bluetooth hotplug grace window if Desktop PC booted with 0 mics and earbuds are mid-handshake
        if unsafe { waveInGetNumDevs() } == 0 {
            if let Some(cb) = on_waiting {
                cb("Connecting mic…");
            }
            let deadline = Instant::now() + Duration::from_millis(4500);
            while Instant::now() < deadline && !self.cancelled.load(Ordering::Relaxed) {
                if let Some(ab) = should_abort {
                    if ab() {
                        return Err("Cancelled".to_string());
                    }
                }
                thread::sleep(Duration::from_millis(180));
                if unsafe { waveInGetNumDevs() } > 0 {
                    break;
                }
            }
            if self.cancelled.load(Ordering::Relaxed)
                || should_abort.map(|ab| ab()).unwrap_or(false)
            {
                return Err("Cancelled".to_string());
            }
            if unsafe { waveInGetNumDevs() } == 0 {
                return Err("No mic connected".to_string());
            }
        }

        let mut guard = self.stream.lock().unwrap();
        Self::close_stream_locked(&mut guard);
        self.level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);

        let mut opened = None;
        for attempt in 0..2 {
            for dev_id in Self::candidate_device_ids(preferred_idx, preferred_name) {
                opened = Self::try_open_device(dev_id, self.level_bits.clone(), on_pcm16.clone());
                if opened.is_some() {
                    break;
                }
            }
            if opened.is_some() {
                break;
            }
            if attempt == 0 {
                thread::sleep(Duration::from_millis(240));
            }
        }

        match opened {
            Some(st) => {
                *guard = Some(st);
                Ok(())
            }
            None => Err("No working microphone found".to_string()),
        }
    }

    fn close_stream_locked(slot: &mut Option<ActiveWaveStream>) -> Option<(Vec<f32>, u32)> {
        if let Some(mut st) = slot.take() {
            st.shared.active.store(false, Ordering::Release);
            unsafe {
                waveInReset(st.hwi);
                for hdr in &mut st.headers {
                    waveInUnprepareHeader(st.hwi, &mut **hdr, size_of::<WAVEHDR>() as u32);
                }
                waveInClose(st.hwi);
            }
            let raw = st
                .shared
                .samples_mono
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            return Some((raw, st.shared.src_rate));
        }
        None
    }

    pub fn stop(&self) -> (Vec<f32>, Vec<u8>, f32) {
        let extracted = {
            let mut guard = self.stream.lock().unwrap();
            self.level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
            Self::close_stream_locked(&mut guard)
        };

        let (raw, src_rate) = match extracted {
            Some((r, sr)) if !r.is_empty() => (r, sr),
            _ => return (Vec::new(), Vec::new(), 0.0),
        };

        let mut samples = if src_rate != TARGET_SR {
            resample_to_16k(&raw, src_rate)
        } else {
            raw
        };

        let first_active = samples.iter().position(|s| s.abs() > 0.008);
        let last_active = samples.iter().rposition(|s| s.abs() > 0.008);
        let (first_idx, last_idx) = match (first_active, last_active) {
            (Some(f), Some(l)) if l >= f => (f, l),
            _ => return (Vec::new(), Vec::new(), 0.0),
        };

        let pad = (0.20 * TARGET_SR as f32) as usize;
        let start_i = first_idx.saturating_sub(pad);
        let end_i = (last_idx + pad + 1).min(samples.len());
        samples = samples[start_i..end_i].to_vec();

        let peak = samples
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()));
        if peak > 0.004 && peak < 0.25 {
            let gain = 0.45 / peak;
            for s in &mut samples {
                *s = (*s * gain).clamp(-1.0, 1.0);
            }
        }

        let duration_s = samples.len() as f32 / TARGET_SR as f32;
        let wav = encode_wav_16k(&samples);
        (samples, wav, duration_s)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let mut guard = self.stream.lock().unwrap();
        self.level_bits.store(0.0f32.to_bits(), Ordering::Relaxed);
        let _ = Self::close_stream_locked(&mut guard);
    }
}
