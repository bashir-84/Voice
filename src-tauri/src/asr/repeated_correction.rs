use crate::asr::events::WordItem;

fn key(text: &str) -> String {
    text.trim_matches(|c: char| !c.is_alphanumeric())
        .replace(['\u{064a}', '\u{0649}'], "\u{06cc}")
        .replace('\u{0643}', "\u{06a9}")
        .to_lowercase()
}

fn similar(a: &str, b: &str) -> bool {
    let mut a = a.chars();
    let mut b = b.chars();
    match (a.next_back(), b.next_back()) {
        (Some(_), Some(_)) => a.as_str().chars().count() >= 2 && a.as_str() == b.as_str(),
        _ => false,
    }
}

pub fn collapse(words: &[WordItem]) -> Vec<WordItem> {
    let mut result: Vec<WordItem> = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let previous = result.last();
        let boundary = previous.is_some_and(|last| {
            let gap = words[i].start - last.end;
            gap <= 4.0 && (gap >= 0.16 || last.text.ends_with([',', '.', '!', '?', '\u{060c}', '\u{061f}']))
        });
        let count = (3..=16).rev().find(|&n| {
            if !boundary || n > result.len() || i + n > words.len() { return false; }
            let left = &result[result.len() - n..];
            let right = &words[i..i + n];
            if right.iter().any(|word| word.text.chars().any(char::is_numeric))
                || left.iter().any(|word| word.text.chars().any(char::is_numeric)) { return false; }
            let mut differences = 0;
            for (a, b) in left.iter().zip(right) {
                let a = key(&a.text);
                let b = key(&b.text);
                if a.is_empty() || b.is_empty() { return false; }
                if a != b {
                    differences += 1;
                    if n == 3 && !similar(&a, &b) { return false; }
                }
            }
            (1..=if n >= 7 { 2 } else { 1 }).contains(&differences)
        });
        if let Some(n) = count {
            result.truncate(result.len() - n);
            result.extend_from_slice(&words[i..i + n]);
            i += n;
        } else {
            result.push(words[i].clone());
            i += 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(values: &[&str], boundary: usize) -> Vec<WordItem> {
        values.iter().enumerate().map(|(i, text)| {
            let start = i as f32 * 0.25 + if i >= boundary { 0.4 } else { 0.0 };
            WordItem { text: (*text).into(), start, end: start + 0.24, join: false }
        }).collect()
    }

    #[test]
    fn repeated_phrase_uses_the_corrected_ending() {
        let words = sample(&["دقیق", "کار", "بکنه", "دقیق", "کار", "بکنم"], 3);
        assert_eq!(collapse(&words).iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["دقیق", "کار", "بکنم"]);
    }

    #[test]
    fn accepts_one_changed_word_in_four_word_phrase() {
        let words = sample(&["please", "save", "the", "document", "please", "save", "the", "report"], 4);
        assert_eq!(collapse(&words).iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["please", "save", "the", "report"]);
    }

    #[test]
    fn longer_restatement_can_correct_two_words() {
        let words = sample(&["این", "چیزی", "است", "که", "باید", "دیروز", "می‌ساختی",
                             "این", "چیزی", "است", "که", "باید", "امروز", "بسازی"], 7);
        let corrected = collapse(&words);
        assert_eq!(corrected.len(), 7);
        assert_eq!(corrected[5].text, "امروز");
        assert_eq!(corrected[6].text, "بسازی");
    }

    #[test]
    fn keeps_identical_repetition_and_different_subjects() {
        for values in [
            ["we", "test", "this", "we", "test", "this"],
            ["we", "test", "cats", "we", "test", "dogs"],
            ["try", "number", "10", "try", "number", "11"],
        ] {
            assert_eq!(collapse(&sample(&values, 3)).len(), 6);
        }
    }
}
