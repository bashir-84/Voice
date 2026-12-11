use crate::asr::events::WordItem;
use serde::Serialize;
use std::sync::atomic::{AtomicU8, Ordering};
use tauri::{Manager, WebviewWindow};

static UI_READY: AtomicU8 = AtomicU8::new(0);
pub fn is_ui_ready() -> bool {
    UI_READY.load(Ordering::Acquire) & 3 == 3
}

#[tauri::command]
pub fn ui_ready(window: WebviewWindow) {
    match window.label() {
        "main" => { UI_READY.fetch_or(1, Ordering::Release); }
        "quick-dictation" => { UI_READY.fetch_or(2, Ordering::Release); }
        _ => {}
    }
}

#[tauri::command]
pub fn resize_dictation_preview(window: WebviewWindow, width: f64, height: f64) {
    if window.label() == "quick-dictation" && width.is_finite() && height.is_finite() {
        crate::overlay::manager::OverlayManager::position(window.app_handle(), width, height, false);
    }
}

#[tauri::command]
pub fn copy_text(window: WebviewWindow, text: String) -> Result<(), String> {
    let owner = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    crate::system::paste::set_clipboard_text(&text, owner)
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DictationResult {
    pub session_id: String,
    pub text: String,
    pub pasted: bool,
    pub error: Option<String>,
}

pub fn words_to_text(words: &[WordItem], language: &str) -> String {
    let mut result = String::new();
    for word in words {
        if !result.is_empty() && !word.join {
            result.push(' ');
        }
        result.push_str(&word.text);
    }
    if language != "en" {
        result = result.replace('ك', "ک").replace(['ي', 'ى'], "ی");
    }
    result.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_manual_and_bilingual_languages() {
        let directory =
            std::env::temp_dir().join(format!("voiceclip-settings-{}", uuid::Uuid::new_v4()));
        let manager = std::sync::Arc::new(crate::asr::ModelManager::new(&directory));
        let engine = crate::asr::AsrEngine::new(manager);
        let mut settings = engine.settings();
        settings.language_mode = "fa,en".into();
        assert_eq!(engine.update_settings(settings.clone()).unwrap().language_mode, "fa,en");
        settings.language_mode = "en".into();
        assert_eq!(
            engine.update_settings(settings).unwrap().language_mode,
            "en"
        );
        let _ = std::fs::remove_dir_all(directory);
    }
    #[test]
    fn preserves_half_spaces() {
        let words = vec![WordItem {
            text: "می‌خواهم".into(),
            start: 0.0,
            end: 0.5,
            join: false,
        }];
        assert_eq!(words_to_text(&words, "fa"), "می‌خواهم");
    }
    #[test]
    fn joins_punctuation_and_normalizes_persian() {
        let words = vec![
            WordItem {
                text: "يك".into(),
                start: 0.0,
                end: 0.2,
                join: false,
            },
            WordItem {
                text: "!".into(),
                start: 0.2,
                end: 0.3,
                join: true,
            },
            WordItem {
                text: "سلام".into(),
                start: 0.3,
                end: 0.5,
                join: false,
            },
        ];
        assert_eq!(words_to_text(&words, "fa"), "یک! سلام");
        assert_eq!(words_to_text(&words, "en"), "يك! سلام");
        assert_eq!(words_to_text(&[], "fa"), "");
    }
}
