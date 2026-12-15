use super::{events::WordItem, personal_dictionary::Dictionary, session::language_command};
use crate::storage::SettingsRepository;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Arc};
use tauri::{AppHandle, Manager, State};

const KEY: &str = "voiceclip_voice_actions";
const DEFAULTS: [(&str, &str, &str); 11] = [
    ("line", "خط بعد", "new line"),
    ("paragraph", "پاراگراف جدید", "new paragraph"),
    ("period", "نقطه", "full stop"),
    ("comma", "ویرگول", "comma"),
    ("question", "علامت سؤال", "question mark"),
    ("open", "پرانتز باز", "open parenthesis"),
    ("close", "پرانتز بسته", "close parenthesis"),
    ("delete", "جمله قبلی پاک شود", "delete last sentence"),
    ("correct", "اصلاح کن", "correct that"),
    ("pause", "توقف موقت", "pause dictation"),
    ("undo", "بازگردانی حذف", "undo deletion"),
];

#[derive(Clone, Serialize, Deserialize)]
pub struct Action {
    id: String,
    enabled: bool,
    fa: String,
    en: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct VoiceActions {
    enabled: bool,
    actions: Vec<Action>,
}

impl Default for VoiceActions {
    fn default() -> Self {
        Self { enabled: false, actions: DEFAULTS.iter().map(|&(id, fa, en)| Action {
            id: id.into(), enabled: false, fa: fa.into(), en: en.into(),
        }).collect() }
    }
}

fn key(text: &str) -> String {
    text.trim().trim_end_matches(['.', '!', '?', '؟', '،'])
        .replace(['ي', 'ى'], "ی").replace('ك', "ک").replace('‌', " ")
        .split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn load(repo: &SettingsRepository) -> Result<VoiceActions, String> {
    match repo.get(KEY)? {
        Some(raw) => serde_json::from_str(&raw).map_err(|_| "Could not read voice commands.".into()),
        None => Ok(VoiceActions::default()),
    }
}

pub(super) fn check_dictionary(repo: &SettingsRepository, dictionary: &Dictionary) -> Result<(), String> {
    let commands = load(repo)?;
    if commands.enabled && commands.actions.iter().any(|row| row.enabled &&
        [&row.fa, &row.en].iter().any(|alias| dictionary.has_command_alias(alias))) {
        return Err("Personal dictionary phrase conflicts with an enabled voice command.".into());
    }
    Ok(())
}

#[tauri::command]
pub fn get_voice_actions(repo: State<'_, Arc<SettingsRepository>>) -> Result<VoiceActions, String> {
    load(&repo)
}

#[tauri::command]
pub fn update_voice_actions(window: tauri::WebviewWindow, repo: State<'_, Arc<SettingsRepository>>,
    enabled: Option<bool>, action: Option<Action>, reset: Option<bool>) -> Result<VoiceActions, String> {
    static SAVE: parking_lot::Mutex<()> = parking_lot::const_mutex(());
    if window.label() != "main" { return Err("Open the main settings window.".into()); }
    let _save = SAVE.lock();
    let mut config = if reset == Some(true) { VoiceActions::default() } else { load(&repo)? };
    if let Some(enabled) = enabled { config.enabled = enabled; }
    if let Some(action) = action {
        let row = config.actions.iter_mut().find(|row| row.id == action.id).ok_or("Unknown voice command.")?;
        *row = action;
    }
    let dictionary = Dictionary::snapshot(window.app_handle());
    let mut phrases = HashSet::new();
    for row in &config.actions {
        for alias in [&row.fa, &row.en] {
            let normalized = key(alias);
            if normalized.is_empty() || alias.len() > 160 || alias.chars().any(char::is_control) ||
                language_command(&normalized).is_some() || !phrases.insert(normalized) ||
                (config.enabled && row.enabled && dictionary.has_command_alias(alias)) {
                return Err("Voice phrase is empty, repeated, or conflicts with a language or dictionary phrase.".into());
            }
        }
    }
    repo.set(KEY, &serde_json::to_string(&config).map_err(|error| error.to_string())?)?;
    Ok(config)
}

pub(super) struct CommandState {
    config: VoiceActions,
    correction: Option<(usize, Vec<WordItem>)>,
    undo: Option<(usize, Vec<WordItem>)>,
}

impl CommandState {
    pub fn new(app: &AppHandle, active: bool) -> Self {
        let config = if active { app.try_state::<Arc<SettingsRepository>>()
            .and_then(|repo| load(&repo).ok()).unwrap_or_default() } else { VoiceActions::default() };
        Self { config, correction: None, undo: None }
    }

    pub fn consume(&mut self, words: &mut Vec<WordItem>, mut spoken: Vec<WordItem>,
        boundary: bool, language: &str, dictionary: &Dictionary) -> bool {
        if spoken.is_empty() { return false; }
        let phrase = key(&crate::voiceclip::words_to_text(&spoken, "en"));
        let separated = words.last().is_none_or(|last| spoken[0].start - last.end >= 0.35
            || sentence_end(last));
        let action = if self.config.enabled && boundary && separated && !dictionary.has_command_alias(&phrase) {
            self.config.actions.iter().find(|row| row.enabled && (phrase == key(&row.fa) || phrase == key(&row.en)))
                .map(|row| row.id.as_str())
        } else { None };
        if let Some(action) = action {
            let last_sentence = || {
                let last = words.iter().rposition(|word| word.text.chars().any(char::is_alphanumeric))?;
                Some(words[..last].iter().rposition(sentence_end).map_or(0, |index| index + 1))
            };
            let fa = language == "fa";
            match action {
                "pause" => return true,
                "delete" => if let Some(start) = last_sentence() {
                    self.correction = None;
                    self.undo = Some((start, words.split_off(start)));
                },
                "undo" => if let Some((at, deleted)) = self.undo.take() {
                    words.splice(at.min(words.len())..at.min(words.len()), deleted);
                },
                "correct" => if let Some(start) = last_sentence() { self.correction = Some((start, Vec::new())); },
                id => {
                    let text = match id {
                        "line" => "\n", "paragraph" => "\n\n", "period" => ".",
                        "comma" => if fa { "،" } else { "," },
                        "question" => if fa { "؟" } else { "?" },
                        "open" => "(", "close" => ")", _ => return false,
                    };
                    if id == "period" || id == "question" || id == "comma" {
                        if let Some(last) = words.last_mut() {
                            let trimmed = last.text.trim_end_matches(['.', ',', '،', '?', '؟', '!']).len();
                            last.text.truncate(trimmed);
                        }
                    }
                    let start = spoken[0].start;
                    let end = spoken.last().unwrap().end;
                    words.push(WordItem { text: text.into(), start, end, join: id != "open" });
                }
            }
        } else if let Some((_, pending)) = self.correction.as_mut() {
            pending.append(&mut spoken);
            if boundary {
                let (at, replacement) = self.correction.take().unwrap();
                words.truncate(at);
                self.undo = None;
                words.extend(replacement);
            }
        } else {
            if words.last().is_some_and(|last| last.text.ends_with(['(', '\n'])) { spoken[0].join = true; }
            words.extend(spoken);
        }
        false
    }

    pub fn finish(&mut self, words: &mut Vec<WordItem>) {
        if let Some((_, pending)) = self.correction.take() { words.extend(pending); }
    }
}

fn sentence_end(word: &WordItem) -> bool { word.text.ends_with(['.', '!', '?', '؟', '\n']) }

