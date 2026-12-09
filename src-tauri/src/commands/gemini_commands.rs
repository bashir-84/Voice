use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

use crate::commands::file_commands::{
    FileTranscribeProgressPayload, FileTranscriptionManager, FileTranscriptionResult,
};
use crate::storage::SettingsRepository;
use crate::system::gemini::{
    enhance_text_with_gemini, test_gemini_api, transcribe_audio_file_with_gemini,
    transcribe_audio_pcm_with_gemini, ExecutionMode, ExecutionModePayload, GeminiPromptPreset,
    GeminiSettingsPublic, GeminiSettingsUpdate, GeminiState, GeminiTestResult, EXECUTION_MODE_KEY,
    GEMINI_SETTINGS_KEY,
};

pub const EXECUTION_MODE_CHANGED_EVENT: &str = "execution-mode://changed";

#[tauri::command]
pub fn get_gemini_settings(
    gemini: State<'_, Arc<GeminiState>>,
) -> Result<GeminiSettingsPublic, String> {
    Ok(gemini.public_settings())
}

#[tauri::command]
pub fn save_gemini_settings(
    app: AppHandle,
    settings: GeminiSettingsUpdate,
    gemini: State<'_, Arc<GeminiState>>,
    settings_repo: State<'_, Arc<SettingsRepository>>,
) -> Result<GeminiSettingsPublic, String> {
    let updated = gemini.apply_update(settings)?;
    let serialized = serde_json::to_string(&updated)
        .map_err(|e| format!("Failed to serialize Gemini settings: {e}"))?;
    settings_repo.set(GEMINI_SETTINGS_KEY, &serialized)?;
    let _ = app.emit(
        EXECUTION_MODE_CHANGED_EVENT,
        gemini.execution_mode_payload(),
    );
    Ok(updated.to_public())
}

#[tauri::command]
pub fn delete_gemini_api_key(
    app: AppHandle,
    gemini: State<'_, Arc<GeminiState>>,
    settings_repo: State<'_, Arc<SettingsRepository>>,
) -> Result<GeminiSettingsPublic, String> {
    let updated = gemini.clear_api_key();
    let serialized = serde_json::to_string(&updated)
        .map_err(|e| format!("Failed to serialize Gemini settings: {e}"))?;
    settings_repo.set(GEMINI_SETTINGS_KEY, &serialized)?;
    settings_repo.set(EXECUTION_MODE_KEY, "\"offline\"")?;
    let _ = app.emit(
        EXECUTION_MODE_CHANGED_EVENT,
        gemini.execution_mode_payload(),
    );
    Ok(updated.to_public())
}

#[tauri::command]
pub async fn test_gemini_connection(
    api_key: Option<String>,
    model: Option<String>,
    gemini: State<'_, Arc<GeminiState>>,
) -> Result<GeminiTestResult, String> {
    let snapshot = gemini.settings_snapshot();
    let effective_key = api_key
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .unwrap_or(snapshot.api_key);
    let effective_model = model
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .unwrap_or(snapshot.model);

    tauri::async_runtime::spawn_blocking(move || test_gemini_api(&effective_key, &effective_model))
        .await
        .map_err(|e| format!("Gemini test task failed: {e}"))
}

#[tauri::command]
pub fn get_execution_mode(
    gemini: State<'_, Arc<GeminiState>>,
) -> Result<ExecutionModePayload, String> {
    Ok(gemini.execution_mode_payload())
}

#[tauri::command]
pub fn set_execution_mode(
    app: AppHandle,
    mode: ExecutionMode,
    gemini: State<'_, Arc<GeminiState>>,
    settings_repo: State<'_, Arc<SettingsRepository>>,
) -> Result<ExecutionModePayload, String> {
    let payload = gemini.set_execution_mode(mode)?;
    let mode_json = serde_json::to_string(&mode)
        .map_err(|e| format!("Failed to serialize execution mode: {e}"))?;
    settings_repo.set(EXECUTION_MODE_KEY, &mode_json)?;
    let _ = app.emit(EXECUTION_MODE_CHANGED_EVENT, payload.clone());
    Ok(payload)
}

#[tauri::command]
pub async fn enhance_transcript_with_gemini(
    text: String,
    preset: Option<GeminiPromptPreset>,
    gemini: State<'_, Arc<GeminiState>>,
) -> Result<String, String> {
    let snapshot = gemini.settings_snapshot();
    if snapshot.api_key.trim().is_empty() {
        return Err("GEMINI_KEY_REQUIRED: No Gemini API key configured.".to_string());
    }
    let instruction = preset
        .unwrap_or(snapshot.preset)
        .instruction(&snapshot.custom_prompt);

    tauri::async_runtime::spawn_blocking(move || {
        enhance_text_with_gemini(&snapshot.api_key, &snapshot.model, &instruction, &text)
    })
    .await
    .map_err(|e| format!("Gemini enhancement task failed: {e}"))?
}

