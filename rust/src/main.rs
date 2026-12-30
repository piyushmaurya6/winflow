#![cfg_attr(not(test), windows_subsystem = "windows")]

pub mod audio;
pub mod cleaner;
pub mod config;
pub mod engine;
pub mod hotkey;
pub mod injector;
pub mod ipc_events;
pub mod live_gemini;
pub mod models;
pub mod offline_onnx;
pub mod overlay;
pub mod settings_ui;
pub mod sounds;
pub mod tray;
pub mod updater;

use crate::audio::AudioRecorder;
use crate::config::{
    config_path, is_startup_enabled, log_path, set_startup_enabled, ConfigManager,
    SUPPORTED_PROVIDERS,
};
use crate::engine::SpeechEngine;
use crate::hotkey::AltXHotkeyListener;
use crate::injector::{paste_text_at_cursor, set_clipboard_text};
use crate::ipc_events::{
    check_update_event_name, create_named_event, shutdown_event_name, signal_named_event,
    single_instance_mutex_name, try_acquire_mutex, unload_model_event_name, wait_event,
};
use crate::live_gemini::GeminiLiveSession;
use crate::overlay::{enable_per_monitor_dpi, LiquidGlassOrbOverlay};
use crate::settings_ui::{parse_settings_cli_and_run, SettingsWindowController};
use crate::sounds::play_sound;
use crate::tray::{
    run_tray_message_loop, TrayHandle, ID_CHECK_UPDATES, ID_COPY_LAST, ID_INSTALL_UPDATE,
    ID_LANG_AUTO, ID_LANG_EN, ID_LANG_HI, ID_LANG_HINGLISH, ID_MODE_CLOUD, ID_MODE_LIVE,
    ID_MODE_LOCAL, ID_OPEN_HISTORY, ID_OPEN_MODELS, ID_OPEN_WINFLOW, ID_PAUSE, ID_PROV_BASE,
    ID_QUIT, ID_STYLE_CLEAN, ID_STYLE_POLISHED, ID_STYLE_RAW, ID_TOGGLE_FILLERS,
    ID_TOGGLE_STARTUP,
};
use crate::updater::{launch_update_installer, prompt_user_to_install, UpdateInfo, UpdateManager};

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const MAX_RECORD_SECS: u64 = 90;
const MAX_LIVE_RECORD_SECS: u64 = 180;
const HARD_TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(14);

pub fn log_info(msg: &str) {
    let p = log_path();
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "[INFO] winflow: {msg}");
    }
}

struct AppCore {
    config_mgr: ConfigManager,
    recorder: Arc<AudioRecorder>,
    overlay: LiquidGlassOrbOverlay,
    engine: SpeechEngine,
    settings_ctrl: Arc<Mutex<Option<SettingsWindowController>>>,
    hotkey: Arc<Mutex<Option<AltXHotkeyListener>>>,
    tray: TrayHandle,
    paused: Arc<AtomicBool>,
    recording_flag: Arc<AtomicBool>,
    busy_transcribing: Arc<AtomicBool>,
    record_gen: Arc<AtomicU64>,
    live_session: Mutex<Option<(Arc<GeminiLiveSession>, Instant)>>,
    updater: Mutex<Option<UpdateManager>>,
}

impl AppCore {
    fn open_settings(&self, tab: usize) {
        if let Some(ref ctrl) = *self.settings_ctrl.lock().unwrap() {
            ctrl.open_settings(tab);
        }
    }

    fn refresh_tray(&self, rec: bool) {
        self.recording_flag.store(rec, Ordering::SeqCst);
        self.tray.refresh();
    }

    fn reset_hotkey(&self) {
        if let Some(ref hk) = *self.hotkey.lock().unwrap() {
            hk.reset_state();
        }
    }

    fn is_hotkey_recording(&self) -> bool {
        self.hotkey
            .lock()
            .unwrap()
            .as_ref()
            .map(|hk| hk.is_recording())
            .unwrap_or(false)
    }

