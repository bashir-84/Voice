use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;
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
    SwitchLanguage(&'static str),
    Finish,
    Cancel,
}

pub struct ActiveSession {
    pub recording: Mutex<Option<crate::recordings::Recording>>,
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
    strict_voice_switch: bool,
    custom_dictionary: Arc<RwLock<Vec<String>>>,
    command_receiver: Receiver<SessionCommand>,
    final_text: Arc<RwLock<String>>,
    history_id: Option<String>,
    origin: super::SessionOrigin,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name(format!("voxlocal-asr-{session_id}"))
        .spawn(move || {
            let personal = super::personal_dictionary::Dictionary::snapshot(&app);
            let mut voice_actions = super::voice_actions::CommandState::new(&app,
                origin == super::SessionOrigin::QuickDictation);
            log::info!("[ASR Worker {session_id}] Started recognition session with langs: {language_mode}, beam: {beam_width}");

            let mut preferred = LanguagePreference {
                strict: strict_voice_switch,
                code: if language_mode == "en" { "en" } else { "fa" },
                last_command_end: -1.0,
                preview: Vec::new(),
                suppressed_phrase: None,
            };
            let options = tinyasr::Options {
                start_lang: preferred.code.to_owned(),
                beam: beam_width.max(1),
                ..Default::default()
            };
            let mut session = tinyasr::Session::new(&*models, &["fa", "en"], options);
            session.prefer_language(preferred.code);

            let _ = app.emit("asr://status", StatusEventPayload {
                session_id: Some(session_id.clone()),
                status: "recording".to_string(),
                message: None,
            });

            let mut is_cancelled = false;
            let mut last_committed_end: f32 = -1.0;
            let mut committed = Vec::<WordItem>::new();
            let mut checkpoint = String::new();
            let mut last_probed_pause = -1.0;

            while let Ok(cmd) = command_receiver.recv() {
                match cmd {
                    SessionCommand::SwitchLanguage(code) => {
                        let Some(events) = session.switch_at_boundary(code, preferred.strict) else {
                            let _ = app.emit("asr://warning", (&session_id, "language"));
                            continue;
                        };
                        let dict = custom_dictionary.read().clone();
                        dispatch_events(&app, &session_id, events, &dict, &mut last_committed_end,
                            &mut committed, &mut preferred, &personal, &mut voice_actions, false);
                        preferred.preview.clear();
                        preferred.code = code;
                        preferred.last_command_end = last_committed_end.max(0.0);
                        preferred.suppressed_phrase = None;
                        emit_dictation_text(&app, &session_id, &committed, &[], &preferred, &personal, &dict);
                    }
                    SessionCommand::Audio(pcm_chunk) => {
                        if is_cancelled {
                            continue;
                        }
                        if pcm_chunk.is_empty() {
                            continue;
                        }
                        let events = session.push(&pcm_chunk);
                        let has_commit = events.iter().any(|event| matches!(event, tinyasr::Event::Commit(_)));
                        let other = if preferred.code == "en" { "fa" } else { "en" };
                        let previous_language = preferred.code;
                        if let Some((start, end, phrase)) = session.probe_paused_phrase(last_probed_pause, other) {
                            last_probed_pause = end;
                            if language_command(&phrase) == Some(other) {
                                preferred.suppress_and_switch(start, end, other);
                            }
                        }
                        let dict_snapshot = custom_dictionary.read().clone();
                        dispatch_events(&app, &session_id, events, &dict_snapshot, &mut last_committed_end, &mut committed, &mut preferred, &personal, &mut voice_actions, session.silence_seconds() >= 0.45);
                        preferred.apply_paused_command(session.silence_seconds());
                        if preferred.code != previous_language {
                            let (preview, _) = without_language_commands(&preferred.preview);
                            emit_dictation_text(&app, &session_id, &committed, &preview, &preferred, &personal, &dict_snapshot);
                        }
                        if preferred.is_locked() {
                            session.lock_language(preferred.code);
                        } else {
                            session.prefer_language(preferred.code);
                        }
                        if has_commit {
                            if let Some(id) = &history_id {
                                use tauri::Manager;
                                let text = personal.render_dictation(&super::repeated_correction::collapse(&committed), &custom_dictionary.read());
                                if text != checkpoint {
                                    let store = app.state::<Arc<crate::recordings::Recordings>>();
                                    match store.finish(id, "saved", text.clone()) {
                                        Ok(()) => checkpoint = text,
                                        Err(error) => {
                                            log::error!("Transcript checkpoint failed: {error}");
                                            let _ = app.emit("asr://warning", (&session_id, "backup"));
                                        }
                                    }
                                }
                            }
                        }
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
                        dispatch_events(&app, &session_id, events, &dict_snapshot, &mut last_committed_end, &mut committed, &mut preferred, &personal, &mut voice_actions, false);
                        voice_actions.finish(&mut committed);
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
                *final_text.write() = personal.render_dictation(&super::repeated_correction::collapse(&committed), &custom_dictionary.read());
            }
            if let Some(id) = history_id {
                use tauri::Manager;
                let store = app.state::<Arc<crate::recordings::Recordings>>();
                let text = if is_cancelled { personal.render_dictation(&super::repeated_correction::collapse(&committed), &custom_dictionary.read()) } else { final_text.read().clone() };
                let status = if is_cancelled { "cancelled" } else if text.is_empty() { "saved" } else { "complete" };
                if let Err(error) = store.finish(&id, status, text) {
                    log::warn!("Could not update recording history: {error}");
                }
                let _ = app.emit("voiceclip://history", ());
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
    preferred: &mut LanguagePreference,
    personal: &super::personal_dictionary::Dictionary,
    commands: &mut super::voice_actions::CommandState,
    paused_boundary: bool,
) {
    let last_commit = events.iter().rposition(|event| matches!(event, tinyasr::Event::Commit(_)));
    for (index, event) in events.into_iter().enumerate() {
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

                preferred.preview = valid_open.iter().chain(&valid_tail)
                    .filter(|word| !preferred.is_suppressed(word)).cloned().collect();
                let (preview, _) = without_language_commands(&preferred.preview);
                emit_dictation_text(app, session_id, committed, &preview, preferred, personal, dictionary);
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
                if raw_valid.is_empty() || raw_valid.last().is_some_and(|last| last.end <= *last_committed_end) {
                    continue;
                }
                if let Some(last) = raw_valid.last() {
                    *last_committed_end = last.end;
                }
                preferred.preview.clear();
                let visible: Vec<_> = raw_valid.into_iter().filter(|word| !preferred.is_suppressed(word)).collect();
                let (spoken, command) = without_language_commands(&visible);
                if let Some(command) = command {
                    preferred.apply(command);
                }
                let valid_words = apply_custom_dictionary(spoken.clone(), dictionary);

                if !valid_words.is_empty() {
                    if commands.consume(committed, spoken, paused_boundary && last_commit == Some(index), preferred.code, personal) {
                        #[cfg(not(any(target_os = "android", target_os = "ios")))]
                        {
                            use tauri::Manager;
                            let app = app.clone();
                            let id = session_id.to_owned();
                            std::thread::spawn(move || {
                                let shortcuts = app.state::<std::sync::Arc<crate::shortcuts::manager::ShortcutManager>>();
                                let _ = shortcuts.set_paused(&app, &id, true);
                            });
                        }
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
                emit_dictation_text(app, session_id, committed, &[], preferred, personal, dictionary);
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

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DictationPreview<'a> {
    session_id: &'a str,
    text: String,
    preferred_language: &'a str,
    language_locked: bool,
}

#[cfg(test)]
fn dictation_text(words: &[WordItem]) -> String {
    crate::voiceclip::words_to_text(&super::repeated_correction::collapse(words), "fa,en")
}

fn emit_dictation_text(
    app: &AppHandle, session_id: &str, committed: &[WordItem], preview: &[WordItem], preferred: &LanguagePreference,
    personal: &super::personal_dictionary::Dictionary, legacy: &[String],
) {
    let words: Vec<_> = committed.iter().chain(preview).cloned().collect();
    let _ = app.emit("voiceclip://dictation-preview", DictationPreview {
        session_id,
        text: personal.render_dictation(&super::repeated_correction::collapse(&words), legacy),
        preferred_language: preferred.code,
        language_locked: preferred.is_locked(),
    });
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SpokenLanguage {
    code: &'static str,
    end: f32,
}

struct LanguagePreference {
    strict: bool,
    code: &'static str,
    last_command_end: f32,
    preview: Vec<WordItem>,
    suppressed_phrase: Option<(f32, f32)>,
}

impl LanguagePreference {
    fn is_locked(&self) -> bool {
        self.strict && self.last_command_end >= 0.0
    }


    fn is_suppressed(&self, word: &WordItem) -> bool {
        let middle = (word.start + word.end) / 2.0;
        self.suppressed_phrase.is_some_and(|(start, end)| middle >= start - 0.1 && middle <= end + 0.1)
    }

    fn suppress_and_switch(&mut self, start: f32, end: f32, code: &'static str) {
        if self.apply(SpokenLanguage { code, end }) {
            self.suppressed_phrase = Some((start, end));
            self.preview.retain(|word| {
                let middle = (word.start + word.end) / 2.0;
                middle < start - 0.1 || middle > end + 0.1
            });
        }
    }


    fn apply(&mut self, command: SpokenLanguage) -> bool {
        // A later commit can revise the timestamp of a command already handled in preview.
        if command.end <= self.last_command_end + 0.25 {
            return false;
        }
        let changed = self.code != command.code;
        self.code = command.code;
        self.last_command_end = command.end;
        changed
    }

    fn apply_paused_command(&mut self, silence_seconds: f32) -> bool {
        if silence_seconds < 0.45 {
            return false;
        }
        let Some((last, previous)) = self.preview.split_last() else { return false };
        if previous.last().is_some_and(|word| !speech_boundary(word, last)) {
            return false;
        }
        let Some(code) = language_command(&last.text) else { return false };
        self.apply(SpokenLanguage { code, end: last.end })
    }
}

pub(super) fn language_command(text: &str) -> Option<&'static str> {
    let normalized = text.trim_matches(|c: char| !c.is_alphanumeric())
        .chars()
        .filter(|&c| !matches!(c, '\u{0640}' | '\u{064b}'..='\u{065f}' | '\u{0670}' | '\u{200c}' | '\u{200d}'))
        .collect::<String>()
        .replace(['ي', 'ى'], "ی")
        .to_lowercase();
    match normalized.as_str() {
        "english" | "inglish" | "englis" | "englisi" | "engilisi" | "ingilisi"
        | "انگلیش" | "اینگلیش" | "انگلیسی" | "اینگلیسی" | "انگلیزی" | "اینگلیزی" => Some("en"),
        "persian" | "farsi" | "parsi"
        | "فارسی" | "پارسی" | "پرشین" | "پرشن" | "پرژن" | "پرژین" => Some("fa"),
        _ => None,
    }
}

fn speech_boundary(left: &WordItem, right: &WordItem) -> bool {
    right.start - left.end >= 0.28 || left.text.ends_with(['.', ',', '!', '?', '،', '؟', '؛'])
}

fn without_language_commands(words: &[WordItem]) -> (Vec<WordItem>, Option<SpokenLanguage>) {
    let mut language = None;
    let mut spoken = Vec::with_capacity(words.len());
    for (index, word) in words.iter().enumerate() {
        let before = index == 0 || speech_boundary(&words[index - 1], word);
        let after = words.get(index + 1).is_none_or(|next| speech_boundary(word, next));
        if let Some(command) = language_command(&word.text).filter(|_| before && after) {
            language = Some(SpokenLanguage { code: command, end: word.end });
        } else {
            spoken.push(word.clone());
        }
    }
    (spoken, language)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: f32, end: f32) -> WordItem {
        WordItem { text: text.into(), start, end, join: false }
    }

    #[test]
    fn isolated_switches_are_removed_and_the_last_preference_wins() {
        let (words, preferred) = without_language_commands(&[
            word("سلام.", 0.0, 0.5), word("English.", 0.9, 1.4),
            word("Hello.", 1.8, 2.2), word("فارسي!", 2.6, 3.2), word("خداحافظ", 3.6, 4.0),
        ]);
        assert_eq!(preferred.map(|command| command.code), Some("fa"));
        assert_eq!(dictation_text(&words), "سلام. Hello. خداحافظ");
        assert_eq!(without_language_commands(&[word("انگلیش", 0.0, 0.5)]).1.map(|command| command.code), Some("en"));
    }

    #[test]
    fn paused_preview_switches_before_the_decoder_commits() {
        let mut preference = LanguagePreference {
            strict: true, code: "fa", last_command_end: -1.0, suppressed_phrase: None,
            preview: vec![word("سلام.", 0.0, 0.5), word("انگلیش", 0.9, 1.4)],
        };
        assert!(!preference.apply_paused_command(0.20));
        assert_eq!(preference.code, "fa");
        assert!(preference.apply_paused_command(0.46));
        assert_eq!(preference.code, "en");
        assert!(preference.is_locked());
        assert_eq!(dictation_text(&without_language_commands(&preference.preview).0), "سلام.");
        preference.preview = vec![word("I", 1.9, 2.0), word("speak", 2.0, 2.3), word("Persian", 2.3, 2.8)];
        assert!(!preference.apply_paused_command(0.5));
        assert_eq!(preference.code, "en");
        preference.preview = vec![word("فارسی", 3.3, 3.8)];
        assert!(preference.apply_paused_command(0.5));
        assert_eq!(preference.code, "fa");
        assert!(!preference.apply(SpokenLanguage { code: "en", end: 1.6 }));
        assert_eq!(preference.code, "fa");
    }

    #[test]
    fn spoken_switch_defaults_to_strict_for_existing_settings() {
        let saved: super::super::engine::RecognitionSettings = serde_json::from_str(
            r#"{"languageMode":"fa","beamWidth":1,"threads":4,"autoThreads":true}"#,
        ).unwrap();
        assert!(saved.strict_voice_switch);
        let mut preference = LanguagePreference {
            strict: false, code: "fa", last_command_end: -1.0,
            preview: vec![word("English", 0.1, 0.6)], suppressed_phrase: None,
        };
        assert!(preference.apply_paused_command(0.5));
        assert_eq!(preference.code, "en");
        assert!(!preference.is_locked());
    }

    #[test]
    fn spoken_aliases_match_common_recognition_spellings() {
        for alias in [
            "English", "Inglish", "Englis", "Englisi", "Engilisi", "Ingilisi",
            "انگلیش", "اینگلیش", "انگلیسی", "اینگلیسی", "انگلیزی", "اینگلیزی", "«اِنگليسی!»",
        ] {
            assert_eq!(language_command(alias), Some("en"), "{alias}");
        }
        for alias in [
            "Persian", "Farsi", "Parsi", "فارسی", "پارسی", "پرشین", "پرشن", "پرژن", "پرژین", "فارسى؟",
        ] {
            assert_eq!(language_command(alias), Some("fa"), "{alias}");
        }
        for word in ["England", "انگلیس", "ایران", "English2", "فارسی‌شناسی"] {
            assert_eq!(language_command(word), None, "{word}");
        }
    }

    #[test]
    fn language_names_used_in_a_sentence_remain_verbatim() {
        let words = vec![word("I", 0.0, 0.2), word("speak", 0.2, 0.5), word("English.", 0.5, 0.9)];
        assert_eq!(without_language_commands(&words), (words, None));
        let words = vec![word("فارسی", 0.0, 0.5), word("بلدم.", 0.5, 0.9)];
        assert_eq!(without_language_commands(&words), (words, None));
    }
}
