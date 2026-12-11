use crate::{asr::AsrEngine, storage::SettingsRepository};

const LIMITS_KEY: &str = "audio_file_limits";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioFileLimits {
    max_mib: u32,
    max_minutes: u32,
}

impl AudioFileLimits {
    fn validate(&self) -> Result<(), String> {
        if !(1..=512).contains(&self.max_mib) || !(1..=60).contains(&self.max_minutes) {
            return Err("Use 1–512 MiB and 1–60 whole minutes.".into());
        }
        Ok(())
    }

    fn load(repo: &SettingsRepository) -> Result<Self, String> {
        let Some(raw) = repo.get(LIMITS_KEY)? else {
            return Ok(Self { max_mib: 64, max_minutes: 5 });
        };
        let limits: Self = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        limits.validate()?;
        Ok(limits)
    }
}

#[tauri::command]
pub fn get_audio_file_limits(repo: State<'_, Arc<SettingsRepository>>) -> Result<AudioFileLimits, String> {
    AudioFileLimits::load(&repo)
}

#[tauri::command]
pub fn save_audio_file_limits(repo: State<'_, Arc<SettingsRepository>>, limits: AudioFileLimits) -> Result<AudioFileLimits, String> {
    limits.validate()?;
    repo.set(LIMITS_KEY, &serde_json::to_string(&limits).map_err(|e| e.to_string())?)?;
    Ok(limits)
}
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
pub struct OfflineJob {
    pub running: AtomicBool,
    pub(crate) cancelled: AtomicBool,
}

#[tauri::command]
pub fn cancel_offline_audio_file(job: State<'_, Arc<OfflineJob>>) {
    job.cancelled.store(true, Ordering::Release);
}

#[tauri::command]
pub async fn transcribe_offline_audio_file(
    app: AppHandle,
    engine: State<'_, Arc<AsrEngine>>,
    job: State<'_, Arc<OfflineJob>>,
    request: tauri::ipc::Request<'_>,
    repo: State<'_, Arc<SettingsRepository>>,
) -> Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected binary audio samples.".into());
    };
    let max_minutes = AudioFileLimits::load(&repo)?.max_minutes;
    if job.running.swap(true, Ordering::AcqRel) {
        return Err("An audio file is already being processed.".into());
    }
    let job = Arc::clone(&job);
    let engine = Arc::clone(&engine);
    job.cancelled.store(false, Ordering::Release);
    let _ = app.emit("voiceclip://audio-file-started", ());
    let bytes = bytes.clone();
    let worker_job = Arc::clone(&job);
    let result = tauri::async_runtime::spawn_blocking(move || {
        if engine.is_recording() { return Err("Stop dictation first.".into()); }
        let (language, pcm) = parse_audio_request(&bytes, max_minutes)?;
        decode(&app, &engine, &worker_job, &pcm, language)
    }).await;
    job.running.store(false, Ordering::Release);
    result.map_err(|e| e.to_string())?
}

pub(crate) fn decode(app: &AppHandle, engine: &AsrEngine, job: &OfflineJob, pcm: &[i16], language: &str) -> Result<String, String> {
    if !matches!(language, "fa" | "en") { return Err("Choose Persian or English.".into()); }
    if job.cancelled.load(Ordering::Acquire) { return Err("Transcription cancelled.".into()); }
    let model = engine.ensure_models_loaded()?;
    let mut session = tinyasr::Session::new(&model, &[language], tinyasr::Options { start_lang: language.into(), ..Default::default() });
    let mut words = Vec::new();
    let mut append = |events: Vec<tinyasr::Event>| {
        for event in events {
            if let tinyasr::Event::Commit(items) = event {
                words.extend(items.into_iter().map(|word| crate::asr::events::WordItem { text: word.text, start: word.start, end: word.end, join: word.join }));
            }
        }
    };
    let chunks = pcm.chunks(16000);
    let count = chunks.len();
    let mut last_progress = std::time::Instant::now();
    for (index, chunk) in chunks.enumerate() {
        if job.cancelled.load(Ordering::Acquire) { return Err("Transcription cancelled.".into()); }
        let samples: Vec<_> = chunk.iter().map(|&sample| f32::from(sample) / 32768.0).collect();
        append(session.push(&samples));
        if last_progress.elapsed().as_millis() >= 250 {
            let _ = app.emit("voiceclip://audio-file-progress", (index as f64 / count as f64).min(0.99));
            last_progress = std::time::Instant::now();
        }
    }
    append(session.finish());
    if job.cancelled.load(Ordering::Acquire) { return Err("Transcription cancelled.".into()); }
    Ok(crate::voiceclip::words_to_text(&words, language))
}

#[tauri::command]
pub async fn export_audio_transcript(
    app: AppHandle, name: String, text: String, format: String,
) -> Result<bool, String> {
    let (label, contents) = match format.as_str() {
        "txt" => ("Plain text", text),
        "md" => ("Markdown", text),
        "html" => {
            let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            ("HTML", format!(
                "<!doctype html><meta charset=\"utf-8\"><title>VoiceClip</title>\n\
                 <div dir=\"auto\" style=\"white-space:pre-wrap;overflow-wrap:anywhere;line-height:1.75\">{escaped}</div>"
            ))
        }
        _ => return Err("Unsupported transcript format.".into()),
    };
    let stem = std::path::Path::new(&name).file_stem()
        .and_then(|stem| stem.to_str()).unwrap_or("VoiceClip");
    let file_name = format!("{stem}.{format}");
    tauri::async_runtime::spawn_blocking(move || {
        let Some(file) = app.dialog().file()
            .set_file_name(file_name)
            .add_filter(label, &[format.as_str()])
            .blocking_save_file()
        else { return Ok(false); };
        let path = file.into_path().map_err(|error| error.to_string())?;
        std::fs::write(path, contents).map_err(|error| error.to_string())?;
        Ok(true)
    }).await.map_err(|error| error.to_string())?
}

fn parse_audio_request(bytes: &[u8], max_minutes: u32) -> Result<(&'static str, Vec<i16>), String> {
    let (language, samples) = bytes.split_first().ok_or("No audio was passed.")?;
    let language = match language {
        0 => "fa",
        1 => "en",
        _ => return Err("Choose Persian or English.".into()),
    };
    if samples.is_empty() || samples.len() % 2 != 0 || samples.len() > 16000 * 60 * max_minutes as usize * 2 {
        return Err(format!("Invalid audio or duration exceeds {max_minutes} minutes."));
    }
    Ok((language, samples.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()))
}
#[cfg(test)]
mod tests {
    use super::parse_audio_request;

    #[test]
    fn saved_duration_limit_changes_accepted_payload_size() {
        let mut request = vec![0; 1 + 16000 * 60 * 2 + 2];
        request[0] = 1;
        assert!(parse_audio_request(&request, 1).is_err());
        assert!(parse_audio_request(&request, 2).is_ok());
    }

    #[test]
    fn invalid_audio_requests_do_not_prevent_a_valid_retry() {
        for bytes in [&[][..], &[2, 0, 0], &[0, 7]] {
            assert!(parse_audio_request(bytes, 5).is_err());
        }
        assert_eq!(parse_audio_request(&[1, 0, 128, 255, 127], 5).unwrap(), ("en", vec![-32768, 32767]));
        assert_eq!(parse_audio_request(&[0, 1, 0], 5).unwrap(), ("fa", vec![1]));
    }
}
