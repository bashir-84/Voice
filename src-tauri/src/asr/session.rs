use crossbeam_channel::{Receiver, Sender};
use parking_lot::RwLock;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use tauri::{AppHandle, Emitter};

use crate::asr::dictionary::apply_custom_dictionary;
use crate::asr::events::{
    CommitEventPayload, EouEventPayload, LanguageEventPayload, PartialEventPayload,
    StatusEventPayload, WordItem,
};

pub enum SessionCommand {
    Audio(Vec<f32>),
    Finish,
    Cancel,
}

pub struct ActiveSession {
    pub session_id: String,
    pub origin: crate::asr::SessionOrigin,
    pub command_sender: Sender<SessionCommand>,
    pub worker_handle: Option<JoinHandle<()>>,
}

pub fn spawn_session_worker(
    app: AppHandle,
    session_id: String,
    models: Arc<tinyasr::Models>,
    language_mode: String,
    beam_width: usize,
    custom_dictionary: Arc<RwLock<Vec<String>>>,
    command_receiver: Receiver<SessionCommand>,
    final_text: Arc<RwLock<String>>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name(format!("voxlocal-asr-{session_id}"))
        .spawn(move || {
            log::info!("[ASR Worker {session_id}] Started recognition session with langs: {language_mode}, beam: {beam_width}");

            let langs_vec: Vec<&str> = match language_mode.as_str() {
                "fa" => vec!["fa"],
                "en" => vec!["en"],
                _ => vec!["fa", "en"],
            };

            let options = tinyasr::Options {
                start_lang: if language_mode == "en" { "en".to_string() } else { "fa".to_string() },
                beam: beam_width.max(1),
                ..Default::default()
            };

            let mut session = tinyasr::Session::new(&*models, &langs_vec, options);

            let _ = app.emit("asr://status", StatusEventPayload {
                session_id: Some(session_id.clone()),
                status: "recording".to_string(),
                message: None,
            });

            let mut is_cancelled = false;
            let mut last_committed_end: f32 = -1.0;
            let mut committed = Vec::<WordItem>::new();

            while let Ok(cmd) = command_receiver.recv() {
                match cmd {
                    SessionCommand::Audio(pcm_chunk) => {
                        if is_cancelled {
                            continue;
                        }
                        if pcm_chunk.is_empty() {
                            continue;
                        }
                        let events = session.push(&pcm_chunk);
                        let dict_snapshot = custom_dictionary.read().clone();
                        dispatch_events(&app, &session_id, events, &dict_snapshot, &mut last_committed_end, &mut committed);
                    }
                    SessionCommand::Finish => {
                        log::info!("[ASR Worker {session_id}] Finish command received, finalizing remaining audio");
                        let _ = app.emit("asr://status", StatusEventPayload {
                            session_id: Some(session_id.clone()),
                            status: "processing".to_string(),
                            message: Some("Finalizing transcript...".to_string()),
                        });

                        let events = session.finish();
                        let dict_snapshot = custom_dictionary.read().clone();
                        dispatch_events(&app, &session_id, events, &dict_snapshot, &mut last_committed_end, &mut committed);
                        break;
                    }
                    SessionCommand::Cancel => {
                        log::info!("[ASR Worker {session_id}] Session cancelled by user");
                        is_cancelled = true;
                        break;
                    }
                }
            }

            let _ = app.emit("asr://status", StatusEventPayload {
                session_id: Some(session_id.clone()),
                status: if is_cancelled { "cancelled".to_string() } else { "idle".to_string() },
                message: None,
            });

            if !is_cancelled {
                *final_text.write() = crate::voiceclip::words_to_text(&committed, &language_mode);
            }
            log::info!("[ASR Worker {session_id}] Worker thread finished cleanly.");
        })
        .expect("Failed to spawn ASR worker thread")
}

fn dispatch_events(
    app: &AppHandle,
    session_id: &str,
    events: Vec<tinyasr::Event>,
    dictionary: &[String],
    last_committed_end: &mut f32,
    committed: &mut Vec<WordItem>,
) {
    for event in events {
        match event {
            tinyasr::Event::Partial { open, tail } => {
                let valid_open: Vec<WordItem> = open
                    .into_iter()
                    .map(WordItem::from)
                    .filter(|w| *last_committed_end < 0.0 || w.start >= *last_committed_end - 0.05)
                    .collect();
                let valid_tail: Vec<WordItem> = tail
                    .into_iter()
                    .map(WordItem::from)
                    .filter(|w| *last_committed_end < 0.0 || w.start >= *last_committed_end - 0.05)
                    .collect();

                let _ = app.emit(
                    "asr://partial",
                    PartialEventPayload {
                        session_id: session_id.to_string(),
                        open: valid_open,
                        tail: valid_tail,
                    },
                );
            }
            tinyasr::Event::Commit(words) => {
                let raw_valid: Vec<WordItem> = words
                    .into_iter()
                    .map(WordItem::from)
                    .filter(|w| *last_committed_end < 0.0 || w.start >= *last_committed_end - 0.05)
                    .collect();
                let valid_words = apply_custom_dictionary(raw_valid, dictionary);

                if !valid_words.is_empty() {
                    committed.extend(valid_words.iter().cloned());
                    if let Some(last) = valid_words.last() {
                        *last_committed_end = last.end;
                    }
                    log::info!(
                        "[ASR Worker {session_id}] Emitting Commit: {} words (end: {:.2}s)",
                        valid_words.len(),
                        *last_committed_end,
                    );
                    let _ = app.emit(
                        "asr://commit",
                        CommitEventPayload {
                            session_id: session_id.to_string(),
                            words: valid_words,
                        },
                    );
                }
            }
            tinyasr::Event::Language(lang) => {
                let _ = app.emit(
                    "asr://language",
                    LanguageEventPayload {
                        session_id: session_id.to_string(),
                        lang,
                    },
                );
            }
            tinyasr::Event::Eou { at, p } => {
                let _ = app.emit(
                    "asr://eou",
                    EouEventPayload {
                        session_id: session_id.to_string(),
                        at,
                        p,
                    },
                );
            }
        }
    }
}
