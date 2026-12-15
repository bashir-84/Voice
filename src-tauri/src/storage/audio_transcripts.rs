use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use tauri::{Emitter, Manager, State};

const MIGRATION: &str = "audio_transcripts_migrated_v1";

pub struct AudioTranscripts(Arc<Mutex<Connection>>, AtomicBool);

impl AudioTranscripts {
    pub fn new(conn: Arc<Mutex<Connection>>) -> Self { Self(conn, AtomicBool::new(false)) }

    pub fn request_quit_flush(&self, window: &tauri::WebviewWindow) -> bool {
        self.1.load(Ordering::Acquire) && window.emit("voiceclip://flush-before-quit", ()).is_ok()
    }
}

#[tauri::command]
pub fn enable_audio_transcript_quit_flush(window: tauri::WebviewWindow, store: State<'_, AudioTranscripts>) {
    if window.label() == "main" { store.1.store(true, Ordering::Release); }
}

#[tauri::command]
pub fn finish_audio_transcript_quit(window: tauri::WebviewWindow, saved: bool) {
    if window.label() != "main" { return; }
    if saved { window.app_handle().exit(0); }
    else {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    id: String,
    name: String,
    updated_at: i64,
    #[serde(default)]
    revision: i64,
}

#[derive(Serialize, Deserialize)]
pub struct Transcript {
    #[serde(flatten)]
    summary: Summary,
    text: String,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
}

fn valid(row: &Transcript) -> bool {
    valid_id(&row.summary.id) && !row.summary.name.is_empty()
        && (0..=8_640_000_000_000_000).contains(&row.summary.updated_at)
}

fn db_error(err: rusqlite::Error) -> String {
    // SQLite errors can include SQL details. Keep private transcript content out of errors.
    match err {
        rusqlite::Error::SqliteFailure(code, _) => format!("Audio transcript database error: {:?}", code.code),
        _ => "Could not read or write audio transcripts.".into(),
    }
}

fn migration_done(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT EXISTS(SELECT 1 FROM settings WHERE key = ?1)", [MIGRATION], |row| row.get(0))
}

#[tauri::command]
pub fn audio_transcript_migration_done(store: State<'_, AudioTranscripts>) -> Result<bool, String> {
    migration_done(&store.0.lock()).map_err(db_error)
}

#[tauri::command]
pub fn migrate_audio_transcripts(window: tauri::WebviewWindow, store: State<'_, AudioTranscripts>,
    rows: Vec<serde_json::Value>) -> Result<usize, String> {
    if window.label() != "main" { return Err("Only the main window can migrate audio transcripts.".into()); }
    let mut conn = store.0.lock();
    let tx = conn.transaction().map_err(db_error)?;
    if migration_done(&tx).map_err(db_error)? { return Ok(0); }
    let mut skipped = 0;
    for row in rows {
        let Ok(row) = serde_json::from_value::<Transcript>(row) else {
            skipped += 1;
            continue;
        };
        if !valid(&row) {
            skipped += 1;
            continue;
        }
        tx.execute(
            "INSERT INTO audio_file_transcripts (id, name, text, updated_at, revision)
             VALUES (?1, ?2, ?3, ?4, 1)
             ON CONFLICT(id) DO NOTHING",
            params![row.summary.id, row.summary.name, row.text, row.summary.updated_at],
        ).map_err(db_error)?;
    }
    tx.execute("INSERT INTO settings (key, value) VALUES (?1, '1')", [MIGRATION]).map_err(db_error)?;
    tx.commit().map_err(db_error)?;
    Ok(skipped)
}

#[tauri::command]
pub fn list_audio_transcripts(store: State<'_, AudioTranscripts>) -> Result<Vec<Summary>, String> {
    let conn = store.0.lock();
    let mut query = conn.prepare(
        "SELECT id, name, updated_at, revision FROM audio_file_transcripts
         WHERE deleted = 0 ORDER BY updated_at DESC, id",
    ).map_err(db_error)?;
    let rows = query.query_map([], |row| Ok(Summary {
        id: row.get(0)?, name: row.get(1)?, updated_at: row.get(2)?, revision: row.get(3)?,
    })).map_err(db_error)?;
    rows.collect::<Result<_, _>>().map_err(db_error)
}

#[tauri::command]
pub fn get_audio_transcript(store: State<'_, AudioTranscripts>, id: String) -> Result<Option<Transcript>, String> {
    store.0.lock().query_row(
        "SELECT id, name, updated_at, revision, text FROM audio_file_transcripts WHERE id = ?1 AND deleted = 0",
        [id], |row| Ok(Transcript {
            summary: Summary { id: row.get(0)?, name: row.get(1)?, updated_at: row.get(2)?, revision: row.get(3)? },
            text: row.get(4)?,
        }),
    ).optional().map_err(db_error)
}

#[tauri::command]
pub fn save_audio_transcript(store: State<'_, AudioTranscripts>, row: Transcript) -> Result<i64, String> {
    if !valid(&row) { return Err("Invalid audio transcript.".into()); }
    let Summary { id, name, updated_at, revision } = row.summary;
    let conn = store.0.lock();
    let changed = if revision == 0 {
        conn.execute(
            "INSERT INTO audio_file_transcripts (id, name, text, updated_at, revision)
             VALUES (?1, ?2, ?3, ?4, 1) ON CONFLICT(id) DO NOTHING",
            params![id, name, row.text, updated_at],
        )
    } else {
        conn.execute(
            "UPDATE audio_file_transcripts SET name = ?2, text = ?3, updated_at = ?4, revision = revision + 1
             WHERE id = ?1 AND revision = ?5 AND deleted = 0",
            params![id, name, row.text, updated_at, revision],
        )
    }.map_err(db_error)?;
    if changed == 0 { return Err("The saved transcript changed or was deleted. Export your draft to keep a copy.".into()); }
    Ok(revision + 1)
}

#[tauri::command]
pub fn delete_audio_transcript(store: State<'_, AudioTranscripts>, id: String) -> Result<(), String> {
    if !valid_id(&id) { return Err("Invalid transcript id.".into()); }
    store.0.lock().execute(
        "INSERT INTO audio_file_transcripts (id, name, text, updated_at, revision, deleted)
         VALUES (?1, '', '', 0, 1, 1)
         ON CONFLICT(id) DO UPDATE SET deleted = 1, text = '', name = '', revision = revision + 1",
        [id],
    ).map_err(db_error)?;
    Ok(())
}
