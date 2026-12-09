use serde::Deserialize;

use crate::asr::events::WordItem;

#[derive(Debug, Deserialize)]
struct DictionaryJsonEntry {
    word: String,
}

/// Parses custom dictionary JSON stored by `CustomDictionaryView`.
pub fn parse_dictionary_json(raw: &str) -> Vec<String> {
    match serde_json::from_str::<Vec<DictionaryJsonEntry>>(raw) {
        Ok(entries) => entries
            .into_iter()
            .map(|e| e.word.trim().to_string())
            .filter(|w| !w.is_empty())
            .collect(),
        Err(err) => {
            log::warn!("Ignoring invalid custom dictionary JSON: {err}");
            Vec::new()
        }
    }
}

/// Applies conservative post-recognition dictionary normalization to committed words:
/// 1. Merges adjacent tokens that exactly match a multi-word or compound dictionary term
///    (case-insensitive & space-collapsed, e.g. `voxa local` -> `VoxaLocal`, `tiny asr` -> `TinyASR`).
/// 2. Normalizes single tokens whose lowercase/Persian-normalized form matches a dictionary entry,
///    or differs by at most 1 typo for long (>= 6 char) words without altering short everyday words.
pub fn apply_custom_dictionary(words: Vec<WordItem>, dictionary: &[String]) -> Vec<WordItem> {
    if words.is_empty() || dictionary.is_empty() {
        return words;
    }

    let entries: Vec<(&str, String, String)> = dictionary
        .iter()
        .map(|w| {
            let trimmed = w.trim();
            let norm = normalize_key(trimmed);
            let collapsed = norm.replace(' ', "");
            (trimmed, norm, collapsed)
        })
        .filter(|(_, norm, _)| !norm.is_empty())
        .collect();

    if entries.is_empty() {
        return words;
    }

    let mut out = Vec::with_capacity(words.len());
    let mut i = 0;

    while i < words.len() {
        // 1. Check 2-word compound match (e.g. "voxa local" -> "VoxaLocal", "zipformer 2" -> "Zipformer2")
        if i + 1 < words.len() {
            let (_, core1, _) = split_punctuation(&words[i].text);
            let (_, core2, punct2) = split_punctuation(&words[i + 1].text);
            let joined =
                format!("{}{}", normalize_key(core1), normalize_key(core2)).replace(' ', "");
            if !joined.is_empty() {
                if let Some((canonical, _, _)) = entries
                    .iter()
                    .find(|(_, _, collapsed)| *collapsed == joined)
                {
                    let mut merged = words[i].clone();
                    merged.text = format!("{canonical}{punct2}");
                    merged.end = words[i + 1].end;
                    out.push(merged);
                    i += 2;
                    continue;
                }
            }
        }

        // 2. Single-token exact / safe fuzzy normalization
        let mut w = words[i].clone();
        let (lead, core, trail) = split_punctuation(&w.text);
        let norm_core = normalize_key(core);
        if !norm_core.is_empty() {
            if let Some((canonical, _, _)) = entries
                .iter()
                .find(|(_, norm, collapsed)| *norm == norm_core || *collapsed == norm_core)
            {
                w.text = format!("{lead}{canonical}{trail}");
            } else {
                let char_len = norm_core.chars().count();
                if char_len >= 6 {
                    // Only allow edit distance <= 1 for >=6-char terms of the same script (no cross-script noise).
                    if let Some((canonical, _, _)) = entries.iter().find(|(_, norm, _)| {
                        !norm.contains(' ')
                            && norm.chars().count() >= 6
                            && is_ascii_word(&norm_core) == is_ascii_word(norm)
                            && levenshtein_at_most_one(&norm_core, norm)
                    }) {
                        w.text = format!("{lead}{canonical}{trail}");
                    }
                }
            }
        }

        out.push(w);
        i += 1;
    }

    out
}

fn is_ascii_word(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii())
}

fn normalize_key(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .replace('ي', "ی")
        .replace('ك', "ک")
        .replace('\u{200c}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn split_punctuation(token: &str) -> (&str, &str, &str) {
    let bytes = token.as_bytes();
    let _ = bytes;
    let is_punct = |c: char| !c.is_alphanumeric() && c != '\u{200c}';

    let mut start = 0;
    for (idx, ch) in token.char_indices() {
        if !is_punct(ch) {
            start = idx;
            break;
        }
        start = idx + ch.len_utf8();
    }

    let mut end = token.len();
    for (idx, ch) in token.char_indices().rev() {
        if idx < start {
            break;
        }
        if !is_punct(ch) {
            end = idx + ch.len_utf8();
            break;
        }
        end = idx;
    }

    if start >= end {
        (token, "", "")
    } else {
        (&token[..start], &token[start..end], &token[end..])
    }
}

fn levenshtein_at_most_one(a: &str, b: &str) -> bool {
    let va: Vec<char> = a.chars().collect();
    let vb: Vec<char> = b.chars().collect();
    let la = va.len();
    let lb = vb.len();
    if la.abs_diff(lb) > 1 {
        return false;
    }
    let mut i = 0;
    let mut j = 0;
    let mut edits = 0;
    while i < la && j < lb {
        if va[i] == vb[j] {
            i += 1;
            j += 1;
        } else {
            edits += 1;
            if edits > 1 {
                return false;
            }
            if la > lb {
                i += 1;
            } else if lb > la {
                j += 1;
            } else {
                i += 1;
                j += 1;
            }
        }
    }
    if i < la || j < lb {
        edits += 1;
    }
    edits <= 1
}
