#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop_impl {
    use std::sync::Arc;
    use tauri::{AppHandle, State};

    use crate::asr::AsrEngine;
    use crate::shortcuts::manager::ShortcutManager;
    use crate::shortcuts::state_machine::PttState;
    use crate::storage::SettingsRepository;
    use crate::wake_word::{
        VoiceActivationSettings, VoiceActivationStatusPayload, WakeWordService,
        VOICE_ACTIVATION_SETTINGS_KEY,
    };

    pub fn is_voice_activation_paused_for_recording(
        asr_engine: &AsrEngine,
        shortcut_mgr: &ShortcutManager,
    ) -> bool {
        if asr_engine.is_recording() {
            return true;
        }

        matches!(
            shortcut_mgr.state(),
            PttState::Starting | PttState::Recording | PttState::Finalizing | PttState::Result
        )
    }

    #[tauri::command]
    pub fn get_voice_activation_settings(
        wake_word: State<'_, Arc<WakeWordService>>,
    ) -> Result<VoiceActivationSettings, String> {
        Ok(wake_word.settings())
    }

    #[tauri::command]
    pub fn update_voice_activation_settings(
        _app: AppHandle,
        settings: VoiceActivationSettings,
        wake_word: State<'_, Arc<WakeWordService>>,
        settings_repo: State<'_, Arc<SettingsRepository>>,
        asr_engine: State<'_, Arc<AsrEngine>>,
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    ) -> Result<VoiceActivationSettings, String> {
        let busy = is_voice_activation_paused_for_recording(&asr_engine, &shortcut_mgr);
        let updated = wake_word.update_settings(settings, busy)?;

        if let Ok(serialized) = serde_json::to_string(&updated) {
            let _ = settings_repo.set(VOICE_ACTIVATION_SETTINGS_KEY, &serialized);
        }

        Ok(updated)
    }

    #[tauri::command]
    pub fn get_voice_activation_status(
        wake_word: State<'_, Arc<WakeWordService>>,
    ) -> Result<VoiceActivationStatusPayload, String> {
        Ok(wake_word.status())
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop_impl::*;

#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile_stub {
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct VoiceActivationSettings {
        pub enabled: bool,
        pub wake_phrase: String,
        pub mode: String,
        pub sensitivity: String,
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct VoiceActivationStatusPayload {
        pub enabled: bool,
        pub state: String,
        pub wake_phrase: String,
        pub mode: String,
        pub sensitivity: String,
        pub error_message: Option<String>,
        pub model_ready: bool,
    }

    #[tauri::command]
    pub fn get_voice_activation_settings() -> Result<VoiceActivationSettings, String> {
        Ok(VoiceActivationSettings {
            enabled: false,
            wake_phrase: "hey_voxa".to_string(),
            mode: "wake_only".to_string(),
            sensitivity: "balanced".to_string(),
        })
    }

    #[tauri::command]
    pub fn update_voice_activation_settings(
        _settings: VoiceActivationSettings,
    ) -> Result<VoiceActivationSettings, String> {
        get_voice_activation_settings()
    }

    #[tauri::command]
    pub fn get_voice_activation_status() -> Result<VoiceActivationStatusPayload, String> {
        Ok(VoiceActivationStatusPayload {
            enabled: false,
            state: "disabled".to_string(),
            wake_phrase: "hey_voxa".to_string(),
            mode: "wake_only".to_string(),
            sensitivity: "balanced".to_string(),
            error_message: None,
            model_ready: false,
        })
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile_stub::*;

