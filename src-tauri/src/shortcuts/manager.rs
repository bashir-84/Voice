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

    pub fn handle_shortcut_event(&self, app: &AppHandle, state: ShortcutState) {
        if !self.settings.read().enabled {
            return;
        }

        match state {
            ShortcutState::Pressed => {
                if !self.key_down.swap(true, Ordering::SeqCst) {
                    if self.state() == PttState::Recording {
                        let app_ui = app.clone();
                        let _ = app.run_on_main_thread(move || {
                            let _ = OverlayManager::hide(&app_ui);
                        });
                    }
                    let app = app.clone();
                    std::thread::spawn(move || {
                        let manager = app.state::<Arc<ShortcutManager>>();
                        manager.trigger_start(&app, true);
                    });
                }
            }
            ShortcutState::Released => {
                self.key_down.store(false, Ordering::SeqCst);
            }
        }
    }

    fn start_quick_dictation(&self, app: &AppHandle, from_shortcut: bool) {
        let asr_engine = app.state::<Arc<AsrEngine>>();
        let audio_capture = app.state::<Arc<AudioCapture>>();

        // 1. Check if studio or another session is recording
        if app.state::<crate::audio::meeting::Meeting>().active() || asr_engine.is_recording() || app.state::<Arc<crate::commands::offline_audio_file::OfflineJob>>().running.load(Ordering::Acquire) {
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
    }

    pub fn cancel_dictation_session(&self, app: &AppHandle) {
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
        log::info!("Stopping Quick Dictation session...");
        let asr_engine = app.state::<Arc<AsrEngine>>();
        let audio_capture = app.state::<Arc<AudioCapture>>();
        {
            let mut state = self.state_machine.write();
            if state.state() != PttState::Recording {
                return;
            }
            state.on_press();
        }

        if self.shortcut_session.load(Ordering::SeqCst) {
            let _ = OverlayManager::hide(app);
        }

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
        let copied = if text.trim().is_empty() {
            Ok(())
        } else {
            crate::system::paste::set_clipboard_text(&text, owner)
        };
        let mut pasted = false;
        let mut delivery_error = copied.err();
        if delivery_error.is_none() && !text.trim().is_empty() && (self.settings().auto_paste || self.shortcut_session.load(Ordering::SeqCst)) {
                match crate::system::paste::paste_text_to_active_app(&text, owner) {
                Ok(()) => {
                    pasted = true;
                    self.state_machine.write().reset_to_idle();
                }
                Err(error) => {
                    delivery_error = Some(error);
                }
            }
        }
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
