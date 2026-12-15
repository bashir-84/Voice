use crate::{asr::AsrEngine, commands::offline_audio_file::{decode, OfflineJob}, storage::{HistoryRepository, SettingsRepository, TranscriptRecord}};
use serde::Serialize;
use std::{fs::{self, File}, io::Write, path::PathBuf, sync::{Arc, atomic::Ordering}};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

// Serialize staging with recovery. SQLite membership decides whether a staged
// file belongs back in trash or an already committed permanent deletion.
static HISTORY_IO: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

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
    fn recover_purges(&self) -> Result<(),String> {
        if !self.root.exists() { return Ok(()); }
        if self.root.is_symlink() { return Err("Invalid recordings directory".into()); }
        let mut conn = self.history.conn.lock();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        for item in fs::read_dir(&self.root).map_err(|e| e.to_string())? {
            let staged = item.map_err(|e| e.to_string())?.path();
            if staged.extension().is_none_or(|ext| ext != "purging") || staged.is_symlink() { continue; }
            let Some(id) = staged.file_stem().and_then(|s| s.to_str()) else { continue };
            let Ok(path) = self.path(id) else { continue };
            let committed: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM recording_purges WHERE id=?1)", [id], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            if committed {
                fs::remove_file(&staged).map_err(|e| e.to_string())?;
            } else if !path.try_exists().map_err(|e| e.to_string())? &&
                tx.query_row("SELECT EXISTS(SELECT 1 FROM recording_info WHERE id=?1 AND trash=1)", [id], |r| r.get::<_,bool>(0))
                    .map_err(|e| e.to_string())? {
                fs::rename(&staged,path).map_err(|e| e.to_string())?;
            }
        }
        tx.execute("DELETE FROM recording_purges",[]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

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
        if uuid.to_string() != id || self.root.is_symlink() { return Err("Invalid recording path".into()); }
        let path = self.root.join(format!("{uuid}.pcm"));
        if path.is_symlink() { return Err("Invalid recording link".into()); }
        Ok(path)
    }

    fn audio(&self, id: &str) -> Result<Vec<u8>, String> {
        let mut bytes = fs::read(self.path(id)?).map_err(|e| e.to_string())?;
        bytes.truncate(bytes.len() & !1);
        if bytes.is_empty() { return Err("No saved audio.".into()); }
        Ok(bytes)
    }

    pub fn finish(&self, id: &str, title: &str, text: String) -> Result<(), String> {
        let count = text.split_whitespace().count() as u32;
        let changed = self.history.conn.lock().execute(
            "UPDATE transcripts SET title=?2,text=?3,word_count=?4 WHERE id=?1 AND
             NOT EXISTS(SELECT 1 FROM recording_info WHERE id=?1 AND trash=1)",
            rusqlite::params![id,title,text,count]).map_err(|e| e.to_string())?;
        if changed == 0 { return Err("Recording unavailable".into()); }
        Ok(())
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
    size_bytes: u64,
    name: String,
    starred: bool,
    trash: bool,
}

#[tauri::command]
pub async fn recent_recordings(store: State<'_, Arc<Recordings>>) -> Result<Vec<RecentRecording>, String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = HISTORY_IO.lock();
        store.recover_purges()?;
        let info = {
            let conn = store.history.conn.lock();
            let mut stmt = conn.prepare("SELECT id,name,starred,trash FROM recording_info").map_err(|e| e.to_string())?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_,String>(0)?, (r.get::<_,String>(1)?,r.get::<_,bool>(2)?,r.get::<_,bool>(3)?))))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<std::collections::HashMap<_,_>,_>>().map_err(|e| e.to_string())?
        };
        Ok(store.history.list_all()?.into_iter().filter_map(|mut row| {
            let path = store.path(&row.id).ok()?;
            let bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            if bytes >= 2 { row.duration_secs = (bytes / 2) as f64 / 16000.0; }
            let (name, starred, trash) = info.get(&row.id).cloned().unwrap_or_default();
            Some(RecentRecording { row, has_audio: bytes >= 2, size_bytes: bytes, name, starred, trash })
        }).collect())
    }).await.map_err(|e| e.to_string())?
}

fn history_limit(repo: &SettingsRepository) -> Result<u32, String> {
    Ok(repo.get("recording_history_limit")?.and_then(|value| value.parse::<u32>().ok())
        .filter(|value| (1..=10000).contains(value)).unwrap_or(100))
}

#[tauri::command]
pub fn get_history_limit(repo: State<'_, Arc<SettingsRepository>>) -> Result<u32, String> {
    history_limit(&repo)
}

#[tauri::command]
pub fn set_history_limit(app: AppHandle, repo: State<'_, Arc<SettingsRepository>>, limit: u32) -> Result<(), String> {
    if !(1..=10000).contains(&limit) { return Err("Choose a history limit between 1 and 10,000.".into()); }
    repo.set("recording_history_limit", &limit.to_string())?;
    let _ = app.emit("voiceclip://history", ());
    Ok(())
}

