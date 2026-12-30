use once_cell::sync::Lazy;
use std::f32::consts::PI;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

const SR: usize = 44100;

fn encode_wav_pcm16(samples: &[f32]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // Mono
    out.extend_from_slice(&(SR as u32).to_le_bytes());
    out.extend_from_slice(&((SR * 2) as u32).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let pcm = (clamped * 32767.0) as i16;
        out.extend_from_slice(&pcm.to_le_bytes());
    }
    out
}

pub fn build_cue_wav(kind: &str) -> Vec<u8> {
    match kind {
        "start" => {
            let n = (SR as f32 * 0.068) as usize;
            let mut sig = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SR as f32;
                let env = (-t * 36.0).exp() * (t / 0.004).min(1.0);
                let v = (0.13 * (2.0 * PI * 587.33 * t).sin()
                    + 0.10 * (2.0 * PI * 880.0 * t).sin())
                    * env;
                sig.push(v);
            }
            encode_wav_pcm16(&sig)
        }
        "stop" => {
            let n = (SR as f32 * 0.052) as usize;
            let mut sig = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SR as f32;
                let env = (-t * 48.0).exp() * (t / 0.003).min(1.0);
                sig.push(0.12 * (2.0 * PI * 739.99 * t).sin() * env);
            }
            encode_wav_pcm16(&sig)
        }
        "cancel" => {
            let n = (SR as f32 * 0.075) as usize;
            let mut sig = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SR as f32;
                let freq = if t < 0.035 { 330.0 } else { 246.94 };
                let env = (-t * 34.0).exp() * (t / 0.003).min(1.0);
                sig.push(0.11 * (2.0 * PI * freq * t).sin() * env);
            }
            encode_wav_pcm16(&sig)
        }
        "apply" => {
            let n = (SR as f32 * 0.095) as usize;
            let mut sig = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SR as f32;
                let env = (-t * 28.0).exp() * (t / 0.004).min(1.0);
                let v = (0.11 * (2.0 * PI * 698.46 * t).sin()
                    + 0.09 * (2.0 * PI * 1046.50 * t).sin())
                    * env;
                sig.push(v);
            }
            encode_wav_pcm16(&sig)
        }
        _ => {
            let n = (SR as f32 * 0.018) as usize;
            let mut sig = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SR as f32;
                let phase = 2.0 * PI * (1200.0 * t - 24000.0 * t * t);
                let env = (-t * 220.0).exp();
                sig.push(0.14 * phase.sin() * env);
            }
            encode_wav_pcm16(&sig)
        }
    }
}

static WAV_START: Lazy<Vec<u8>> = Lazy::new(|| build_cue_wav("start"));
static WAV_STOP: Lazy<Vec<u8>> = Lazy::new(|| build_cue_wav("stop"));
static WAV_CANCEL: Lazy<Vec<u8>> = Lazy::new(|| build_cue_wav("cancel"));
static WAV_APPLY: Lazy<Vec<u8>> = Lazy::new(|| build_cue_wav("apply"));
static WAV_CLICK: Lazy<Vec<u8>> = Lazy::new(|| build_cue_wav("click"));

pub fn play_sound(kind: &str, enabled: bool) {
    if !enabled {
        return;
    }
    let buf: &'static [u8] = match kind {
        "start" => &WAV_START,
        "stop" => &WAV_STOP,
        "cancel" => &WAV_CANCEL,
        "apply" => &WAV_APPLY,
        _ => &WAV_CLICK,
    };
    unsafe {
        PlaySoundW(
            buf.as_ptr() as *const u16,
            std::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}
