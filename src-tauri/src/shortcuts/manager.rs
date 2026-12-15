use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::asr::{AsrEngine, SessionOrigin};
use crate::audio::AudioCapture;
use crate::overlay::manager::OverlayManager;
use crate::shortcuts::state_machine::{PttMode, PttState, PttStateMachine};
use crate::system::foreground_window::capture_foreground_window;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickDictationSettings {
    pub enabled: bool,
    pub shortcut: String, // e.g. "Ctrl+Shift+Space"
    pub mode: PttMode,    // PushToTalk | Toggle
    pub auto_paste: bool,
    pub timeout_seconds: u32,
    pub show_waveform: bool,
}

impl Default for QuickDictationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            shortcut: "Ctrl+Shift+Space".to_string(),
            mode: PttMode::Toggle,
            auto_paste: false,
            timeout_seconds: 15,
            show_waveform: true,
        }
    }
}

pub struct ShortcutManager {
    settings: Arc<RwLock<QuickDictationSettings>>,
    state_machine: Arc<RwLock<PttStateMachine>>,
    registered_shortcut: Arc<RwLock<Option<String>>>,
    last_session_id: Arc<RwLock<Option<String>>>,
    key_down: AtomicBool,
    shortcut_session: AtomicBool,
    capturing_shortcut: AtomicBool,
    capture_transition: parking_lot::Mutex<()>,
    paused: AtomicBool,
}

impl ShortcutManager {
    pub fn new() -> Self {
        let settings = QuickDictationSettings::default();
        let mode = settings.mode;
        Self {
            settings: Arc::new(RwLock::new(settings)),
            state_machine: Arc::new(RwLock::new(PttStateMachine::new(mode))),
            registered_shortcut: Arc::new(RwLock::new(None)),
            last_session_id: Arc::new(RwLock::new(None)),
            key_down: AtomicBool::new(false),
            shortcut_session: AtomicBool::new(false),
            capturing_shortcut: AtomicBool::new(false),
            capture_transition: parking_lot::Mutex::new(()),
            paused: AtomicBool::new(false),
        }
    }

    pub fn settings(&self) -> QuickDictationSettings {
        self.settings.read().clone()
    }

    pub fn state(&self) -> PttState {
        self.state_machine.read().state()
    }

    pub fn trigger_start(&self, app: &AppHandle, from_shortcut: bool) {
        let mut state = self.state_machine.write();
        match state.state() {
            PttState::Recording => {
                drop(state);
                self.stop_quick_dictation(app);
            }
            PttState::Starting | PttState::Finalizing => {}
            _ => {
                state.on_press();
                drop(state);
                self.shortcut_session.store(from_shortcut, Ordering::SeqCst);
                self.start_quick_dictation(app, from_shortcut);
            }
        }
    }

    pub fn trigger_stop(&self, app: &AppHandle) {
        self.stop_quick_dictation(app);
    }

    pub fn update_settings(
        &self,
        app: &AppHandle,
        new_settings: QuickDictationSettings,
    ) -> Result<(), String> {
        if self.state() == PttState::Recording {
            return Err("Stop recording before changing shortcuts.".into());
        }
        self.register_shortcut(app, &new_settings.shortcut, new_settings.enabled)?;
        *self.settings.write() = new_settings.clone();
        self.state_machine.write().set_mode(new_settings.mode);

        Ok(())
    }

    pub fn register_shortcut(
        &self,
        app: &AppHandle,
        shortcut_str: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let next = if enabled {
            Some(
                shortcut_str
                    .parse::<Shortcut>()
                    .map_err(|e| format!("Invalid shortcut: {e}"))?,
            )
        } else {
            None
        };
        let previous = self.registered_shortcut.read().clone();
        if enabled && previous.as_deref() == Some(shortcut_str) {
            return Ok(());
        }
        // Register the new binding first so a conflict does not lose the old binding.
        if let Some(shortcut) = next {
            app.global_shortcut()
                .register(shortcut)
                .map_err(|e| format!("Shortcut unavailable: {e}"))?;
        }
        if let Some(previous) = previous {
            if let Ok(shortcut) = previous.parse::<Shortcut>() {
                let _ = app.global_shortcut().unregister(shortcut);
            }
        }
        *self.registered_shortcut.write() = if enabled {
            Some(shortcut_str.into())
        } else {
            None
        };
        Ok(())
    }

