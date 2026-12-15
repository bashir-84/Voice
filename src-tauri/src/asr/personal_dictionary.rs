use crate::{asr::{dictionary::apply_custom_dictionary, events::WordItem}, storage::SettingsRepository};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Arc};
use tauri::{AppHandle, Manager, State};

const KEY: &str = "voiceclip_personal_dictionary";

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Dictionary {
    enabled: bool,
    pub files: bool,
    pub meetings: bool,
    entries: Vec<Entry>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Entry {
    id: String,
    aliases: Vec<String>,
    replacement: String,
    scope: String,
    enabled: bool,
}

fn normalize(token: &str) -> String {
    token.replace(['ي', 'ى'], "ی").replace('ك', "ک").replace('‌', "").to_lowercase()
}

fn tokens(phrase: &str) -> Vec<String> { phrase.split_whitespace().map(normalize).collect() }
fn valid_word(token: &str) -> bool { !token.is_empty() && token.chars().all(|c| c.is_alphanumeric() || c == '‌') }
fn phrase_language(phrase: &str) -> &str {
    if phrase.chars().any(|c| matches!(c, '\u{0600}'..='\u{06ff}' | '\u{0750}'..='\u{077f}')) { "fa" } else { "en" }
}

impl Dictionary {
    pub fn snapshot(app: &AppHandle) -> Self {
        app.try_state::<Arc<SettingsRepository>>()
            .and_then(|repo| load(&repo).ok()).unwrap_or_default()
    }

    fn validate(&self) -> Result<(), String> {
        let mut ids = HashSet::new();
        let mut aliases = HashSet::new();
        if self.entries.len() > 500 { return Err("Personal dictionary supports up to 500 entries.".into()); }
        for entry in &self.entries {
            if uuid::Uuid::parse_str(&entry.id).is_err() || !ids.insert(&entry.id) ||
                !matches!(entry.scope.as_str(), "fa" | "en" | "both") ||
                entry.replacement.trim().is_empty() || entry.replacement.chars().any(char::is_control) ||
                entry.replacement.len() > 256 || entry.aliases.is_empty() || entry.aliases.len() > 20 {
                return Err("Invalid dictionary entry.".into());
            }
            for alias in &entry.aliases {
                let normalized = tokens(alias);
                let language = phrase_language(alias);
                if normalized.is_empty() || normalized.len() > 12 || alias.len() > 256 ||
                    !normalized.iter().all(|word| valid_word(word)) ||
                    (entry.scope != "both" && entry.scope != language) ||
                    !aliases.insert((normalized, language)) {
                    return Err("Invalid or duplicate dictionary phrase. Check its language and word boundaries.".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn has_command_alias(&self, phrase: &str) -> bool {
        let phrase = tokens(phrase);
        self.enabled && self.entries.iter().any(|entry| entry.enabled &&
            entry.aliases.iter().any(|alias| tokens(alias) == phrase))
    }

    pub fn render_dictation(&self, words: &[WordItem], legacy: &[String]) -> String {
        let mut raw = String::new();
        let bounds: Vec<_> = words.iter().map(|word| {
            if !raw.is_empty() && !word.join { raw.push(' '); }
            let start = raw.len();
            raw.push_str(&word.text);
            (start, raw.len())
        }).collect();

        let mut output = Vec::new();
        let mut next = 0;
        if self.enabled {
            for (start, end, replacement) in self.matches(&raw) {
                let first = bounds.partition_point(|&(_, stop)| stop <= start);
                let last = bounds.partition_point(|&(begin, _)| begin < end).saturating_sub(1);
                if first < next || first > last || last >= words.len() { continue; }
                output.extend(normalize_legacy(&words[next..first], legacy));
                let prefix = &raw[bounds[first].0..start];
                let suffix = &raw[end..bounds[last].1];
                output.push(WordItem {
                    start: words[first].start,
                    end: words[last].end,
                    join: words[first].join,
                    text: format!("{prefix}{replacement}{suffix}"),
                });
                next = last + 1;
            }
        }
        output.extend(normalize_legacy(&words[next..], legacy));
        crate::voiceclip::words_to_text(&output, "en")
    }

    pub fn apply(&self, text: String) -> String {
        let matches = self.matches(&text);
        if matches.is_empty() { return text; }
        let mut output = String::new();
        let mut cursor = 0;
        for (start, end, replacement) in matches {
            output.push_str(&text[cursor..start]);
            output.push_str(replacement);
            cursor = end;
        }
        output.push_str(&text[cursor..]);
        output
    }

    fn matches<'a>(&'a self, text: &str) -> Vec<(usize, usize, &'a str)> {
        if self.entries.is_empty() { return Vec::new(); }
        let mut rules: Vec<_> = self.entries.iter().filter(|entry| entry.enabled)
            .flat_map(|entry| entry.aliases.iter()
                .filter(move |alias| entry.scope == "both" || entry.scope == phrase_language(alias))
                .map(move |alias| (tokens(alias), entry.replacement.as_str())))
            .collect();
        rules.sort_by_key(|(phrase, _)| std::cmp::Reverse(phrase.len()));
        let mut cursor = 0;
        let mut in_code = false;
        let mut code_fence = 0;
        let words: Vec<_> = text.split_whitespace().map(|token| {
            let start = text[cursor..].find(token).unwrap_or_default() + cursor;
            cursor = start + token.len();
            let body = token.trim_matches(|c| matches!(c, '.' | ',' | '،' | '؟' | '?' | '!' | ';' | '؛' | ':' | '(' | ')' | '«' | '»' | '"'));
            let body_start = start + token.find(body).unwrap_or_default();
            let backticks = token.bytes().filter(|&byte| byte == b'`').count();
            let mut rest = token;
            let protected = in_code || backticks != 0;
            while let Some(mark) = rest.find('`') {
                rest = &rest[mark..];
                let length = rest.bytes().take_while(|&byte| byte == b'`').count();
                if code_fence == 0 { code_fence = length; }
                else if length == code_fence { code_fence = 0; }
                rest = &rest[length..];
            }
            in_code = code_fence != 0;
            (start, body_start, body_start + body.len(), cursor,
                if !protected && valid_word(body) { normalize(body) } else { String::new() })
        }).collect();
        let mut matches = Vec::new();
        let mut index = 0;
        while index < words.len() {
            let Some((phrase, replacement)) = rules.iter().find(|(phrase, _)| {
                let Some(span) = words.get(index..index + phrase.len()) else { return false; };
                span.iter().zip(phrase).all(|(word, token)| word.4 == *token) &&
                    span.windows(2).all(|pair| pair[0].2 == pair[0].3 && pair[1].0 == pair[1].1 &&
                        !text[pair[0].3..pair[1].0].contains(['\n', '\r']))
            }) else {
                index += 1;
                continue;
            };
            let start = words[index].1;
            index += phrase.len();
            matches.push((start, words[index - 1].2, *replacement));
        }
        matches
    }
}

fn normalize_legacy(words: &[WordItem], legacy: &[String]) -> Vec<WordItem> {
    let mut normalized = apply_custom_dictionary(words.to_vec(), legacy);
    for word in &mut normalized {
        word.text = word.text.replace('ك', "ک").replace(['ي', 'ى'], "ی");
    }
    normalized
}

fn load(repo: &SettingsRepository) -> Result<Dictionary, String> {
    repo.get(KEY)?.map(|raw| serde_json::from_str(&raw).map_err(|_| "Could not read personal dictionary.".into()))
        .unwrap_or_else(|| Ok(Dictionary::default()))
}

#[tauri::command]
pub fn get_personal_dictionary(repo: State<'_, Arc<SettingsRepository>>) -> Result<Dictionary, String> {
    load(&repo)
}

#[tauri::command]
pub fn save_personal_dictionary(repo: State<'_, Arc<SettingsRepository>>, dictionary: Dictionary) -> Result<(), String> {
    dictionary.validate()?;
    super::voice_actions::check_dictionary(&repo, &dictionary)?;
    repo.set(KEY, &serde_json::to_string(&dictionary).map_err(|_| "Could not encode personal dictionary.")?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn longest_literal_match_protects_code_links_and_sentences() {
        let mut dict = Dictionary { enabled: true, ..Default::default() };
        for (alias, replacement) in [("ویس", "short"), ("ویس کلیپ", "VoiceClip"), ("VoiceClip", "next")] {
            dict.entries.push(Entry { id: uuid::Uuid::new_v4().to_string(), aliases: vec![alias.into()],
                replacement: replacement.into(), scope: "both".into(), enabled: true });
        }
        dict.validate().unwrap();
        assert_eq!(dict.apply("ويس   كليپ! ویس. کلیپ `ویس کلیپ` https://x/VoiceClip".into()),
                   "VoiceClip! short. کلیپ `ویس کلیپ` https://x/VoiceClip");
        dict.entries[1].aliases.push("ويس كليپ".into());
        assert!(dict.validate().is_err());
    }
}