    fn handle_record_start(self: &Arc<Self>, trigger_kind: &str) {
        log_info(&format!("Alt+X intercepted -> start ({trigger_kind})"));
        if self.busy_transcribing.load(Ordering::Acquire) {
            self.reset_hotkey();
            self.overlay.show_toast("Finishing…", false, 900);
            return;
        }

        let cfg = self.config_mgr.get();
        let use_live = cfg.engine_mode == "live";
        let mut live_sess: Option<Arc<GeminiLiveSession>> = None;

        if use_live {
            let gk = cfg.get_api_key(Some("gemini"));
            if gk.is_empty() {
                self.reset_hotkey();
                self.overlay.show_toast("Add Gemini key", true, 1600);
                self.open_settings(0);
                return;
            }
            // Instant < 1 ms 3D Liquid-Glass Orb pop-in before opening mic / WebSocket
            self.overlay.show_live();
            live_sess = Some(GeminiLiveSession::start(gk, cfg.clone(), None));
        } else {
            self.overlay.show_listening();
        }

        let pcm_cb: Option<Arc<dyn Fn(&[u8]) + Send + Sync>> = live_sess.as_ref().map(|s| {
            let s_c = s.clone();
            Arc::new(move |bytes: &[u8]| s_c.push_pcm16(bytes)) as Arc<dyn Fn(&[u8]) + Send + Sync>
        });

        let me_wait = self.clone();
        let wait_cb = move |_msg: &str| {
            me_wait.overlay.show_processing();
        };
        let me_abort = self.clone();
        let abort_cb = move || !me_abort.is_hotkey_recording();

        if let Err(err) = self.recorder.start(
            cfg.input_device,
            &cfg.input_device_name,
            Some(&wait_cb),
            Some(&abort_cb),
            pcm_cb,
        ) {
            if let Some(s) = live_sess {
                s.cancel();
            }
            self.reset_hotkey();
            if err == "Cancelled" {
                self.overlay.hide();
            } else {
                self.overlay.show_toast(&err, true, 1900);
            }
            return;
        }

        let max_secs = if live_sess.is_some() {
            MAX_LIVE_RECORD_SECS
        } else {
            MAX_RECORD_SECS
        };
        *self.live_session.lock().unwrap() = live_sess.map(|s| (s, Instant::now()));

        let gen = self.record_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let me_timer = self.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(max_secs));
            if me_timer.record_gen.load(Ordering::SeqCst) == gen && me_timer.is_hotkey_recording() {
                me_timer.reset_hotkey();
                me_timer.handle_record_stop();
            }
        });

        play_sound("start", cfg.sound_cues);
        if use_live {
            self.overlay.show_live();
        } else {
            self.overlay.show_listening();
        }
        self.refresh_tray(true);
    }

    fn handle_mode_changed(&self, _new_mode: &str) {
        if self.live_session.lock().unwrap().is_some() {
            self.overlay.show_live();
        } else {
            self.overlay.show_listening();
        }
    }

    fn handle_record_cancel(&self) {
        self.record_gen.fetch_add(1, Ordering::SeqCst);
        if let Some((sess, _)) = self.live_session.lock().unwrap().take() {
            sess.cancel();
        }
        self.recorder.cancel();
        play_sound("cancel", self.config_mgr.get().sound_cues);
        self.overlay.show_toast("Cancelled", false, 700);
        self.refresh_tray(false);
    }

    fn handle_record_stop(self: &Arc<Self>) {
        self.record_gen.fetch_add(1, Ordering::SeqCst);
        let live_pair = self.live_session.lock().unwrap().take();
        let (samples, wav_bytes, duration_s) = self.recorder.stop();
        self.refresh_tray(false);
        play_sound("stop", self.config_mgr.get().sound_cues);

        if let Some((sess, started_at)) = live_pair {
            let me = self.clone();
            thread::Builder::new()
                .name("WinFlow-LiveFinish".to_string())
                .spawn(move || {
                    me.finish_live_guarded(sess, started_at, samples, wav_bytes, duration_s);
                })
                .ok();
            return;
        }

        if duration_s < 0.18 || samples.is_empty() {
            self.overlay.hide();
            return;
        }

        let me = self.clone();
        thread::Builder::new()
            .name("WinFlow-Transcribe".to_string())
            .spawn(move || {
                me.transcribe_and_paste_guarded(samples, wav_bytes);
            })
            .ok();
    }

    fn finish_live_guarded(
        &self,
        sess: Arc<GeminiLiveSession>,
        started_at: Instant,
        samples: Vec<f32>,
        wav_bytes: Vec<u8>,
        duration_s: f32,
    ) {
        if self
            .busy_transcribing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            sess.cancel();
            return;
        }

        let cfg = self.config_mgr.get();
        self.overlay.show_processing();
        let (full_text, live_err, model_used) = sess.finish_and_flush();
        let elapsed_ms = started_at.elapsed().as_millis() as u64;

        if !full_text.is_empty() {
            let mode_lbl = if cfg.language == "hinglish" {
                "Gemini Live • Hinglish"
            } else {
                "Gemini Live"
            };
            self.config_mgr
                .add_history(&full_text, &full_text, mode_lbl, elapsed_ms);
            log_info(&format!(
                "Live streamed via {} ({} chars)",
                if model_used.is_empty() { "gemini-live" } else { &model_used },
                full_text.len()
            ));
            self.overlay.show_toast("Done", false, 600);
            self.busy_transcribing.store(false, Ordering::Release);
            return;
        }

        // Seamless fallback to batch Gemini if WebSocket hiccuped
        if duration_s >= 0.35 && !wav_bytes.is_empty() && !cfg.get_api_key(Some("gemini")).is_empty()
        {
            let mut gem_cfg = cfg.clone();
            gem_cfg.engine_mode = "cloud".to_string();
            gem_cfg.cloud_provider = "gemini".to_string();
            if let Ok(res) = self.engine.process_audio(&samples, &wav_bytes, &gem_cfg) {
                if !res.final_text.is_empty() {
                    let pasted = paste_text_at_cursor(&res.final_text, cfg.restore_clipboard);
                    self.config_mgr.add_history(
                        &res.raw_text,
                        &res.final_text,
                        &res.mode_used,
                        res.latency_ms,
                    );
                    if pasted {
                        self.overlay.show_toast("Pasted", false, 700);
                    } else {
                        let _ = set_clipboard_text(&res.final_text);
                        self.overlay.show_toast("Copied", false, 900);
                    }
                    self.busy_transcribing.store(false, Ordering::Release);
                    return;
                }
            }
        }

        if live_err.is_some() && duration_s >= 0.35 {
            self.overlay.show_toast("Live error", true, 1400);
        } else {
            self.overlay.show_toast("No speech", false, 650);
        }
        self.busy_transcribing.store(false, Ordering::Release);
    }

    fn transcribe_and_paste_guarded(&self, samples: Vec<f32>, wav_bytes: Vec<u8>) {
        if self
            .busy_transcribing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        let cfg = self.config_mgr.get();
        self.overlay.show_processing();

        let (tx, rx) = mpsc::channel();
        let eng = self.engine.clone();
        let cfg_c = cfg.clone();
        thread::spawn(move || {
            let _ = tx.send(eng.process_audio(&samples, &wav_bytes, &cfg_c));
        });

        match rx.recv_timeout(HARD_TRANSCRIBE_TIMEOUT) {
            Ok(Ok(res)) => {
                if res.final_text.is_empty() {
                    self.overlay.show_toast("No speech", false, 700);
                } else {
                    let pasted = paste_text_at_cursor(&res.final_text, cfg.restore_clipboard);
                    self.config_mgr.add_history(
                        &res.raw_text,
                        &res.final_text,
                        &res.mode_used,
                        res.latency_ms,
                    );
                    log_info(&format!(
                        "Transcribed via {} in {}ms",
                        res.mode_used, res.latency_ms
                    ));
                    if pasted {
                        self.overlay.show_toast("Pasted", false, 700);
                    } else {
                        let _ = set_clipboard_text(&res.final_text);
                        self.overlay.show_toast("Copied", false, 950);
                    }
                }
            }
            Ok(Err(err)) => {
                log_info(&format!("Transcription error: {err}"));
                self.overlay.show_toast(&err, true, 1900);
            }
            Err(_) => {
                log_info("Transcription timed out");
                self.overlay.show_toast("Timed out", true, 1600);
            }
        }

        self.busy_transcribing.store(false, Ordering::Release);
    }

    fn on_config_updated(&self, from_ui: bool) {
        let cfg = self.config_mgr.get();
        if self.engine.needs_local_stt(&cfg) {
            self.engine.preload_local_model_async(cfg.clone());
        } else {
            self.engine.unload_local_model();
        }
        if cfg.engine_mode == "cloud" || cfg.engine_mode == "live" {
            self.engine.warm_cloud_connection_async(cfg);
        }
        self.tray.refresh();
        if from_ui && !self.is_hotkey_recording() {
            self.overlay.show_toast("Saved", false, 800);
        }
    }

    fn handle_update_ready(self: &Arc<Self>, info: UpdateInfo, manual: bool) {
        self.tray.refresh();
        let upd_opt = self.updater.lock().unwrap().clone();
        if let Some(ref upd) = upd_opt {
            if !manual && upd.has_prompted(&info.tag_name) {
                return;
            }
            while self.is_hotkey_recording() || self.busy_transcribing.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(350));
            }
            upd.mark_prompted(&info.tag_name);
        }
        play_sound("apply", self.config_mgr.get().ui_sounds);
        if prompt_user_to_install(&info) {
            if let Some(ref p) = info.installer_path {
                let _ = signal_named_event(&shutdown_event_name());
                let _ = launch_update_installer(p);
                self.shutdown();
            }
        }
    }

    fn handle_tray_command(self: &Arc<Self>, cmd_id: usize) {
        let ui_snd = self.config_mgr.get().ui_sounds;
        match cmd_id {
            ID_OPEN_WINFLOW => self.open_settings(0),
            ID_OPEN_MODELS => self.open_settings(1),
            ID_OPEN_HISTORY => self.open_settings(3),
            ID_INSTALL_UPDATE | ID_CHECK_UPDATES => {
                play_sound("click", ui_snd);
                if let Some(upd) = self.updater.lock().unwrap().clone() {
                    if let Some(ready) = upd.ready_update() {
                        if ready.installer_path.as_ref().map(|p| p.exists()).unwrap_or(false) {
                            let me = self.clone();
                            thread::spawn(move || me.handle_update_ready(ready, true));
                            return;
                        }
                    }
                    self.overlay.show_toast("Checking updates…", false, 900);
                    upd.check_for_updates_async(true, Duration::ZERO);
                }
            }
            ID_PAUSE => {
                play_sound("click", ui_snd);
                let now_paused = !self.paused.load(Ordering::SeqCst);
                self.paused.store(now_paused, Ordering::SeqCst);
                if now_paused {
                    self.record_gen.fetch_add(1, Ordering::SeqCst);
                    if let Some((sess, _)) = self.live_session.lock().unwrap().take() {
                        sess.cancel();
                    }
                    self.reset_hotkey();
                    self.recorder.cancel();
                    self.overlay.show_toast("Paused", false, 900);
                } else {
                    self.overlay.show_toast("Active", false, 900);
                }
                self.refresh_tray(false);
            }
            ID_MODE_LIVE | ID_MODE_CLOUD | ID_MODE_LOCAL => {
                play_sound("click", ui_snd);
                let target = if cmd_id == ID_MODE_LIVE {
                    "live"
                } else if cmd_id == ID_MODE_CLOUD {
                    "cloud"
                } else {
                    "local"
                };
                if target == "live" && !self.config_mgr.has_gemini_key() {
                    self.config_mgr.modify(|c| c.cloud_provider = "gemini".to_string());
                    self.overlay.show_toast("Add Gemini key", true, 1500);
                    self.open_settings(0);
                    return;
                }
                if target == "cloud" && !self.config_mgr.has_active_cloud_key() {
                    self.overlay.show_toast("Add API key", true, 1500);
                    self.open_settings(0);
                    return;
                }
                self.paused.store(false, Ordering::SeqCst);
                self.config_mgr.modify(|c| c.engine_mode = target.to_string());
                self.on_config_updated(false);
                self.overlay.show_toast(target, false, 850);
            }
            id if id >= ID_PROV_BASE && id < ID_PROV_BASE + SUPPORTED_PROVIDERS.len() => {
                play_sound("click", ui_snd);
                let spec = &SUPPORTED_PROVIDERS[id - ID_PROV_BASE];
                if self.config_mgr.get().get_api_key(Some(spec.id)).is_empty() {
                    self.config_mgr
                        .modify(|c| c.cloud_provider = spec.id.to_string());
                    self.overlay.show_toast("Add key", true, 1500);
                    self.open_settings(0);
                    return;
                }
                self.paused.store(false, Ordering::SeqCst);
                self.config_mgr.modify(|c| {
                    c.engine_mode = "cloud".to_string();
                    c.cloud_provider = spec.id.to_string();
                });
                self.on_config_updated(false);
                self.overlay.show_toast(spec.badge, false, 850);
            }
            ID_LANG_EN | ID_LANG_HINGLISH | ID_LANG_HI | ID_LANG_AUTO => {
                play_sound("click", ui_snd);
                let lang = match cmd_id {
                    ID_LANG_HINGLISH => "hinglish",
                    ID_LANG_HI => "hi",
                    ID_LANG_AUTO => "auto",
                    _ => "en",
                };
                self.config_mgr.modify(|c| c.language = lang.to_string());
                self.tray.refresh();
                self.overlay.show_toast(lang, false, 800);
            }
            ID_TOGGLE_FILLERS => {
                play_sound("click", ui_snd);
                self.config_mgr.modify(|c| c.remove_fillers = !c.remove_fillers);
                self.tray.refresh();
            }
            ID_STYLE_CLEAN | ID_STYLE_POLISHED | ID_STYLE_RAW => {
                play_sound("click", ui_snd);
                let st = match cmd_id {
                    ID_STYLE_POLISHED => "polished",
                    ID_STYLE_RAW => "raw",
                    _ => "clean",
                };
                self.config_mgr.modify(|c| c.style_mode = st.to_string());
                self.tray.refresh();
            }
            ID_COPY_LAST => {
                play_sound("click", ui_snd);
                let hist = self.config_mgr.get().history;
                if let Some(first) = hist.first() {
                    let _ = set_clipboard_text(&first.cleaned);
                    self.overlay.show_toast("Copied", false, 800);
                } else {
                    self.overlay.show_toast("Empty", false, 800);
                }
            }
            ID_TOGGLE_STARTUP => {
                play_sound("click", ui_snd);
                let _ = set_startup_enabled(!is_startup_enabled());
                self.tray.refresh();
            }
            ID_QUIT => self.shutdown(),
            _ => {}
        }
    }

    fn shutdown(&self) {
        self.record_gen.fetch_add(1, Ordering::SeqCst);
        if let Some((sess, _)) = self.live_session.lock().unwrap().take() {
            sess.cancel();
        }
        if let Some(ref hk) = *self.hotkey.lock().unwrap() {
            hk.stop();
        }
        self.recorder.cancel();
        self.overlay.stop();
        if let Some(ref ctrl) = *self.settings_ctrl.lock().unwrap() {
            ctrl.stop();
        }
        self.engine.unload_local_model();
        self.tray.quit();
    }
}