    pub fn set_shortcut_capture(&self, enabled: bool) {
        self.capturing_shortcut.store(enabled, Ordering::Release);
        self.key_down.store(false, Ordering::Release);
    }

    pub fn handle_shortcut_event(&self, app: &AppHandle, state: ShortcutState) {
        if self.capturing_shortcut.load(Ordering::Acquire) || !self.settings.read().enabled {
            return;
        }

        match state {
            ShortcutState::Pressed => {
                if !self.key_down.swap(true, Ordering::SeqCst) {
                    let app = app.clone();
                    std::thread::spawn(move || {
                        let manager = app.state::<Arc<ShortcutManager>>();
                        manager.trigger_start(&app, true);
                    });
                }
            }
            ShortcutState::Released => {
                self.key_down.store(false, Ordering::SeqCst);
                if self.shortcut_session.load(Ordering::Acquire) && self.settings().mode == PttMode::PushToTalk {
                    let app = app.clone();
                    std::thread::spawn(move || app.state::<Arc<ShortcutManager>>().trigger_stop(&app));
                }
            }
        }
    }

    fn start_quick_dictation(&self, app: &AppHandle, from_shortcut: bool) {
        let asr_engine = app.state::<Arc<AsrEngine>>();
        let audio_capture = app.state::<Arc<AudioCapture>>();

        // 1. Check if studio or another session is recording
        let meeting = app.state::<crate::audio::meeting::Meeting>();
        let priority = asr_engine.performance.read().priority;
        if asr_engine.is_recording() || (meeting.active() && !(priority && meeting.repairing()))
            || (!priority && app.state::<Arc<crate::commands::offline_audio_file::OfflineJob>>().running.load(Ordering::Acquire)) {
            log::warn!(
                "Cannot start Quick Dictation: another recording session is already active."
            );
            let _ = app.emit(
                "quick-dictation://error",
                "RECORDING_ALREADY_ACTIVE: Recording is already in progress.",
            );
            self.state_machine.write().on_error();
            return;
        }

        // 2. Capture active foreground window BEFORE overlay opens
        if !crate::voiceclip::is_ui_ready() {
            let _ = app.emit(
                "quick-dictation://error",
                "VoiceClip is still starting. Try again.",
            );
            self.state_machine.write().on_error();
            return;
        }
        capture_foreground_window();
        let _ = OverlayManager::hide(app);
        if from_shortcut {
            let app_ui = app.clone();
            let _ = app.run_on_main_thread(move || {
                let manager = app_ui.state::<Arc<ShortcutManager>>();
                if matches!(manager.state(), PttState::Starting | PttState::Recording) {
                    OverlayManager::position(&app_ui, 248.0, 72.0, true);
                    let _ = OverlayManager::show(&app_ui, true);
                }
            });
        }
        let models = match asr_engine.ensure_models_loaded() {
            Ok(models) => models,
            Err(error) => {
                let _ = app.emit("quick-dictation://error", format!("MODEL_ERROR: {error}"));
                self.state_machine.write().on_error();
                return;
            }
        };
        let session_result =
            asr_engine.start_recording(app.clone(), models, SessionOrigin::QuickDictation, None);

        // 3. Start recognition session with QuickDictation origin
        let session_id = match session_result {
            Ok(sid) => sid,
            Err(e) => {
                log::error!("Failed to start ASR session: {e}");
                let _ = app.emit("quick-dictation://error", e);
                self.state_machine.write().on_error();
                return;
            }
        };

        *self.last_session_id.write() = Some(session_id.clone());

        // 5. Start microphone capture
        if let Err(e) = audio_capture.start_capture(app.clone(), Arc::clone(&asr_engine)) {
            log::error!("Failed to start microphone: {e}");
            let _ = asr_engine.cancel_recording(SessionOrigin::QuickDictation);
            let _ = app.emit("quick-dictation://error", format!("MIC_ERROR: {e}"));
            self.state_machine.write().on_error();
            return;
        }

        // 6. Modal overlay centered at bottom of active desktop monitor and shown on main thread

        // 7. Notify state machine and UI
        self.state_machine.write().on_started();
        let _ = app.emit("quick-dictation://started", session_id);
        if from_shortcut && self.settings().mode == PttMode::PushToTalk && !self.key_down.load(Ordering::Acquire) {
            self.stop_quick_dictation(app);
        }
    }