pub(crate) fn open_folder(path: PathBuf) -> Result<(), String> {
    fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    std::process::Command::new("explorer.exe").arg(path).spawn()
        .map(|_| ()).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn open_recordings_folder(store: State<'_, Arc<Recordings>>) -> Result<(), String> {
    open_folder(store.root.clone())
}

#[tauri::command]
pub async fn manage_recordings(app: AppHandle, store: State<'_, Arc<Recordings>>, ids: Vec<String>,
    action: String, value: Option<String>, days: Option<u32>, confirmed: Option<bool>) -> Result<(), String> {
    let store = Arc::clone(&store);
    let worker = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<(),String> {
        let _guard = HISTORY_IO.lock();
        store.recover_purges()?;
        let apply = || -> Result<(),String> {
        if ids.is_empty() { return Err("No recordings selected".into()); }
        if worker.state::<Arc<AsrEngine>>().is_recording() ||
            worker.state::<Arc<OfflineJob>>().running.load(Ordering::Acquire) {
            return Err("Finish recording or transcription first.".into());
        }
        let mut conn = store.history.conn.lock();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        for id in ids {
            let path = store.path(&id)?;
            let (trash,starred,created): (bool,bool,String) = tx.query_row(
                "SELECT COALESCE(i.trash,0),COALESCE(i.starred,0),t.created_at FROM transcripts t
                 LEFT JOIN recording_info i ON i.id=t.id WHERE t.id=?1", [&id],
                 |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(|e| e.to_string())?;
            if trash != matches!(action.as_str(),"restore"|"purge") { return Err("History changed".into()); }
            if action == "cleanup" {
                let age = days.filter(|d| (1..=36500).contains(d)).ok_or("Invalid age")?;
                let date = chrono::DateTime::parse_from_rfc3339(&created).map_err(|e| e.to_string())?;
                if starred || date >= chrono::Utc::now() - chrono::Duration::days(age.into()) || confirmed != Some(true) {
                    return Err("Review cleanup selection again".into());
                }
            }
            tx.execute("INSERT OR IGNORE INTO recording_info(id) VALUES(?1)", [&id]).map_err(|e| e.to_string())?;
            match action.as_str() {
                "rename" => {
                    let name = value.as_deref().ok_or("Missing name")?.trim();
                    if name.chars().count()>100 || name.chars().any(char::is_control) { return Err("Invalid name".into()); }
                    tx.execute("UPDATE recording_info SET name=?2 WHERE id=?1", [id.as_str(),name])
                }
                "star" | "unstar" => tx.execute("UPDATE recording_info SET starred=?2 WHERE id=?1", rusqlite::params![id,action=="star"]),
                "restore" | "trash" | "cleanup" => tx.execute("UPDATE recording_info SET trash=?2 WHERE id=?1", rusqlite::params![id,action!="restore"]),
                "purge" if confirmed == Some(true) => {
                    if path.try_exists().map_err(|e| e.to_string())? {
                        let staged = path.with_extension("purging");
                        if staged.try_exists().map_err(|e| e.to_string())? || staged.is_symlink() { return Err("Pending file conflict".into()); }
                        fs::rename(path,staged).map_err(|e| e.to_string())?;
                        tx.execute("INSERT INTO recording_purges(id) VALUES(?1)",[&id]).map_err(|e| e.to_string())?;
                    }
                    tx.execute("DELETE FROM recording_info WHERE id=?1",[&id]).map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM transcripts WHERE id=?1",[&id])
                }
                _ => return Err("Invalid history action".into()),
            }.map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
        };
        let result = apply();
        if action == "purge" { store.recover_purges()?; }
        result
    }).await.map_err(|e| e.to_string())?;
    let _ = app.emit("voiceclip://history", ());
    result
}

#[tauri::command]
pub async fn export_recordings(store: State<'_, Arc<Recordings>>, ids: Vec<String>, destination: String) -> Result<usize,String> {
    let store = Arc::clone(&store);
    tauri::async_runtime::spawn_blocking(move || {
        let dir = PathBuf::from(destination);
        if !dir.is_absolute() || !dir.is_dir() { return Err("Invalid destination".to_string()); }
        let mut count = 0;
        for id in ids {
            store.path(&id)?;
            let text: String = store.history.conn.lock().query_row(
                "SELECT text FROM transcripts WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM recording_info WHERE id=?1 AND trash=1)",
                [&id], |r| r.get(0)).map_err(|e| e.to_string())?;
            if text.trim().is_empty() { continue; }
            for n in 0u64.. {
                let suffix = if n==0 { String::new() } else { format!("-{n}") };
                match File::options().write(true).create_new(true).open(dir.join(format!("VoiceClip-{id}{suffix}.txt"))) {
                    Ok(mut f) => {
                        f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
                        count+=1;
                        break;
                    }
                    Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
        Ok(count)
    }).await.map_err(|e| e.to_string())?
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
        if engine.is_recording() || app.state::<crate::audio::meeting::Meeting>().active() { return Err("Stop recording first.".into()); }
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
