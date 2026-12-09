pub mod asr;
pub mod audio;
pub mod commands;
pub mod optional_online;
pub mod overlay;
pub mod shortcuts;
pub mod storage;
pub mod system;
pub mod tray;
pub mod voiceclip;

use asr::{AsrEngine, ModelManager, RecognitionSettings};
use audio::AudioCapture;
use commands::*;
use shortcuts::manager::{QuickDictationSettings, ShortcutManager};
use std::sync::Arc;
use storage::{Database, SettingsRepository};
use tauri::{Manager, WindowEvent};

pub fn run() {
    env_logger::init();
    let shortcuts = Arc::new(ShortcutManager::new());
    let shortcut_handler = Arc::clone(&shortcuts);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, _, event| {
                    shortcut_handler.handle_shortcut_event(app, event.state())
                })
                .build(),
        )
        .setup(move |app| {
            let data = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&data)?;
            let database = Database::new(&data)?;
            let repo = Arc::new(SettingsRepository::new(database.conn()));
            let models = Arc::new(ModelManager::new(&data));
            let mut locations = vec![PathBuf::from("src-tauri/models"), PathBuf::from("models")];
            if let Ok(resources) = app.path().resource_dir() {
                locations.push(resources.join("models"));
                locations.push(resources);
            }
            models.auto_unpack_bundled_models(&locations);
            if let Ok(Some(active)) = repo.get("active_asr_model") {
                models.set_active_filename(&active);
            }
            let engine = Arc::new(AsrEngine::new(Arc::clone(&models)));
            if let Ok(Some(raw)) = repo.get("recognition_settings") {
                if let Ok(settings) = serde_json::from_str::<RecognitionSettings>(&raw) {
                    let _ = engine.update_settings(settings);
                }
            }
            let saved = repo
                .get("quick_dictation_settings")
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str::<QuickDictationSettings>(&raw).ok())
                .unwrap_or_default();
            let fallback_models = Arc::clone(&models);
            let fallback_repo = Arc::clone(&repo);
            app.manage(Arc::new(optional_online::OnlineState::default()));
            app.manage(models);
            app.manage(Arc::clone(&engine));
            app.manage(Arc::new(AudioCapture::new()));
            app.manage(repo);
            app.manage(Arc::clone(&shortcuts));
            if let Err(error) = shortcuts.update_settings(app.handle(), saved.clone()) {
                log::warn!("Global hotkey unavailable at startup: {error}");
                let mut disabled = saved;
                disabled.enabled = false;
                shortcuts.update_settings(app.handle(), disabled)?;
            }
            tray::manager::TrayManager::setup(app.handle())?;
            std::thread::spawn(move || {
                if let Err(error) = engine.ensure_models_loaded() {
                    log::warn!("Local model preload: {error}");
                    if fallback_models.active_filename() != "en-fa.tzf" {
                        if fallback_models.set_active_model("en-fa.tzf", 4).is_ok() {
                            let _ = fallback_repo.set("active_asr_model", "en-fa.tzf");
                            let _ = fallback_repo.set(
                                "installed_model_blob",
                                "7e05ada18689b74815f301c02157c898bbd855a5",
                            );
                        }
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_model_status,
            import_model_files,
            load_asr_models,
            list_input_devices,
            select_input_device,
            get_recognition_settings,
            update_recognition_settings,
            get_quick_dictation_settings,
            update_quick_dictation_settings,
            trigger_quick_dictation_paste,
            dismiss_quick_dictation,
            start_quick_dictation_session,
            stop_quick_dictation_session,
            cancel_quick_dictation_session,
            get_quick_dictation_state,
            optional_online::get_online_status,
            optional_online::configure_online,
            optional_online::edit_text_online,
            optional_online::transcribe_file_online,
            optional_online::check_app_update,
            optional_online::check_model_update,
            optional_online::install_model_update,
            voiceclip::ui_ready,
            voiceclip::copy_text,
        ])
        .run(tauri::generate_context!())
        .expect("VoiceClip failed to start");
}
use std::path::PathBuf;
