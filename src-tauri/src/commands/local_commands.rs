use crate::asr::{AsrEngine, ModelInfo, ModelManager, RecognitionSettings};
use crate::audio::{AudioCapture, AudioDeviceInfo};
use crate::storage::SettingsRepository;
use std::{path::PathBuf, sync::Arc};
use tauri::State;

#[tauri::command]
pub fn get_model_status(manager: State<'_, Arc<ModelManager>>) -> ModelInfo {
    manager.refresh_status();
    manager.get_info()
}
#[tauri::command]
pub fn import_model_files(
    asr_path: String,
    vad_path: String,
    manager: State<'_, Arc<ModelManager>>,
    engine: State<'_, Arc<AsrEngine>>,
) -> Result<ModelInfo, String> {
    if engine.is_recording() {
        return Err("Stop recording before importing models.".into());
    }
    manager.import_model_files(&PathBuf::from(asr_path), &PathBuf::from(vad_path))
}
#[tauri::command]
pub fn load_asr_models(
    threads: Option<usize>,
    manager: State<'_, Arc<ModelManager>>,
    engine: State<'_, Arc<AsrEngine>>,
) -> Result<ModelInfo, String> {
    if engine.is_recording() {
        return Err("Stop recording before loading models.".into());
    }
    manager.load_models(threads.unwrap_or(4).clamp(1, 16))?;
    Ok(manager.get_info())
}
#[tauri::command]
pub fn list_input_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    crate::audio::list_input_devices()
}
#[tauri::command]
pub fn select_input_device(
    device_name: Option<String>,
    capture: State<'_, Arc<AudioCapture>>,
    engine: State<'_, Arc<AsrEngine>>,
) -> Result<(), String> {
    if engine.is_recording() {
        return Err("Stop recording before changing microphone.".into());
    }
    capture.set_selected_device(device_name);
    Ok(())
}
#[tauri::command]
pub fn get_recognition_settings(engine: State<'_, Arc<AsrEngine>>) -> RecognitionSettings {
    engine.settings()
}
#[tauri::command]
pub fn update_recognition_settings(
    settings: RecognitionSettings,
    engine: State<'_, Arc<AsrEngine>>,
    repo: State<'_, Arc<SettingsRepository>>,
) -> Result<RecognitionSettings, String> {
    let mut settings = settings;
    settings.beam_width = settings.beam_width.clamp(1, 4);
    settings.threads = settings.threads.clamp(1, 16);
    let updated = engine.update_settings(settings)?;
    repo.set(
        "recognition_settings",
        &serde_json::to_string(&updated).map_err(|e| e.to_string())?,
    )?;
    Ok(updated)
}
