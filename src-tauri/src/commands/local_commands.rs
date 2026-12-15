use crate::asr::{AsrEngine, ModelInfo, ModelManager, RecognitionSettings};
use crate::audio::{AudioCapture, AudioDeviceInfo};
use crate::storage::SettingsRepository;
use std::{path::PathBuf, sync::Arc};
use tauri::State;
use super::offline_audio_file::OfflineJob;
use crate::audio::meeting::Meeting;
use std::sync::atomic::Ordering;

#[tauri::command]
pub fn installed_asr_models(manager: State<'_, Arc<ModelManager>>) -> Vec<String> {
    manager.installed_model_names()
}

#[tauri::command]
pub async fn add_asr_model(
    path: String,
    manager: State<'_, Arc<ModelManager>>,
) -> Result<(), String> {
    let manager = Arc::clone(&manager);
    tauri::async_runtime::spawn_blocking(move || manager.import_additional_model(&PathBuf::from(path)))
        .await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn choose_asr_model(
    filename: String,
    threads: usize,
    manager: State<'_, Arc<ModelManager>>,
    engine: State<'_, Arc<AsrEngine>>,
    meeting: State<'_, Meeting>,
    job: State<'_, Arc<OfflineJob>>,
    repo: State<'_, Arc<SettingsRepository>>,
) -> Result<ModelInfo, String> {
    if engine.is_recording() || meeting.active() || job.running.load(Ordering::Acquire) {
        return Err("Finish the current recording or transcription before switching models.".into());
    }
    let previous = manager.active_filename();
    let _ = threads;
    let threads = engine.performance.read().threads();
    let info = manager.set_active_model(&filename, threads)?;
    if let Err(error) = repo.set("active_asr_model", &filename) {
        manager.set_active_model(&previous, threads)?;
        return Err(error);
    }
    Ok(info)
}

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
    let _ = threads;
    manager.load_models(engine.performance.read().threads())?;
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


#[tauri::command]
pub fn get_audio_source(capture: State<'_, Arc<AudioCapture>>) -> String {
    capture.source()
}

#[tauri::command]
pub fn set_audio_source(
    source: String,
    capture: State<'_, Arc<AudioCapture>>,
    engine: State<'_, Arc<AsrEngine>>,
    repo: State<'_, Arc<SettingsRepository>>,
) -> Result<(), String> {
    if engine.is_recording() || capture.is_capturing() {
        return Err("Stop recording before changing the audio source.".into());
    }
    capture.set_source(source.clone())?;
    repo.set("audio_source", &source)
}
