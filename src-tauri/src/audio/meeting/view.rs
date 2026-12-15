use super::{atomic_write, checked_folder, Meeting};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::{self, File}, io::{Read, Seek, SeekFrom}, path::Path, sync::atomic::Ordering};
use tauri::{AppHandle, Manager, http::{Request, Response}};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Annotations {
    notes: String,
    names: BTreeMap<String, String>,
    labels: BTreeMap<String, String>,
    marks: BTreeMap<String, Mark>,
}

#[derive(Serialize, Deserialize)]
struct Mark { ms: u64, title: String }

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Change {
    Notes { value: String },
    Name { key: String, value: String },
    Label { key: String, value: String },
    Bookmark { key: String, ms: u64 },
    Title { key: String, value: String },
}

fn read(folder: &Path) -> Result<Annotations, String> {
    match fs::read(folder.join("annotations-v1.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| "Invalid meeting annotations".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Annotations::default()),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub async fn meeting_annotations(app: AppHandle, id: String, change: Option<Change>) -> Result<Annotations, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let folder = checked_folder(&app, &id)?;
        let Some(change) = change else { return read(&folder); };
        // Independent of the ASR/finalization lock. Serialize read-modify-write across windows.
        let mut options = File::options();
        options.create(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        let _lock = options.open(folder.join(".annotations.lock")).map_err(|e| e.to_string())?;
        let mut data = read(&folder)?;
        let short = |s: &str| s.chars().count() <= 100 && !s.chars().any(char::is_control);
        match change {
            Change::Notes { value } if value.len() <= 1_000_000 => data.notes = value,
            Change::Name { key, value } if matches!(key.as_str(), "microphone" | "system") && short(&value) => {
                data.names.insert(key, value);
            }
            Change::Label { key, value } if !key.is_empty() && key.len() <= 256 && short(&value) => {
                if value.is_empty() { data.labels.remove(&key); } else { data.labels.insert(key, value); }
            }
            Change::Bookmark { key, ms } if uuid::Uuid::parse_str(&key).is_ok() && ms <= 134_217_728 => {
                data.marks.entry(key).or_insert(Mark { ms, title: String::new() });
            }
            Change::Title { key, value } if short(&value) => {
                data.marks.get_mut(&key).ok_or("Unknown bookmark")?.title = value;
            }
            _ => return Err("Invalid meeting annotation".into()),
        }
        let bytes = serde_json::to_vec(&data).map_err(|e| e.to_string())?;
        atomic_write(&folder.join("annotations-v1.json"), &bytes).map_err(|e| e.to_string())?;
        Ok(data)
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn meeting_position(app: AppHandle, id: String) -> Result<u64, String> {
    let state = app.state::<Meeting>();
    let active = state.0.try_lock().ok_or("Meeting busy")?;
    let running = active.as_ref().filter(|r| r.id == id && !r.stop.load(Ordering::Acquire))
        .ok_or("Meeting ended")?;
    Ok(running.paused.recorded_ms())
}

// WebView2 asks for ranges. Only the finalized WAV for this UUID is addressable.
pub fn audio(app: &AppHandle, request: Request<Vec<u8>>) -> Option<Response<Vec<u8>>> {
    if !matches!(request.method().as_str(), "GET" | "HEAD") { return None; }
    let folder = checked_folder(app, request.uri().path().strip_prefix('/')?).ok()?;
    let path = ["meeting.wav", "microphone.wav", "system.wav"].iter()
        .map(|name| folder.join(name)).find(|path| path.is_file())?;
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    if size <= 44 { return None; }
    let mut response = Response::builder().header("Content-Type", "audio/wav")
        .header("Accept-Ranges", "bytes").header("Cache-Control", "no-store");
    if request.method().as_str() == "HEAD" {
        return response.header("Content-Length", size).body(Vec::new()).ok();
    }
    let (start, end) = match request.headers().get("range") {
        None => (0, size - 1),
        Some(range) => {
            let (left, right) = range.to_str().ok()?.strip_prefix("bytes=")?.split_once('-')?;
            if left.is_empty() { (size.saturating_sub(right.parse().ok()?), size - 1) }
            else { (left.parse::<u64>().ok()?, if right.is_empty() { size - 1 } else { right.parse::<u64>().ok()?.min(size - 1) }) }
        }
    };
    if start > end {
        return response.status(416).header("Content-Range", format!("bytes */{size}")).body(Vec::new()).ok();
    }
    let end = end.min(start + 1024 * 1024 - 1);
    if request.headers().contains_key("range") || end + 1 < size {
        response = response.status(206).header("Content-Range", format!("bytes {start}-{end}/{size}"));
    }
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = vec![0; (end - start + 1) as usize];
    file.read_exact(&mut bytes).ok()?;
    response.header("Content-Length", bytes.len()).body(bytes).ok()
}
