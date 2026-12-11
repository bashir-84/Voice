use crate::{asr::AsrEngine, commands::offline_audio_file::{decode, OfflineJob}, storage::{HistoryRepository, TranscriptRecord}};
use serde::Serialize;
use std::{fs::{self, File}, io::Write, path::PathBuf, sync::{Arc, atomic::Ordering}};
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

pub struct Recordings {
    pub root: PathBuf,
    pub history: HistoryRepository,
}

pub struct Recording {
    pub id: String,
    file: File,
    samples_since_sync: usize,
}

impl Recordings {
    pub fn start(&self, language: &str) -> Result<Recording, String> {
        fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        let id = Uuid::new_v4().to_string();
        let file = File::create(self.path(&id)?).map_err(|e| e.to_string())?;
        self.history.save(&TranscriptRecord {
            id: id.clone(), title: "saved".into(), text: String::new(), srt_content: None,
            language: language.into(), duration_secs: 0.0, word_count: 0,
            created_at: chrono::Utc::now().to_rfc3339(),
        })?;
        Ok(Recording { id, file, samples_since_sync: 0 })
    }

    fn path(&self, id: &str) -> Result<PathBuf, String> {
        let uuid = Uuid::parse_str(id).map_err(|_| "Invalid recording identifier")?;
        Ok(self.root.join(format!("{uuid}.pcm")))
    }

    fn audio(&self, id: &str) -> Result<Vec<u8>, String> {
        let mut bytes = fs::read(self.path(id)?).map_err(|e| e.to_string())?;
        bytes.truncate(bytes.len() & !1);
        if bytes.is_empty() { return Err("No saved audio.".into()); }
        Ok(bytes)
    }

    pub fn finish(&self, id: &str, title: &str, text: String) -> Result<(), String> {
        let mut row = self.history.list_all()?.into_iter().find(|row| row.id == id)
            .ok_or("Recording not found")?;
        row.title = title.into();
        row.word_count = text.split_whitespace().count() as u32;
        row.text = text;
        self.history.save(&row)
    }
}

impl Recording {
    pub fn append(&mut self, samples: &[f32]) -> std::io::Result<()> {
        let bytes: Vec<u8> = samples.iter().flat_map(|&sample| {
            ((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()
        }).collect();
        self.file.write_all(&bytes)?;
        self.samples_since_sync += samples.len();
        if self.samples_since_sync >= 16000 {
            self.file.sync_data()?;
            self.samples_since_sync = 0;
        }
        Ok(())
    }

    pub fn sync(&self) -> std::io::Result<()> { self.file.sync_data() }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentRecording {
    #[serde(flatten)]
    row: TranscriptRecord,
    has_audio: bool,
}

#[tauri::command]
pub fn recent_recordings(store: State<'_, Arc<Recordings>>) -> Result<Vec<RecentRecording>, String> {
    Ok(store.history.list_all()?.into_iter().take(100).map(|mut row| {
        let bytes = store.path(&row.id).ok().and_then(|path| fs::metadata(path).ok())
            .map(|metadata| metadata.len()).unwrap_or(0);
        if bytes >= 2 { row.duration_secs = (bytes / 2) as f64 / 16000.0; }
        RecentRecording { row, has_audio: bytes >= 2 }
    }).collect())
}

#[tauri::command]
pub async fn recording_audio(store: State<'_, Arc<Recordings>>, id: String) -> Result<tauri::ipc::Response, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = store.audio(&id)?;
        let len = u32::try_from(bytes.len()).map_err(|e| e.to_string())?;
        let size = len.checked_add(36).ok_or("Audio too large")?;
        let mut wav = b"RIFF".to_vec();
        wav.extend(size.to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(16000u32.to_le_bytes());
        wav.extend(32000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend(len.to_le_bytes());
        wav.extend(bytes);
        Ok(tauri::ipc::Response::new(wav))
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn retry_recording(
    app: AppHandle, store: State<'_, Arc<Recordings>>, engine: State<'_, Arc<AsrEngine>>,
    job: State<'_, Arc<OfflineJob>>, id: String,
) -> Result<String, String> {
    if job.running.swap(true, Ordering::AcqRel) { return Err("Audio processing is busy.".into()); }
    job.cancelled.store(false, Ordering::Release);
    let worker_job = Arc::clone(&job);
    let store = Arc::clone(&store);
    let engine = Arc::clone(&engine);
    let result = tauri::async_runtime::spawn_blocking(move || {
        if engine.is_recording() { return Err("Stop dictation first.".into()); }
        let row = store.history.list_all()?.into_iter().find(|row| row.id == id).ok_or("Recording not found")?;
        let bytes = store.audio(&id)?;
        let samples: Vec<_> = bytes.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]])).collect();
        let text = decode(&app, &engine, &worker_job, &samples, &row.language)?;
        if !text.trim().is_empty() {
            store.finish(&id, "complete", text.clone())?;
            let _ = app.emit("voiceclip://history", ());
        }
        Ok(text)
    }).await;
    job.running.store(false, Ordering::Release);
    result.map_err(|e| e.to_string())?
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_recording_is_readable_after_reopening_storage() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let open = || Recordings {
            history: HistoryRepository::new(crate::storage::Database::new(&root).unwrap().conn()),
            root: root.join("recordings"),
        };
        let store = open();
        let mut recording = store.start("fa").unwrap();
        recording.append(&vec![0.25; 16000]).unwrap();
        let id = recording.id.clone();
        drop(recording);
        drop(store);

        let reopened = open();
        let rows = reopened.history.list_all().unwrap();
        assert_eq!(rows[0].id, id);
        assert_eq!(rows[0].title, "saved");
        assert_eq!(reopened.audio(&id).unwrap().len(), 32000);
        reopened.finish(&id, "complete", "recovered text".into()).unwrap();
        assert_eq!(reopened.history.list_all().unwrap()[0].text, "recovered text");
        drop(reopened);
        fs::remove_dir_all(root).unwrap();
    }
}