    pub fn set_paused(&self, app: &AppHandle, id: &str, pause: bool) -> Result<(), String> {
        let _transition = self.capture_transition.lock();
        let engine = app.state::<Arc<AsrEngine>>();
        if self.state() != PttState::Recording || engine.active_session_id().as_deref() != Some(id)
            || engine.active_origin() != Some(SessionOrigin::QuickDictation) {
            return Err("This dictation is no longer active.".into());
        }
        if self.paused.load(Ordering::Acquire) == pause { return Ok(()); }
        let capture = app.state::<Arc<AudioCapture>>();
        if pause { capture.stop_capture(); }
        else { capture.start_capture(app.clone(), Arc::clone(&engine))?; }
        self.paused.store(pause, Ordering::Release);
        let _ = app.emit("quick-dictation://paused", serde_json::json!({ "sessionId": id, "paused": pause }));
        Ok(())
    }

    pub fn cancel_dictation_session(&self, app: &AppHandle) {
        let _transition = self.capture_transition.lock();
        self.paused.store(false, Ordering::Release);
        log::info!("Cancelling Quick Dictation session...");
        let asr_engine = app.state::<Arc<AsrEngine>>();
        let audio_capture = app.state::<Arc<AudioCapture>>();

        audio_capture.stop_capture();
        let _ = asr_engine.cancel_recording(SessionOrigin::QuickDictation);
        self.state_machine.write().reset_to_idle();
        let _ = OverlayManager::hide(app);
        let _ = app.emit("quick-dictation://dismissed", ());
    }

    fn stop_quick_dictation(&self, app: &AppHandle) {
        let _transition = self.capture_transition.lock();
        self.stop_locked(app);
    }

    pub fn stop_on_silence(&self, app: &AppHandle, expected: &str) {
        let _transition = self.capture_transition.lock();
        if self.paused.load(Ordering::Acquire) ||
            app.state::<Arc<AsrEngine>>().active_session_id().as_deref() != Some(expected) { return; }
        self.stop_locked(app);
    }

    fn stop_locked(&self, app: &AppHandle) {
        log::info!("Stopping Quick Dictation session...");
        let asr_engine = app.state::<Arc<AsrEngine>>();
        let audio_capture = app.state::<Arc<AudioCapture>>();
        if !self.state_machine.write().request_stop() { return; }

        if self.shortcut_session.load(Ordering::SeqCst) {
            let _ = OverlayManager::hide(app);
        }

        self.paused.store(false, Ordering::Release);
        // Stop capture, flush resampler, finalize ASR session
        audio_capture.stop_capture();
        if let Err(error) = asr_engine.stop_recording(SessionOrigin::QuickDictation) {
            self.state_machine.write().on_error();
            let _ = app.emit("quick-dictation://error", error);
            return;
        }

        self.state_machine.write().on_finalized();

        let text = asr_engine.final_text();
        let owner = app
            .get_webview_window("main")
            .and_then(|window| window.hwnd().ok())
            .map(|hwnd| hwnd.0 as isize)
            .unwrap_or(0);
        let settings = self.settings();
        let should_paste = settings.auto_paste
            || (self.shortcut_session.load(Ordering::Acquire) && settings.mode == PttMode::PushToTalk);
        let mut pasted = false;
        let delivery_error = if text.trim().is_empty() {
            None
        } else if should_paste {
            match crate::system::paste::paste_text_to_active_app(&text, owner) {
                Ok(()) => {
                    pasted = true;
                    self.state_machine.write().reset_to_idle();
                    None
                }
                Err(error) => Some(error),
            }
        } else {
            crate::system::paste::set_clipboard_text(&text, owner).err()
        };
        let _ = app.emit(
            "voiceclip://result",
            crate::voiceclip::DictationResult {
                session_id: self.last_session_id.read().clone().unwrap_or_default(),
                text,
                pasted,
                error: delivery_error,
            },
        );
        let _ = app.emit("quick-dictation://finalized", ());
    }

    pub fn dismiss_overlay(&self, app: &AppHandle) {
        self.state_machine.write().reset_to_idle();
        let _ = OverlayManager::hide(app);
        let _ = app.emit("quick-dictation://dismissed", ());
    }
}
