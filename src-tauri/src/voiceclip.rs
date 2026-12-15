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
pub async fn set_dictation_paused(window: WebviewWindow, session_id: String, paused: bool) -> Result<(), String> {
    if !matches!(window.label(), "main" | "quick-dictation") { return Err("Invalid dictation window.".into()); }
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let app = window.app_handle().clone();
        tauri::async_runtime::spawn_blocking(move || {
            app.state::<std::sync::Arc<crate::shortcuts::manager::ShortcutManager>>()
                .set_paused(&app, &session_id, paused)
        }).await.map_err(|error| error.to_string())?
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let _ = (session_id, paused);
        Err("Private dictation pause is available on desktop.".into())
    }
}

#[tauri::command]
pub fn show_dictation_preview(window: WebviewWindow) -> Result<(), String> {
    if window.label() != "main" { return Err("Open the main VoiceClip window first.".into()); }
    let app = window.app_handle();
    crate::overlay::manager::OverlayManager::position(app, 248.0, 72.0, true);
    crate::overlay::manager::OverlayManager::show(app, true)
}

#[tauri::command]
pub fn resize_dictation_preview(window: WebviewWindow, width: f64, height: f64) {
    if window.label() == "quick-dictation" && width.is_finite() && height.is_finite() {
        crate::overlay::manager::OverlayManager::position(window.app_handle(), width, height, false);
    }
}

const CAPSULE_DEFAULTS: [(&str, u32); 7] = [
    ("wave", 1), ("time", 1), ("caption", 1), ("language", 1),
    ("locked", 0), ("scale", 100), ("opacity", 100),
];

fn valid_capsule_value(key: &str, value: u32) -> bool {
    match key {
        "scale" => matches!(value, 85 | 100 | 115),
        "opacity" => (60..=100).contains(&value),
        _ => value <= 1,
    }
}

#[tauri::command]
pub fn capsule_preferences(repo: tauri::State<'_, std::sync::Arc<crate::storage::SettingsRepository>>)
    -> Result<std::collections::BTreeMap<&'static str, u32>, String>
{
    CAPSULE_DEFAULTS.into_iter().map(|(key, default)| {
        let saved = repo.get(&format!("capsule.{key}"))?;
        let value = saved.and_then(|raw| raw.parse().ok()).filter(|&value| valid_capsule_value(key, value));
        Ok((key, value.unwrap_or(default)))
    }).collect()
}

#[tauri::command]
pub fn set_capsule_preference(window: WebviewWindow,
    repo: tauri::State<'_, std::sync::Arc<crate::storage::SettingsRepository>>,
    key: String, value: u32,
) -> Result<(), String> {
    use tauri::Emitter;
    if window.label() != "main" || !CAPSULE_DEFAULTS.iter().any(|(name, _)| *name == key.as_str())
        || !valid_capsule_value(&key, value) {
        return Err("Invalid capsule preference.".into());
    }
    repo.set(&format!("capsule.{key}"), &value.to_string())?;
    let _ = window.app_handle().emit("voiceclip://capsule-preferences", ());
    Ok(())
}

#[tauri::command]
pub fn move_dictation_preview(window: WebviewWindow,
    repo: tauri::State<'_, std::sync::Arc<crate::storage::SettingsRepository>>,
    dx: f64, dy: f64) -> Result<(), String> {
    if window.label() != "quick-dictation" || !dx.is_finite() || !dy.is_finite()
        || dx.abs() > 20000.0 || dy.abs() > 20000.0 {
        return Err("Invalid capsule movement.".into());
    }
    if repo.get("capsule.locked")?.as_deref() == Some("1") { return Ok(()); }
    let position = window.outer_position().map_err(|error| error.to_string())?;
    let size = window.outer_size().map_err(|error| error.to_string())?;
    let scale = window.scale_factor().map_err(|error| error.to_string())?;
    let x = f64::from(position.x) + dx * scale;
    let y = f64::from(position.y) + dy * scale;
    let monitor = window.app_handle().monitor_from_point(x + f64::from(size.width) / 2.0, y + f64::from(size.height) / 2.0)
        .map_err(|error| error.to_string())?
        .or_else(|| window.current_monitor().ok().flatten()).ok_or("Display is unavailable.")?;
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let saved = (monitor.name().map(ToString::to_string).unwrap_or_default(),
        (x - f64::from(area.position.x)) / scale, (y - f64::from(area.position.y)) / scale);
    repo.set("capsule.position", &serde_json::to_string(&saved).map_err(|error| error.to_string())?)?;
    crate::overlay::manager::OverlayManager::position(window.app_handle(),
        f64::from(size.width) / window.scale_factor().unwrap_or(scale),
        f64::from(size.height) / window.scale_factor().unwrap_or(scale), false);
    Ok(())
}

#[tauri::command]
pub fn reset_dictation_position(window: WebviewWindow,
    repo: tauri::State<'_, std::sync::Arc<crate::storage::SettingsRepository>>) -> Result<(), String> {
    if window.label() != "main" { return Err("Open capsule settings to reset the position.".into()); }
    repo.set("capsule.position", "")?;
    if let Some(overlay) = window.app_handle().get_webview_window("quick-dictation") {
        let size = overlay.outer_size().map_err(|error| error.to_string())?;
        let scale = overlay.scale_factor().map_err(|error| error.to_string())?;
        crate::overlay::manager::OverlayManager::position(window.app_handle(),
            f64::from(size.width) / scale, f64::from(size.height) / scale, false);
    }
    Ok(())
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


#[tauri::command]
pub fn set_shortcut_capture(
    manager: tauri::State<'_, std::sync::Arc<crate::shortcuts::manager::ShortcutManager>>,
    enabled: bool,
) {
    manager.set_shortcut_capture(enabled);
}

#[tauri::command]
pub fn switch_dictation_language(window: WebviewWindow, session_id: String, language: String) -> Result<(), String> {
    if window.label() != "quick-dictation" { return Err("Invalid dictation window".into()); }
    let code = match language.as_str() {
        "en" => "en", "fa" => "fa", _ => return Err("Invalid speech language".into()),
    };
    window.state::<std::sync::Arc<crate::asr::AsrEngine>>().switch_language(&session_id, code)
}