/// Transcribe raw audio PCM (f32, mono) using Gemini's multimodal API.
/// Called by Quick Dictation overlay when execution mode is Online.
#[tauri::command]
pub async fn transcribe_pcm_with_gemini(
    samples: Vec<f32>,
    sample_rate: u32,
    language_mode: Option<String>,
    gemini: State<'_, Arc<GeminiState>>,
) -> Result<String, String> {
    let snapshot = gemini.settings_snapshot();
    if snapshot.api_key.trim().is_empty() {
        return Err("GEMINI_KEY_REQUIRED: No Gemini API key configured.".to_string());
    }
    if gemini.execution_mode() != ExecutionMode::Online {
        return Err("Execution mode is not Online.".to_string());
    }
    if samples.is_empty() {
        return Err("No audio samples provided.".to_string());
    }
    let lang = language_mode.unwrap_or_else(|| "fa,en".to_string());
    tauri::async_runtime::spawn_blocking(move || {
        transcribe_audio_pcm_with_gemini(
            &snapshot.api_key,
            &snapshot.model,
            &samples,
            sample_rate,
            &lang,
        )
    })
    .await
    .map_err(|e| format!("Gemini PCM transcription task failed: {e}"))?
}

/// Transcribe an audio file using Gemini multimodal API (online mode).
/// Emits the same `file-transcribe://progress` / `file-transcribe://done` / `file-transcribe://error`
/// events as the offline path so the FileTranscription UI remains unchanged.
#[tauri::command]
pub async fn start_file_transcription_online(
    app: AppHandle,
    file_path: String,
    language_mode: Option<String>,
    gemini: State<'_, Arc<GeminiState>>,
    file_manager: State<'_, Arc<FileTranscriptionManager>>,
) -> Result<String, String> {
    use std::sync::atomic::Ordering;

    let snapshot = gemini.settings_snapshot();
    if snapshot.api_key.trim().is_empty() {
        return Err("GEMINI_KEY_REQUIRED: No Gemini API key configured.".to_string());
    }
    if gemini.execution_mode() != ExecutionMode::Online {
        return Err("Execution mode is not Online.".to_string());
    }

    let lang = language_mode.unwrap_or_else(|| "fa,en".to_string());
    let path_buf = std::path::PathBuf::from(&file_path);

    let mime_type = match path_buf
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_lowercase())
        .as_deref()
    {
        Some("mp3") => "audio/mp3",
        Some("wav") => "audio/wav",
        Some("ogg") => "audio/ogg",
        Some("flac") => "audio/flac",
        Some("aac") => "audio/aac",
        Some("m4a") | Some("mp4") => "audio/mp4",
        Some("webm") => "audio/webm",
        _ => "audio/wav",
    }
    .to_string();

    let job_id = uuid::Uuid::new_v4().to_string();
    let thread_job_id = job_id.clone();

    file_manager.cancel_flag.store(false, Ordering::SeqCst);
    let cancel_flag = Arc::clone(&file_manager.cancel_flag);

    tauri::async_runtime::spawn(async move {
        // Read the audio file bytes
        let file_bytes = match std::fs::read(&path_buf) {
            Ok(bytes) => bytes,
            Err(e) => {
                let _ = app.emit(
                    "file-transcribe://error",
                    format!("Cannot read audio file: {e}"),
                );
                return;
            }
        };

        // Rough duration from byte size
        let duration_secs = (file_bytes.len() as f32 / 32000.0).max(1.0);

        if cancel_flag.load(Ordering::SeqCst) {
            let _ = app.emit("file-transcribe://cancelled", thread_job_id);
            return;
        }

        // Emit initial progress so the UI shows the waveform bar
        let _ = app.emit(
            "file-transcribe://progress",
            FileTranscribeProgressPayload {
                job_id: thread_job_id.clone(),
                progress: 0.05,
                current_secs: 0.0,
                total_secs: duration_secs,
                new_words: vec![],
            },
        );

        let api_key = snapshot.api_key.clone();
        let model = snapshot.model.clone();
        let lang_clone = lang.clone();
        let mime_clone = mime_type.clone();

        let result = tauri::async_runtime::spawn_blocking(move || {
            transcribe_audio_file_with_gemini(
                &api_key,
                &model,
                &file_bytes,
                &mime_clone,
                &lang_clone,
            )
        })
        .await;

        if cancel_flag.load(Ordering::SeqCst) {
            let _ = app.emit("file-transcribe://cancelled", thread_job_id);
            return;
        }

        match result {
            Ok(Ok(text)) => {
                let _ = app.emit(
                    "file-transcribe://progress",
                    FileTranscribeProgressPayload {
                        job_id: thread_job_id.clone(),
                        progress: 1.0,
                        current_secs: duration_secs,
                        total_secs: duration_secs,
                        new_words: vec![],
                    },
                );
                let _ = app.emit(
                    "file-transcribe://done",
                    FileTranscriptionResult {
                        text,
                        words: vec![],
                        srt_content: String::new(),
                        duration_secs,
                        language: lang,
                    },
                );
            }
            Ok(Err(e)) => {
                let _ = app.emit("file-transcribe://error", e);
            }
            Err(e) => {
                let _ = app.emit(
                    "file-transcribe://error",
                    format!("Gemini transcription task panicked: {e}"),
                );
            }
        }
    });

    Ok(job_id)
}

