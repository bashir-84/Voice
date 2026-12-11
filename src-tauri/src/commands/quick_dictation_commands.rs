#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop_impl {
    use crate::shortcuts::manager::{QuickDictationSettings, ShortcutManager};
    use crate::shortcuts::state_machine::PttState;
    use crate::storage::SettingsRepository;
    use crate::system::paste::paste_text_to_active_app;
    use std::sync::Arc;
    use tauri::{AppHandle, Manager, State};

    #[tauri::command]
    pub fn get_quick_dictation_settings(
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    ) -> Result<QuickDictationSettings, String> {
        Ok(shortcut_mgr.settings())
    }

    #[tauri::command]
    pub fn update_quick_dictation_settings(
        app: AppHandle,
        settings: QuickDictationSettings,
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
        settings_repo: State<'_, Arc<SettingsRepository>>,
    ) -> Result<QuickDictationSettings, String> {
        shortcut_mgr.update_settings(&app, settings.clone())?;

        if let Ok(serialized) = serde_json::to_string(&settings) {
            let _ = settings_repo.set("quick_dictation_settings", &serialized);
        }

        Ok(settings)
    }

    #[tauri::command]
    pub fn trigger_quick_dictation_paste(
        text: String,
        app: AppHandle,
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    ) -> Result<(), String> {
        let owner = app
            .get_webview_window("main")
            .and_then(|window| window.hwnd().ok())
            .map(|hwnd| hwnd.0 as isize)
            .unwrap_or(0);
        shortcut_mgr.dismiss_overlay(&app);
        paste_text_to_active_app(&text, owner)
    }

    #[tauri::command]
    pub fn dismiss_quick_dictation(
        app: AppHandle,
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    ) -> Result<(), String> {
        shortcut_mgr.dismiss_overlay(&app);
        Ok(())
    }

    #[tauri::command]
    pub fn open_in_studio(
        app: AppHandle,
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    ) -> Result<(), String> {
        let _ = crate::overlay::manager::OverlayManager::hide(&app);
        let _ = shortcut_mgr;

        if let Some(main_win) = app.get_webview_window("main") {
            let _ = main_win.show();
            let _ = main_win.unminimize();
            let _ = main_win.set_focus();
        }
        Ok(())
    }

    #[tauri::command]
    pub fn get_quick_dictation_state(
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    ) -> Result<PttState, String> {
        Ok(shortcut_mgr.state())
    }

    #[tauri::command]
    pub fn start_quick_dictation_session(
        app: AppHandle,
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    ) -> Result<(), String> {
        shortcut_mgr.trigger_start(&app, false);
        Ok(())
    }

    #[tauri::command]
    pub async fn stop_quick_dictation_session(app: AppHandle) -> Result<(), String> {
        tauri::async_runtime::spawn_blocking(move || {
            app.state::<Arc<ShortcutManager>>().trigger_stop(&app);
        }).await.map_err(|e| e.to_string())?;
        Ok(())
    }

    #[tauri::command]
    pub fn cancel_quick_dictation_session(
        app: AppHandle,
        shortcut_mgr: State<'_, Arc<ShortcutManager>>,
    ) -> Result<(), String> {
        shortcut_mgr.cancel_dictation_session(&app);
        Ok(())
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop_impl::*;

#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile_stub {
    use serde::{Deserialize, Serialize};

    #[derive(Clone, Debug, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    pub struct QuickDictationSettings {
        pub enabled: bool,
        pub shortcut: String,
        pub mode: String,
        pub auto_paste: bool,
        pub timeout_seconds: u32,
        pub show_waveform: bool,
    }

    impl Default for QuickDictationSettings {
        fn default() -> Self {
            Self {
                enabled: false,
                shortcut: String::new(),
                mode: "toggle".to_string(),
                auto_paste: false,
                timeout_seconds: 15,
                show_waveform: true,
            }
        }
    }

    #[tauri::command]
    pub fn get_quick_dictation_settings() -> Result<QuickDictationSettings, String> {
        Ok(QuickDictationSettings::default())
    }

    #[tauri::command]
    pub fn update_quick_dictation_settings(
        _settings: QuickDictationSettings,
    ) -> Result<QuickDictationSettings, String> {
        Ok(QuickDictationSettings::default())
    }

    #[tauri::command]
    pub fn trigger_quick_dictation_paste(_text: String) -> Result<(), String> {
        Ok(())
    }

    #[tauri::command]
    pub fn dismiss_quick_dictation() -> Result<(), String> {
        Ok(())
    }

    #[tauri::command]
    pub fn open_in_studio() -> Result<(), String> {
        Ok(())
    }

    #[tauri::command]
    pub fn get_quick_dictation_state() -> Result<String, String> {
        Ok("idle".to_string())
    }

    #[tauri::command]
    pub fn start_quick_dictation_session() -> Result<(), String> {
        Err("Use in-app mobile dictation".to_string())
    }

    #[tauri::command]
    pub fn stop_quick_dictation_session() -> Result<(), String> {
        Ok(())
    }

    #[tauri::command]
    pub fn cancel_quick_dictation_session() -> Result<(), String> {
        Ok(())
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile_stub::*;
