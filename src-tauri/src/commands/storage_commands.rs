use crate::asr::{parse_dictionary_json, AsrEngine, VocalModeConfig};
use crate::storage::{HistoryRepository, SettingsRepository, TranscriptRecord};
use std::sync::Arc;
use tauri::State;

#[tauri::command]
pub fn get_history(
    history_repo: State<'_, Arc<HistoryRepository>>,
) -> Result<Vec<TranscriptRecord>, String> {
    history_repo.list_all()
}

#[tauri::command]
pub fn save_transcript(
    record: TranscriptRecord,
    history_repo: State<'_, Arc<HistoryRepository>>,
) -> Result<(), String> {
    history_repo.save(&record)
}

#[tauri::command]
pub fn delete_history_item(
    id: String,
    history_repo: State<'_, Arc<HistoryRepository>>,
) -> Result<bool, String> {
    history_repo.delete(&id)
}

#[tauri::command]
pub fn clear_history(history_repo: State<'_, Arc<HistoryRepository>>) -> Result<(), String> {
    history_repo.clear()
}

#[tauri::command]
pub fn get_app_setting(
    key: String,
    settings_repo: State<'_, Arc<SettingsRepository>>,
) -> Result<Option<String>, String> {
    settings_repo.get(&key)
}

#[tauri::command]
pub fn set_app_setting(
    key: String,
    value: String,
    settings_repo: State<'_, Arc<SettingsRepository>>,
    asr_engine: State<'_, Arc<AsrEngine>>,
) -> Result<(), String> {
    settings_repo.set(&key, &value)?;
    match key.as_str() {
        "custom_dictionary" => {
            asr_engine.update_custom_dictionary(parse_dictionary_json(&value));
        }
        "vocal_mode_config" => {
            asr_engine.update_vocal_mode_config(VocalModeConfig::from_persisted_json(&value));
        }
        _ => {}
    }
    Ok(())
}