fn main() {
    enable_per_monitor_dpi();

    let args: Vec<String> = env::args().collect();
    if let Some(code) = parse_settings_cli_and_run(&args) {
        std::process::exit(code);
    }

    let cfg_file = config_path();
    let first_run = !cfg_file.exists();
    let config_mgr = ConfigManager::new(cfg_file);

    let _instance_guard = match try_acquire_mutex(&single_instance_mutex_name()) {
        Some(m) => m,
        None => {
            let ctrl = SettingsWindowController::start(config_mgr, || {});
            ctrl.open_settings(0);
            return;
        }
    };

    let recorder = Arc::new(AudioRecorder::new());
    let overlay = LiquidGlassOrbOverlay::start(recorder.level_handle());

    let ov_status = overlay.clone();
    let engine = SpeechEngine::new(Some(Arc::new(move |_msg| {
        ov_status.show_processing();
    })));

    let tray = TrayHandle::new();
    let paused = Arc::new(AtomicBool::new(false));
    let recording_flag = Arc::new(AtomicBool::new(false));

    let core = Arc::new(AppCore {
        config_mgr: config_mgr.clone(),
        recorder,
        overlay: overlay.clone(),
        engine: engine.clone(),
        settings_ctrl: Arc::new(Mutex::new(None)),
        hotkey: Arc::new(Mutex::new(None)),
        tray: tray.clone(),
        paused: paused.clone(),
        recording_flag: recording_flag.clone(),
        busy_transcribing: Arc::new(AtomicBool::new(false)),
        record_gen: Arc::new(AtomicU64::new(0)),
        live_session: Mutex::new(None),
        updater: Mutex::new(None),
    });

    // Wire Settings reload IPC
    let core_reload = core.clone();
    let settings_ctrl = SettingsWindowController::start(config_mgr.clone(), move || {
        core_reload.on_config_updated(true);
    });
    *core.settings_ctrl.lock().unwrap() = Some(settings_ctrl);

    // Wire Auto-Updater
    let core_upd_ready = core.clone();
    let ov_toast = overlay.clone();
    let updater = UpdateManager::new(
        Some(Arc::new(move |info, manual| {
            core_upd_ready.handle_update_ready(info, manual);
        })),
        Some(Arc::new(move |msg, is_err| {
            ov_toast.show_toast(msg, is_err, 1300);
        })),
    );
    *core.updater.lock().unwrap() = Some(updater.clone());

    // Wire Global Alt+X Hook
    let c_start = core.clone();
    let c_stop = core.clone();
    let c_cancel = core.clone();
    let c_mode = core.clone();
    let cm_hk1 = config_mgr.clone();
    let cm_hk2 = config_mgr.clone();
    let paused_hk = paused.clone();
    let hk = AltXHotkeyListener::start(
        move |m| c_start.handle_record_start(&m),
        move || c_stop.handle_record_stop(),
        move || c_cancel.handle_record_cancel(),
        move |m| c_mode.handle_mode_changed(&m),
        Box::new(move || cm_hk1.get().hotkey_mode),
        Box::new(move || cm_hk2.get().hold_threshold_ms),
        Box::new(move || paused_hk.load(Ordering::Relaxed)),
    );
    *core.hotkey.lock().unwrap() = Some(hk);

    // Background named-event watcher (Shutdown / UnloadModel / CheckUpdate)
    let core_watch = core.clone();
    let upd_watch = updater.clone();
    thread::Builder::new()
        .name("WinFlow-DaemonEvents".to_string())
        .spawn(move || {
            let shut_ev = create_named_event(&shutdown_event_name(), true);
            let unload_ev = create_named_event(&unload_model_event_name(), false);
            let chk_ev = create_named_event(&check_update_event_name(), false);
            loop {
                if let Some(ref s) = shut_ev {
                    if wait_event(s, 180) {
                        core_watch.shutdown();
                        break;
                    }
                } else {
                    thread::sleep(Duration::from_millis(180));
                }
                if let Some(ref u) = unload_ev {
                    if wait_event(u, 0) {
                        core_watch.engine.unload_local_model();
                    }
                }
                if let Some(ref c) = chk_ev {
                    if wait_event(c, 0) && core_watch.config_mgr.get().auto_check_updates {
                        upd_watch.check_for_updates_async(false, Duration::ZERO);
                    }
                }
            }
        })
        .ok();

    let cfg = config_mgr.get();
    if engine.needs_local_stt(&cfg) {
        engine.preload_local_model_async(cfg.clone());
    }
    if cfg.engine_mode == "live" || cfg.engine_mode == "cloud" {
        engine.warm_cloud_connection_async(cfg.clone());
    }

    overlay.show_toast("WinFlow Ready", false, 1050);

    if first_run && env::var("WINFLOW_NO_FIRST_RUN_UI").unwrap_or_default() != "1" {
        core.open_settings(0);
    }

    if cfg.auto_check_updates && env::var("WINFLOW_DISABLE_AUTO_UPDATE").unwrap_or_default() != "1"
    {
        updater.check_for_updates_async(false, Duration::from_millis(2500));
    }

    let core_cmd = core.clone();
    run_tray_message_loop(
        tray,
        config_mgr,
        updater,
        paused,
        recording_flag,
        Box::new(move |cmd_id| core_cmd.handle_tray_command(cmd_id)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::resample_to_16k;
    use crate::cleaner::{
        build_llm_cleanup_system_prompt, clean_text_locally, contains_devanagari,
        is_hallucination, transliterate_devanagari_to_hinglish,
    };
    use crate::hotkey::{
        AltXHotkeyState, HookCore, HotkeyEvent, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, WM_KEYDOWN,
        WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };
    use crate::injector::{
        build_unicode_inputs, INPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAGIC_EXTRA_INFO,
        VK_LMENU, VK_LWIN, VK_RETURN, VK_X,
    };
    use crate::live_gemini::LiveTranscriptAccumulator;
    use crate::models::{
        get_model_cache_dir, get_model_snapshot_dir, is_model_downloaded, OfflineModelManager,
        OFFLINE_MODEL_SPECS,
    };
    use crate::overlay::{composite_orb_frame_bgra, get_or_build_orb_sprites, BASE_ORB_CANVAS};
    use crate::settings_ui::MINIMALIST_HTML;
    use crate::sounds::build_cue_wav;
    use crate::updater::{
        extract_release_update_info, is_newer_version, parse_version, select_windows_exe_asset,
        verify_installer_file,
    };
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use std::mem::size_of;
    use std::net::TcpListener;

    #[test]
    fn test_win64_input_struct_size_and_minimal_ui() {
        assert_eq!(size_of::<INPUT>(), 40, "Win64 INPUT struct must be 40 bytes");
        assert!(!MINIMALIST_HTML.contains("e.g."));
        assert!(!MINIMALIST_HTML.contains("Zero PC load"));
        assert!(!MINIMALIST_HTML.contains("hallucinations"));
        assert!(MINIMALIST_HTML.contains("id=\"btnApplyKey\""));
        assert!(MINIMALIST_HTML.contains("id=\"btnSaveAll\""));
        assert!(MINIMALIST_HTML.contains("id=\"cardLive\""));
        assert!(MINIMALIST_HTML.contains("data-model=\"parakeet-tdt-0.6b-v3\""));
    }

    #[test]
    fn test_cleaner_disfluencies_and_hinglish_romanization() {
        let raw =
            "um, can Can we somehow create, you know, i i think wisperflo new line let me let me know.";
        let out = clean_text_locally(
            raw,
            true,
            true,
            "clean",
            "Wispr Flow, WinFlow, GitHub, Windows",
            "en",
        );
        assert!(out.contains("Wispr Flow"), "got: {out}");
        assert!(out.contains('\n'), "got: {out}");
        assert!(!out.to_lowercase().contains("can can"), "got: {out}");
        assert!(!out.to_lowercase().contains("let me let me"), "got: {out}");
        assert!(!out.to_lowercase().contains("um"), "got: {out}");
        assert!(is_hallucination("Thank you for watching."));
        assert!(!is_hallucination("Ship the pull request."));

        let dev = "अरे um भाई अपना काम जल्दी कर लो new line मुझे समझ नहीं आया।";
        let h_out = clean_text_locally(dev, true, true, "clean", "GitHub", "hinglish");
        assert!(!contains_devanagari(&h_out), "Devanagari leaked: {h_out}");
        assert!(h_out.to_lowercase().contains("apna"), "got: {h_out}");
        assert!(h_out.to_lowercase().contains("bhai"), "got: {h_out}");
        assert!(h_out.to_lowercase().contains("kaam"), "got: {h_out}");
        assert!(h_out.to_lowercase().contains("samajh"), "got: {h_out}");
        assert!(h_out.contains('\n'));
        assert_eq!(transliterate_devanagari_to_hinglish("अपना"), "apna");

        let prompt = build_llm_cleanup_system_prompt(true, true, "clean", "WinFlow", "hinglish");
        assert!(prompt.contains("HINGLISH") && prompt.contains("Apna"));
    }

    #[test]
    fn test_alt_x_hook_and_win_h_passthrough() {
        let (tx, rx) = mpsc::channel();
        let st = AltXHotkeyState {
            core: Mutex::new(HookCore::default()),
            tx,
            get_mode: Box::new(|| "hybrid".to_string()),
            get_hold_ms: Box::new(|| 220),
            is_paused: Box::new(|| false),
            send_mask_key: false,
        };
        let feed = |vk: u32, is_up: bool, alt_down: bool| -> bool {
            let flags = (if is_up { 0x80 } else { 0 }) | (if alt_down { LLKHF_ALTDOWN } else { 0 });
            let msg = if alt_down {
                if is_up { WM_SYSKEYUP } else { WM_SYSKEYDOWN }
            } else if is_up {
                WM_KEYUP
            } else {
                WM_KEYDOWN
            };
            st.process_key_event(
                msg,
                &KBDLLHOOKSTRUCT {
                    vk_code: vk,
                    scan_code: 0,
                    flags,
                    time: 100,
                    dw_extra_info: 0,
                },
            )
        };

        const VK_H: u32 = 0x48;
        assert!(!feed(VK_LWIN as u32, false, false));
        assert!(!feed(VK_H, false, false));
        assert!(!feed(VK_H, true, false));
        assert!(!feed(VK_LWIN as u32, true, false));

        assert!(!feed(VK_LMENU as u32, false, true));
        assert!(feed(VK_X, false, true));
        thread::sleep(Duration::from_millis(30));
        assert!(feed(VK_X, true, true));
        assert!(!feed(VK_LMENU as u32, true, false));

        assert_eq!(rx.try_recv().unwrap(), HotkeyEvent::Start("hybrid".to_string()));
        assert_eq!(
            rx.try_recv().unwrap(),
            HotkeyEvent::ModeChanged("toggled".to_string())
        );

        assert!(!feed(VK_LMENU as u32, false, true));
        assert!(feed(VK_X, false, true));
        assert!(feed(VK_X, true, true));
        assert!(!feed(VK_LMENU as u32, true, false));
        assert_eq!(rx.try_recv().unwrap(), HotkeyEvent::Stop);
    }

    #[test]
    fn test_glass_orb_transparency_reactivity_and_sub_5ms_speed() {
        let cpx = BASE_ORB_CANVAS as usize;
        for state in ["listening", "live", "processing", "success", "error"] {
            let sprites = get_or_build_orb_sprites(state, cpx);
            let idle = composite_orb_frame_bgra(&sprites, 0, 0, sprites.base_diam);

            // Top/bottom/left/right perimeter & corners must have exact alpha == 0
            for x in 0..cpx {
                assert_eq!(idle[x * 4 + 3], 0, "top edge alpha leak ({state})");
                assert_eq!(
                    idle[((cpx - 1) * cpx + x) * 4 + 3],
                    0,
                    "bottom edge alpha leak ({state})"
                );
            }
            for y in 0..cpx {
                assert_eq!(idle[(y * cpx) * 4 + 3], 0, "left edge alpha leak ({state})");
                assert_eq!(
                    idle[(y * cpx + cpx - 1) * 4 + 3],
                    0,
                    "right edge alpha leak ({state})"
                );
            }
            let mid = cpx / 2;
            assert!(
                idle[(mid * cpx + mid) * 4 + 3] >= 200,
                "center smoked glass core too transparent ({state})"
            );
        }

        let sp = get_or_build_orb_sprites("listening", cpx);
        let quiet = composite_orb_frame_bgra(&sp, 4, 0, sp.base_diam);
        let loud_d = ((sp.base_diam as f32) * 1.125).round() as usize;
        let loud = composite_orb_frame_bgra(&sp, 4, 7, loud_d);

        let lit_quiet = quiet.chunks_exact(4).filter(|px| px[3] >= 48).count();
        let lit_loud = loud.chunks_exact(4).filter(|px| px[3] >= 48).count();
        assert!(
            lit_loud > (lit_quiet * 112) / 100,
            "Orb did not subtly expand with voice: quiet={lit_quiet}, loud={lit_loud}"
        );

        let t0 = Instant::now();
        for i in 0..200 {
            let _ = composite_orb_frame_bgra(&sp, i, i % 8, sp.base_diam + (i % 8));
        }
        let avg_ms = t0.elapsed().as_secs_f64() * 1000.0 / 200.0;
        assert!(
            avg_ms < 5.0,
            "Orb frame time exceeded 5ms budget: {avg_ms:.4} ms"
        );
    }

    #[test]
    fn test_gemini_live_accumulator_and_unicode_sendinput() {
        let mut acc = LiveTranscriptAccumulator::new("en", true, true, "clean");
        let trace = [
            ("interim", "Hello"),
            ("interim", "Hello everyone."),
            ("interim", "Hello everyone. This is the first sentence."),
            ("interim", "Hello everyone. This is the first sentence."),
            ("final", "Hello everyone, this is the first sentence."),
            ("interim", "And now here is the second sentence."),
            ("final", "And now here is the second sentence."),
        ];
        let mut emitted = String::new();
        for (k, t) in trace {
            let d = if k == "interim" {
                acc.feed_interim(t)
            } else {
                acc.feed_final(t)
            };
            emitted.push_str(&d);
        }
        assert_eq!(emitted.to_lowercase().matches("everyone").count(), 1);
        assert_eq!(emitted.to_lowercase().matches("sentence").count(), 2);

        let mut acc_h = LiveTranscriptAccumulator::new("hinglish", true, true, "clean");
        let _ = acc_h.feed_interim("भाई अपना काम जल्दी");
        let _ = acc_h.feed_final("भाई अपना काम जल्दी करो");
        assert!(!contains_devanagari(&acc_h.full_text()));
        assert!(acc_h.full_text().to_lowercase().contains("apna"));

        let evs = build_unicode_inputs("Hi\nनमस्ते 🚀");
        assert!(!evs.is_empty() && evs.len() % 2 == 0);
        unsafe {
            assert!(evs.iter().all(|e| e.u.ki.dw_extra_info == MAGIC_EXTRA_INFO));
            assert!(evs.iter().any(|e| e.u.ki.w_vk == VK_RETURN && e.u.ki.dw_flags == 0));
            assert!(evs
                .iter()
                .any(|e| e.u.ki.w_scan == 0xD83D && (e.u.ki.dw_flags & KEYEVENTF_UNICODE) != 0));
            assert!(evs
                .iter()
                .any(|e| e.u.ki.w_scan == 0xDE80 && (e.u.ki.dw_flags & KEYEVENTF_UNICODE) != 0));
            assert!(evs
                .iter()
                .any(|e| (e.u.ki.dw_flags & KEYEVENTF_KEYUP) != 0));
        }

        for sr in [48000u32, 44100, 8000] {
            let src = vec![0.25f32; sr as usize];
            let out = resample_to_16k(&src, sr);
            assert!((out.len() as i32 - 16000).abs() <= 1);
        }
        for cue in ["start", "stop", "cancel", "apply", "click"] {
            let w = build_cue_wav(cue);
            assert_eq!(&w[..4], b"RIFF");
            assert_eq!(&w[8..12], b"WAVE");
        }
    }

    #[test]
    fn test_config_offline_models_and_github_auto_updater() {
        let tmp = env::temp_dir().join(format!("winflow_rust_ut_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        // 1. Config persistence & 8 providers
        let cm = ConfigManager::new(tmp.join("config.json"));
        cm.modify(|c| {
            c.language = "hinglish".to_string();
            c.cloud_provider = "xai".to_string();
            c.set_api_key("xai", "xai-test");
            c.set_api_key("groq", "gsk-test");
        });
        cm.add_history("um hi", "Hi.", "Offline", 120);
        let cm2 = ConfigManager::new(tmp.join("config.json"));
        assert_eq!(cm2.get().language, "hinglish");
        assert_eq!(cm2.get().get_api_key(Some("xai")), "xai-test");
        assert_eq!(cm2.get().groq_api_key, "gsk-test");
        assert_eq!(cm2.get().history.len(), 1);

        // 2. Offline model manager (Parakeet v3 + Whisper ONNX + delete)
        let m_root = tmp.join("models");
        let mgr = OfflineModelManager::new(m_root.clone(), None);
        assert_eq!(mgr.get_models_snapshot("base").models.len(), OFFLINE_MODEL_SPECS.len());
        let pk_snap = get_model_cache_dir("parakeet-tdt-0.6b-v3", &m_root)
            .join("snapshots")
            .join("rev1");
        fs::create_dir_all(&pk_snap).unwrap();
        fs::write(pk_snap.join("vocab.txt"), "a 0\n<blk> 1\n").unwrap();
        assert!(!is_model_downloaded("parakeet-tdt-0.6b-v3", &m_root));
        fs::write(pk_snap.join("encoder-model.int8.onnx"), vec![1u8; 1024]).unwrap();
        fs::write(pk_snap.join("decoder_joint-model.int8.onnx"), vec![2u8; 1024]).unwrap();
        assert!(is_model_downloaded("parakeet-tdt-0.6b-v3", &m_root));
        assert!(get_model_snapshot_dir("parakeet-tdt-0.6b-v3", &m_root).is_some());
        let del = mgr.delete_model("parakeet-tdt-0.6b-v3");
        assert_eq!(del["ok"], serde_json::Value::Bool(true));
        assert!(!is_model_downloaded("parakeet-tdt-0.6b-v3", &m_root));

        // 3. Auto-updater semver, asset selection, mocked GitHub HTTP server & SHA-256 verification
        assert_eq!(parse_version("v2.0.1"), vec![2, 0, 1]);
        assert!(is_newer_version("v2.0.1", "2.0.0"));
        assert!(!is_newer_version("v2.0.0", "2.0.0"));
        assert!(!is_newer_version("v1.9.0", "2.0.0"));

        let assets = vec![
            serde_json::json!({ "name": "WinFlow-Portable-x64.zip" }),
            serde_json::json!({ "name": "WinFlow-Setup.exe" }),
        ];
        assert_eq!(
            select_windows_exe_asset(&assets).unwrap()["name"],
            "WinFlow-Setup.exe"
        );

        let mut fake_pe = b"MZ".to_vec();
        fake_pe.extend(vec![0x90u8; 8190]);
        let mut h = Sha256::new();
        h.update(&fake_pe);
        let good_sha = format!("{:x}", h.finalize());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let pe_srv = fake_pe.clone();
        let sha_srv = good_sha.clone();
        thread::spawn(move || {
            for stream in listener.incoming().take(3).flatten() {
                let mut s = stream;
                let mut req_buf = [0u8; 2048];
                let n = s.read(&mut req_buf).unwrap_or(0);
                let req_line = String::from_utf8_lossy(&req_buf[..n]);
                if req_line.starts_with("GET /releases/latest") {
                    let body = serde_json::json!({
                        "tag_name": "v9.9.9",
                        "draft": false,
                        "prerelease": false,
                        "html_url": "https://github.com/piyushmaurya6/winflow/releases/tag/v9.9.9",
                        "body": format!("- `WinFlow-Setup.exe`: `{sha_srv}`"),
                        "assets": [{
                            "name": "WinFlow-Setup.exe",
                            "size": pe_srv.len(),
                            "browser_download_url": format!("http://127.0.0.1:{port}/WinFlow-Setup.exe")
                        }]
                    })
                    .to_string();
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(hdr.as_bytes());
                    let _ = s.write_all(body.as_bytes());
                } else if req_line.starts_with("GET /WinFlow-Setup.exe") {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        pe_srv.len()
                    );
                    let _ = s.write_all(hdr.as_bytes());
                    let _ = s.write_all(&pe_srv);
                } else {
                    let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            }
        });

        let up_dir = tmp.join("updates");
        let upd = UpdateManager::with_custom(
            "2.0.0".to_string(),
            format!("http://127.0.0.1:{port}/releases/latest"),
            up_dir,
            Duration::ZERO,
            None,
            None,
        );
        let res = upd.check_and_download_sync(true);
        assert!(res.is_some());
        let info = res.unwrap();
        assert_eq!(info.tag_name, "v9.9.9");
        let dl_file = info.installer_path.unwrap();
        assert!(verify_installer_file(&dl_file, fake_pe.len() as u64, &good_sha));

        // Verify graceful 404 handling
        let upd_404 = UpdateManager::with_custom(
            "2.0.0".to_string(),
            format!("http://127.0.0.1:{port}/not-found"),
            tmp.join("updates404"),
            Duration::ZERO,
            None,
            None,
        );
        assert!(upd_404.check_and_download_sync(false).is_none());
        assert_eq!(upd_404.status(), "error");
        assert!(extract_release_update_info(
            &serde_json::json!({"tag_name": "v9.9.9", "draft": true}),
            "2.0.0"
        )
        .is_none());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore]
    fn test_live_end_to_end_engines() {
        use std::path::PathBuf;
        use std::process::Command;
        use std::sync::atomic::AtomicU32;

        // 1. Measure release-mode 3D Liquid-Glass Orb trigger & frame render latency
        let level_bits = Arc::new(AtomicU32::new(0));
        let orb = LiquidGlassOrbOverlay::start(level_bits.clone());
        let sp = get_or_build_orb_sprites("listening", 114);

        let t_comp = Instant::now();
        for i in 0..200 {
            let _ = composite_orb_frame_bgra(&sp, i, i % 8, sp.base_diam + (i % 8));
        }
        let avg_render_ms = t_comp.elapsed().as_secs_f64() * 1000.0 / 200.0;

        let t_trig = Instant::now();
        orb.show_listening();
        let trig_us = t_trig.elapsed().as_micros();
        thread::sleep(Duration::from_millis(80));

        for i in 0..16 {
            level_bits.store(((i as f32) / 16.0).to_bits(), Ordering::Relaxed);
            thread::sleep(Duration::from_millis(12));
        }
        println!(
            "[Perf] 3D Liquid-Glass Orb trigger: {:.3} ms | release frame composite: {:.4} ms",
            trig_us as f64 / 1000.0,
            avg_render_ms
        );
        assert!(trig_us < 5000 && avg_render_ms < 2.0);
        orb.stop();

        // 2. Synthesize 16 kHz mono PCM16 speech WAV via Windows SpeechSynthesizer
        let wav_path = env::temp_dir().join(format!("wf_rust_e2e_{}.wav", std::process::id()));
        let ps = format!(
            "Add-Type -AssemblyName System.Speech; \
             $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
             $fmt = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(16000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono); \
             $s.SetOutputToWaveFile('{}', $fmt); \
             $s.Speak('Um hello team, WinFlow native Rust version two is running super fast.'); \
             $s.Dispose()",
            wav_path.display()
        );
        let st = Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .status()
            .expect("PowerShell TTS failed");
        assert!(st.success() && wav_path.is_file(), "TTS WAV missing");

        let wav_bytes = fs::read(&wav_path).unwrap();
        let _ = fs::remove_file(&wav_path);
        assert!(wav_bytes.len() > 44);
        // Locate 'data' chunk in WAV
        let mut data_offset = 44usize;
        for idx in 12..wav_bytes.len().saturating_sub(8) {
            if &wav_bytes[idx..idx + 4] == b"data" {
                data_offset = idx + 8;
                break;
            }
        }
        let pcm_bytes = &wav_bytes[data_offset..];
        let samples: Vec<f32> = pcm_bytes
            .chunks_exact(2)
            .map(|b| (i16::from_le_bytes([b[0], b[1]]) as f32) / 32768.0)
            .collect();
        println!(
            "[Audio] Synthesized {:.2}s 16 kHz WAV ({} samples)",
            samples.len() as f32 / 16000.0,
            samples.len()
        );

        // Point ORT_DYLIB_PATH to onnxruntime.dll if available in repo .venv
        let repo_ort = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../.venv/Lib/site-packages/onnxruntime/capi/onnxruntime.dll");
        if repo_ort.is_file() && env::var("ORT_DYLIB_PATH").is_err() {
            env::set_var("ORT_DYLIB_PATH", &repo_ort);
        }

        let user_cm = ConfigManager::new(config_path());
        let user_cfg = user_cm.get();
        let engine = SpeechEngine::new(None);

        // 3. Test real Offline Parakeet TDT 0.6B v3 INT8 ONNX if cached on this PC
        let mdir = crate::config::models_dir();
        if crate::models::is_model_downloaded("parakeet-tdt-0.6b-v3", &mdir) {
            let mut local_cfg = user_cfg.clone();
            local_cfg.engine_mode = "local".to_string();
            local_cfg.local_model_size = "parakeet-tdt-0.6b-v3".to_string();
            local_cfg.language = "en".to_string();
            local_cfg.style_mode = "clean".to_string();
            local_cfg.remove_fillers = true;

            let r1 = engine
                .process_audio(&samples, &wav_bytes, &local_cfg)
                .expect("Parakeet TDT ONNX offline inference failed!");
            let r2 = engine
                .process_audio(&samples, &wav_bytes, &local_cfg)
                .expect("Parakeet TDT ONNX hot inference failed!");
            println!(
                "[Offline Parakeet TDT v3] cold={} ms, hot={} ms => raw={:?} | clean={:?}",
                r1.latency_ms, r2.latency_ms, r2.raw_text, r2.final_text
            );
            assert!(
                r2.final_text.to_lowercase().contains("hello")
                    || r2.final_text.to_lowercase().contains("rust")
                    || r2.final_text.to_lowercase().contains("fast"),
                "Unexpected Parakeet output: {}",
                r2.final_text
            );
            engine.unload_local_model();
        }

        // 4. Test real Cloud Groq if configured
        if !user_cfg.get_api_key(Some("groq")).is_empty() {
            let mut groq_cfg = user_cfg.clone();
            groq_cfg.engine_mode = "cloud".to_string();
            groq_cfg.cloud_provider = "groq".to_string();
            groq_cfg.language = "en".to_string();
            groq_cfg.style_mode = "clean".to_string();
            groq_cfg.remove_fillers = true;
            let rg = engine
                .process_audio(&samples, &wav_bytes, &groq_cfg)
                .expect("Cloud Groq transcription failed!");
            println!(
                "[Cloud Groq] {} ms => raw={:?} | clean={:?}",
                rg.latency_ms, rg.raw_text, rg.final_text
            );
            assert!(!rg.final_text.is_empty());
        }

        // 5. Test real Cloud Gemini + Google Gemini Live WebSocket streaming if configured
        let gem_key = user_cfg.get_api_key(Some("gemini"));
        if !gem_key.is_empty() {
            let mut gem_cfg = user_cfg.clone();
            gem_cfg.engine_mode = "cloud".to_string();
            gem_cfg.cloud_provider = "gemini".to_string();
            gem_cfg.language = "en".to_string();
            gem_cfg.style_mode = "clean".to_string();
            gem_cfg.remove_fillers = true;
            let rgm = engine
                .process_audio(&samples, &wav_bytes, &gem_cfg)
                .expect("Cloud Gemini transcription failed!");
            println!(
                "[Cloud Gemini] {} ms => clean={:?}",
                rgm.latency_ms, rgm.final_text
            );
            assert!(!rgm.final_text.is_empty());

            // Live WebSocket streaming
            let typed_acc = Arc::new(Mutex::new(String::new()));
            let typed_cb_ref = typed_acc.clone();
            let cb: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |piece: &str| {
                typed_cb_ref.lock().unwrap().push_str(piece);
            });
            let mut live_cfg = gem_cfg.clone();
            live_cfg.engine_mode = "live".to_string();
            let live_sess = GeminiLiveSession::start(gem_key, live_cfg, Some(cb));
            for chunk in pcm_bytes.chunks(2048) {
                live_sess.push_pcm16(chunk);
                thread::sleep(Duration::from_millis(22));
            }
            let silence = vec![0u8; 2048];
            for _ in 0..10 {
                live_sess.push_pcm16(&silence);
                thread::sleep(Duration::from_millis(25));
            }
            let (full_txt, live_err, live_mdl) = live_sess.finish_and_flush();
            let streamed = typed_acc.lock().unwrap().clone();
            println!(
                "[Gemini Live WS] model={:?} err={:?} streamed={:?} full={:?}",
                live_mdl, live_err, streamed, full_txt
            );
            assert!(
                live_err.is_none() && !streamed.trim().is_empty(),
                "Gemini Live failed: err={:?} streamed={:?}",
                live_err,
                streamed
            );
        }
    }
}
