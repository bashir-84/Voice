pub mod asr;
mod app_update;
pub mod audio;
pub mod commands;
pub mod optional_online;
mod recordings;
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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(app_update::InstallInProgress::default())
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
            app.manage(Arc::new(recordings::Recordings {
                root: data.join("recordings"),
                history: storage::HistoryRepository::new(database.conn()),
            }));
            let repo = Arc::new(SettingsRepository::new(database.conn()));
            let models = Arc::new(ModelManager::new(&data));
            let mut locations = vec![PathBuf::from("src-tauri/models"), PathBuf::from("models")];
            if let Ok(resources) = app.path().resource_dir() {
                locations.push(resources.join("models"));
                locations.push(resources);
            }
            models.auto_unpack_bundled_models(&locations);
            let bundled_name = "shenava-rizeh-v1.6.tzf";
            if !models.installed_model_names().iter().any(|name| name == bundled_name) {
                if let Ok(resources) = app.path().resource_dir() {
                    let bundled = resources.join("models").join(bundled_name);
                    if bundled.is_file() {
                        if let Err(error) = models.import_additional_model(&bundled) {
                            log::warn!("Could not install bundled Shenava model: {error}");
                        }
                    }
                }
            }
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
            app.manage(Arc::new(commands::offline_audio_file::OfflineJob::default()));
            app.manage(models);
            app.manage(Arc::clone(&engine));
            let capture = AudioCapture::new();
            if let Ok(Some(source)) = repo.get("audio_source") {
                let _ = capture.set_source(source);
            }
            app.manage(Arc::new(capture));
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
                } else if window.label() == "quick-dictation" {
                    api.prevent_close();
                    let manager = window.state::<Arc<ShortcutManager>>();
                    if manager.state() == crate::shortcuts::state_machine::PttState::Recording {
                        manager.cancel_dictation_session(window.app_handle());
                    } else {
                        let _ = window.hide();
                    }
                }
            }
        })
        .manage(audio::meeting::Meeting::default())
        .invoke_handler(tauri::generate_handler![
            app_update::check_stable_update,
            app_update::install_stable_update,
            app_update::open_voiceclip_releases,
            recordings::recent_recordings,
            recordings::recording_audio,
            recordings::retry_recording,
            commands::offline_audio_file::transcribe_offline_audio_file,
            commands::offline_audio_file::get_audio_file_limits,
            commands::offline_audio_file::save_audio_file_limits,
            commands::offline_audio_file::cancel_offline_audio_file,
            commands::offline_audio_file::export_audio_transcript,
            get_model_status,
            installed_asr_models,
            add_asr_model,
            choose_asr_model,
            import_model_files,
            load_asr_models,
            audio::meeting::start_meeting,
            audio::meeting::stop_meeting,
            audio::meeting::list_meetings,
            audio::meeting::recover_meeting,
            audio::meeting::save_meeting,
            list_input_devices,
            select_input_device,
            get_audio_source,
            set_audio_source,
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
            open_in_studio,
            voiceclip::ui_ready,
            voiceclip::resize_dictation_preview,
            voiceclip::copy_text,
        ])
        .run(tauri::generate_context!())
        .expect("VoiceClip failed to start");
}
use std::path::PathBuf;
