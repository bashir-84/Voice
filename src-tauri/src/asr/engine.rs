use crossbeam_channel::bounded;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use uuid::Uuid;

use crate::asr::model_manager::ModelManager;
use crate::asr::session::{spawn_session_worker, ActiveSession, SessionCommand};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionOrigin {
    Studio,
    QuickDictation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecognitionSettings {
    pub language_mode: String, // "fa", "en", "fa,en"
    pub beam_width: usize,     // 1: greedy, 4: default beam
    pub threads: usize,        // 1 to N
    pub auto_threads: bool,
    #[serde(default = "strict_voice_switch_default")]
    pub strict_voice_switch: bool,
}

fn strict_voice_switch_default() -> bool { true }

impl Default for RecognitionSettings {
    fn default() -> Self {
        let logical_cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let default_threads = logical_cpus.clamp(1, 4);

        Self {
            language_mode: "fa".to_string(),
            beam_width: 1, // GREEDY (beam 1) matching tinyasr web demo for instantaneous real-time word typing
            threads: default_threads,
            auto_threads: true,
            strict_voice_switch: strict_voice_switch_default(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VocalModeConfig {
    #[serde(default = "default_vad_threshold")]
    pub vad_threshold: f32,
    #[serde(default = "default_silence_timeout")]
    pub silence_timeout: f32,
    #[serde(default = "default_sound_feedback")]
    pub sound_feedback: bool,
    #[serde(default)]
    pub auto_stop_on_silence: bool,
}

fn default_vad_threshold() -> f32 {
    0.5
}

fn default_silence_timeout() -> f32 {
    3.0
}

fn default_sound_feedback() -> bool {
    true
}

impl Default for VocalModeConfig {
    fn default() -> Self {
        Self {
            vad_threshold: 0.5,
            silence_timeout: 3.0,
            sound_feedback: true,
            auto_stop_on_silence: false,
        }
    }
}

impl VocalModeConfig {
    pub fn from_persisted_json(raw: &str) -> Self {
        serde_json::from_str::<VocalModeConfig>(raw).unwrap_or_default()
    }
}

pub struct AsrEngine {
    pub(super) model_manager: Arc<ModelManager>,
    pub performance: RwLock<super::performance::Performance>,
    settings: Arc<RwLock<RecognitionSettings>>,
    vocal_mode: Arc<RwLock<VocalModeConfig>>,
    custom_dictionary: Arc<RwLock<Vec<String>>>,
    active_session: Arc<RwLock<Option<ActiveSession>>>,
    final_text: Arc<RwLock<String>>,
}

impl AsrEngine {
    pub fn new(model_manager: Arc<ModelManager>) -> Self {
        Self {
            model_manager,
            performance: RwLock::new(Default::default()),
            settings: Arc::new(RwLock::new(RecognitionSettings::default())),
            vocal_mode: Arc::new(RwLock::new(VocalModeConfig::default())),
            custom_dictionary: Arc::new(RwLock::new(Vec::new())),
            active_session: Arc::new(RwLock::new(None)),
            final_text: Arc::new(RwLock::new(String::new())),
        }
    }

    pub fn final_text(&self) -> String {
        self.final_text.read().clone()
    }

    pub fn settings(&self) -> RecognitionSettings {
        self.settings.read().clone()
    }

    pub fn vocal_mode_config(&self) -> VocalModeConfig {
        self.vocal_mode.read().clone()
    }

    pub fn update_vocal_mode_config(&self, cfg: VocalModeConfig) {
        *self.vocal_mode.write() = VocalModeConfig {
            vad_threshold: cfg.vad_threshold.clamp(0.2, 0.8),
            silence_timeout: cfg.silence_timeout.clamp(1.0, 10.0),
            sound_feedback: cfg.sound_feedback,
            auto_stop_on_silence: cfg.auto_stop_on_silence,
        };
    }

    pub fn custom_dictionary(&self) -> Vec<String> {
        self.custom_dictionary.read().clone()
    }

    pub fn update_custom_dictionary(&self, words: Vec<String>) {
        *self.custom_dictionary.write() = words;
    }

    pub fn update_settings(
        &self,
        new_settings: RecognitionSettings,
    ) -> Result<RecognitionSettings, String> {
        if !matches!(new_settings.language_mode.as_str(), "fa" | "en" | "fa,en") {
            return Err("Choose Persian, English, or both.".into());
        }
        if self.is_recording() {
            return Err("Stop recording before changing language.".into());
        }
        let mut s = self.settings.write();
        *s = new_settings;
        log::info!("Updated ASR recognition settings: {:?}", *s);
        Ok(s.clone())
    }

    pub fn ensure_models_loaded(&self) -> Result<Arc<tinyasr::Models>, String> {
        let perf = self.performance.read();
        self.model_manager.acquire(perf.threads())
    }

    pub fn release_idle(&self) {
        let perf = self.performance.read();
        if !perf.warm { self.model_manager.release_idle(); }
    }

    pub fn is_recording(&self) -> bool {
        self.active_session.read().is_some()
    }

    pub fn active_origin(&self) -> Option<SessionOrigin> {
        self.active_session.read().as_ref().map(|s| s.origin)
    }

    pub fn switch_language(&self, id: &str, code: &'static str) -> Result<(), String> {
        let active = self.active_session.read();
        let session = active.as_ref().filter(|s| s.session_id == id)
            .ok_or("Dictation session has ended")?;
        session.command_sender.try_send(SessionCommand::SwitchLanguage(code))
            .map_err(|_| "Dictation worker unavailable".to_string())
    }

    pub fn active_session_id(&self) -> Option<String> {
        self.active_session
            .read()
            .as_ref()
            .map(|s| s.session_id.clone())
    }

    pub fn start_recording(
        &self,
        app: AppHandle,
        models: Arc<tinyasr::Models>,
        origin: SessionOrigin,
        client_session_id: Option<String>,
    ) -> Result<String, String> {
        let cfg = self.performance.read().vocal(self.vocal_mode_config());
        let mut session_guard = self.active_session.write();
        if let Some(active) = session_guard.as_ref() {
            return Err(format!(
                "RECORDING_ALREADY_ACTIVE: A recording session ({:?}, id: {}) is already active.",
                active.origin, active.session_id
            ));
        }

        let session_id = client_session_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        self.update_vocal_mode_config(cfg);
        let (tx, rx) = bounded::<SessionCommand>(256);

        let settings = self.settings.read().clone();
        let dictionary = Arc::clone(&self.custom_dictionary);

        self.final_text.write().clear();
        let recording = app.state::<Arc<crate::recordings::Recordings>>()
            .start(&settings.language_mode)?;
        let history_id = recording.id.clone();
        let handle = spawn_session_worker(
            app,
            session_id.clone(),
            models,
            settings.language_mode,
            settings.beam_width,
            settings.strict_voice_switch,
            dictionary,
            rx,
            Arc::clone(&self.final_text),
            Some(history_id),
            origin,
        );

        let active = ActiveSession {
            recording: parking_lot::Mutex::new(Some(recording)),
            session_id: session_id.clone(),
            origin,
            command_sender: tx,
            worker_handle: Some(handle),
        };

        *session_guard = Some(active);
        log::info!("Recording session started [{:?}]: {}", origin, session_id);
        Ok(session_id)
    }

    pub fn feed_audio(&self, pcm_chunk: Vec<f32>) {
        if let Some(active) = self.active_session.read().as_ref() {
            let mut writer = active.recording.lock();
            if let Some(recording) = writer.as_mut() {
                if let Err(error) = recording.append(&pcm_chunk) {
                    log::error!("Could not archive microphone audio: {error}");
                    *writer = None;
                }
            }
            drop(writer);
            if let Err(e) = active
                .command_sender
                .try_send(SessionCommand::Audio(pcm_chunk))
            {
                log::warn!("Audio queue full or dropped: {e}");
            }
        }
    }

    pub fn stop_recording(&self, origin: SessionOrigin) -> Result<(), String> {
        let mut session_guard = self.active_session.write();
        if let Some(active) = session_guard.as_ref() {
            if active.origin != origin {
                return Err(format!(
                    "Cannot stop recording: active session belongs to {:?}, requested by {:?}",
                    active.origin, origin
                ));
            }
        }

        if let Some(mut active) = session_guard.take() {
            if let Some(recording) = active.recording.get_mut() {
                if let Err(error) = recording.sync() { log::warn!("Could not sync recording: {error}"); }
            }
            let _ = active.command_sender.send(SessionCommand::Finish);
            if let Some(handle) = active.worker_handle.take() {
                handle
                    .join()
                    .map_err(|_| "Recognition worker failed during finalization.".to_string())?;
            }
            log::info!("Recording session stopped: {}", active.session_id);
            Ok(())
        } else {
            Ok(())
        }
    }

    pub fn cancel_recording(&self, origin: SessionOrigin) -> Result<(), String> {
        let mut session_guard = self.active_session.write();
        if let Some(active) = session_guard.as_ref() {
            if active.origin != origin {
                return Err(format!(
                    "Cannot cancel recording: active session belongs to {:?}, requested by {:?}",
                    active.origin, origin
                ));
            }
        }

        if let Some(mut active) = session_guard.take() {
            let _ = active.command_sender.send(SessionCommand::Cancel);
            if let Some(handle) = active.worker_handle.take() {
                let _ = handle.join();
            }
            log::info!(
                "Recording session cancelled [{:?}]: {}",
                origin,
                active.session_id
            );
            Ok(())
        } else {
            Ok(())
        }
    }

    pub fn force_cancel(&self) -> Result<(), String> {
        let mut session_guard = self.active_session.write();
        if let Some(mut active) = session_guard.take() {
            let _ = active.command_sender.send(SessionCommand::Cancel);
            if let Some(handle) = active.worker_handle.take() {
                let _ = handle.join();
            }
            log::info!("Recording session force-cancelled: {}", active.session_id);
        }
        Ok(())
    }
}
