//! Explicit, opt-in networking. No constructor, timer, or local ASR path sends requests.
use crate::{
    asr::{AsrEngine, ModelManager},
    storage::SettingsRepository,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use parking_lot::RwLock;
use serde::Serialize;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::{io::Read, path::PathBuf, sync::Arc, time::Duration};
use tauri::State;

const DEFAULT_MODEL: &str = "gemini-4-hydrogen";
const BUNDLED_MODEL_SHA: &str = "7e05ada18689b74815f301c02157c898bbd855a5";
const MODEL_META: &str =
    "https://api.github.com/repos/amirrezamortazavifard/VoxaLocal/contents/models/en-fa.tzf.gz";
const RELEASE_META: &str = "https://api.github.com/repos/bashir-84/Voice/releases/latest";
const GEMINI_URL: &str = "https://generativelanguage.googleapis.com/v1beta/interactions";
const MAX_AUDIO_BYTES: u64 = 12 * 1024 * 1024;

#[derive(Default)]
pub struct OnlineState {
    session: RwLock<Session>,
}
struct Session {
    enabled: bool,
    key: String,
    model: String,
}
impl Default for Session {
    fn default() -> Self {
        Self {
            enabled: false,
            key: String::new(),
            model: DEFAULT_MODEL.into(),
        }
    }
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlineStatus {
    pub enabled: bool,
    pub has_key: bool,
    pub model: String,
}
impl OnlineState {
    pub fn status(&self) -> OnlineStatus {
        let session = self.session.read();
        OnlineStatus {
            enabled: session.enabled,
            has_key: !session.key.is_empty(),
            model: session.model.clone(),
        }
    }
    pub fn require_enabled(&self) -> Result<(), String> {
        if self.session.read().enabled {
            Ok(())
        } else {
            Err("Online features are disabled. Local dictation remains available.".into())
        }
    }
    fn credentials(&self) -> Result<(String, String), String> {
        self.require_enabled()?;
        let session = self.session.read();
        if session.key.is_empty() {
            return Err("Enter a Gemini API key to use cloud actions.".into());
        }
        Ok((session.key.clone(), session.model.clone()))
    }
}
#[tauri::command]
pub fn get_online_status(state: State<'_, Arc<OnlineState>>) -> OnlineStatus {
    state.status()
}
#[tauri::command]
pub fn configure_online(
    enabled: bool,
    api_key: Option<String>,
    model: String,
    state: State<'_, Arc<OnlineState>>,
) -> Result<OnlineStatus, String> {
    validate_model(&model)?;
    if let Some(key) = &api_key {
        if key.len() > 512 || key.chars().any(|c| c.is_control()) {
            return Err("Invalid API key format.".into());
        }
    }
    {
        let mut session = state.session.write();
        session.enabled = enabled;
        session.model = model;
        if !enabled {
            session.key.clear();
        } else if let Some(key) = api_key {
            if !key.trim().is_empty() {
                session.key = key.trim().into();
            }
        }
    }
    Ok(state.status())
}
fn validate_model(model: &str) -> Result<(), String> {
    if model.is_empty()
        || model.len() > 100
        || !model
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c))
    {
        Err("Invalid Gemini model ID.".into())
    } else {
        Ok(())
    }
}
fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(120))
        .redirects(0)
        .user_agent(concat!("VoiceClip/", env!("CARGO_PKG_VERSION")))
        .build()
}
fn network_error(error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, _) => {
            format!("Online service returned HTTP {code}. Your local transcript is unchanged.")
        }
        _ => "Network request failed. Check your connection; local dictation still works.".into(),
    }
}
fn read_json(response: ureq::Response) -> Result<Value, String> {
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read online response.")?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("Online response exceeded the size limit.".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "Online service returned invalid JSON.".into())
}
fn get_json(url: &str) -> Result<Value, String> {
    read_json(
        agent()
            .get(url)
            .set("Accept", "application/vnd.github+json")
            .call()
            .map_err(network_error)?,
    )
}
pub fn extract_text(value: &Value) -> Result<String, String> {
    let value = value.get("interaction").unwrap_or(value);
    if let Some(status) = value.get("status").and_then(Value::as_str) {
        if status != "completed" {
            return Err(format!("Cloud generation did not complete ({status})."));
        }
    }
    let mut text = String::new();
    if let Some(direct) = value.get("output_text").and_then(Value::as_str) {
        text.push_str(direct);
    }
    if text.is_empty() {
        if let Some(steps) = value.get("steps").and_then(Value::as_array) {
            for step in steps {
                if step.get("type").and_then(Value::as_str) != Some("model_output") {
                    continue;
                }
                if let Some(content) = step.get("content").and_then(Value::as_array) {
                    for part in content {
                        if part.get("type").and_then(Value::as_str) == Some("text") {
                            if let Some(part) = part.get("text").and_then(Value::as_str) {
                                text.push_str(part);
                            }
                        }
                    }
                }
            }
        }
    }
    if text.trim().is_empty() {
        Err("Cloud service returned no text. Your original transcript is unchanged.".into())
    } else {
        Ok(text.trim().into())
    }
}
fn generate(key: &str, model: &str, input: Value) -> Result<String, String> {
    let body = json!({"model":model, "input":input, "store":false, "generation_config":{"max_output_tokens":8192}});
    let response = agent()
        .post(GEMINI_URL)
        .set("x-goog-api-key", key)
        .set("Api-Revision", "2026-05-20")
        .send_json(body)
        .map_err(network_error)?;
    extract_text(&read_json(response)?)
}
#[tauri::command]
pub async fn edit_text_online(
    text: String,
    preset: String,
    state: State<'_, Arc<OnlineState>>,
) -> Result<String, String> {
    let (key, model) = state.credentials()?;
    if text.trim().is_empty() || text.len() > 200_000 {
        return Err("Select text between 1 and 200,000 bytes.".into());
    }
    let instruction = match preset.as_str() {
        "grammar" => "Correct spelling, punctuation, and Persian half-spaces. Preserve meaning, tone, and language. Return only the corrected text.",
        "formal" => "Rewrite in clear, polite formal prose in the original language. Preserve meaning and facts. Return only the rewritten text.",
        "translate" => "Translate Persian into English, or English into Persian. Return only the translation.",
        _ => return Err("Unsupported editing preset.".into()),
    };
    tauri::async_runtime::spawn_blocking(move || {
        generate(&key, &model, json!(format!("{instruction}\n\n{text}")))
    })
    .await
    .map_err(|_| "Cloud editing task failed.".to_string())?
}
#[tauri::command]
pub async fn transcribe_file_online(
    path: String,
    language: String,
    state: State<'_, Arc<OnlineState>>,
) -> Result<String, String> {
    let (key, model) = state.credentials()?;
    if !matches!(language.as_str(), "fa" | "en") {
        return Err("Choose Persian or English.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let path = PathBuf::from(path);
        let metadata = std::fs::metadata(&path).map_err(|_| "Could not read selected audio file.")?;
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_AUDIO_BYTES { return Err("Choose an audio file smaller than 12 MiB.".into()); }
        let mime = match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
            "wav" => "audio/wav", "mp3" => "audio/mp3", "m4a" => "audio/mp4", "ogg" => "audio/ogg", "flac" => "audio/flac",
            _ => return Err("Supported audio formats: WAV, MP3, M4A, OGG, FLAC.".into()),
        };
        let bytes = std::fs::read(path).map_err(|_| "Could not read selected audio file.")?;
        if bytes.len() as u64 > MAX_AUDIO_BYTES { return Err("Audio exceeds the upload limit.".into()); }
        let input = json!([
            {"type":"text","text":format!("Transcribe the speech faithfully in {language}. Return only the transcript. Do not invent words in silence.")},
            {"type":"audio","mime_type":mime,"data":STANDARD.encode(bytes)}
        ]);
        generate(&key, &model, input)
    }).await.map_err(|_| "Cloud transcription task failed.".to_string())?
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseStatus {
    version: String,
    available: bool,
    url: Option<String>,
}
#[tauri::command]
pub async fn check_app_update(state: State<'_, Arc<OnlineState>>) -> Result<ReleaseStatus, String> {
    state.require_enabled()?;
    tauri::async_runtime::spawn_blocking(|| {
        let response = match agent().get(RELEASE_META).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(404, _)) => {
                return Ok(ReleaseStatus {
                    version: env!("CARGO_PKG_VERSION").into(),
                    available: false,
                    url: None,
                })
            }
            Err(error) => return Err(network_error(error)),
        };
        let meta = read_json(response)?;
        let tag = meta
            .get("tag_name")
            .and_then(Value::as_str)
            .ok_or("Release has no version.")?;
        let remote = semver::Version::parse(tag.trim_start_matches('v'))
            .map_err(|_| "Release version is invalid.")?;
        let current = semver::Version::parse(env!("CARGO_PKG_VERSION"))
            .map_err(|_| "Invalid application version.")?;
        let url = meta
            .get("html_url")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://github.com/bashir-84/Voice/releases/"))
            .map(String::from);
        Ok(ReleaseStatus {
            version: tag.into(),
            available: remote > current,
            url,
        })
    })
    .await
    .map_err(|_| "Update check failed.".to_string())?
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUpdate {
    pub sha: String,
    pub size: u64,
    pub available: bool,
}
fn remote_model(installed: &str) -> Result<ModelUpdate, String> {
    let meta = get_json(MODEL_META)?;
    let sha = meta
        .get("sha")
        .and_then(Value::as_str)
        .ok_or("Model metadata has no hash.")?;
    let size = meta
        .get("size")
        .and_then(Value::as_u64)
        .ok_or("Model metadata has no size.")?;
    if sha.len() != 40
        || !sha.bytes().all(|c| c.is_ascii_hexdigit())
        || size == 0
        || size > 128 * 1024 * 1024
    {
        return Err("Model metadata failed validation.".into());
    }
    Ok(ModelUpdate {
        sha: sha.into(),
        size,
        available: sha != installed,
    })
}
#[tauri::command]
pub async fn check_model_update(
    state: State<'_, Arc<OnlineState>>,
    repo: State<'_, Arc<SettingsRepository>>,
) -> Result<ModelUpdate, String> {
    state.require_enabled()?;
    let installed = repo
        .get("installed_model_blob")?
        .unwrap_or(BUNDLED_MODEL_SHA.into());
    tauri::async_runtime::spawn_blocking(move || remote_model(&installed))
        .await
        .map_err(|_| "Model update check failed.".to_string())?
}
pub fn verify_model_blob(bytes: &[u8], sha: &str, size: u64) -> Result<(), String> {
    if bytes.len() as u64 != size {
        return Err("Model size mismatch; original model was preserved.".into());
    }
    let mut digest = Sha1::new();
    digest.update(format!("blob {size}\0").as_bytes());
    digest.update(bytes);
    let actual: String = digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual != sha {
        return Err("Model hash mismatch; original model was preserved.".into());
    }
    Ok(())
}
#[tauri::command]
pub async fn install_model_update(
    expected_sha: String,
    state: State<'_, Arc<OnlineState>>,
    manager: State<'_, Arc<ModelManager>>,
    engine: State<'_, Arc<AsrEngine>>,
    repo: State<'_, Arc<SettingsRepository>>,
) -> Result<(), String> {
    state.require_enabled()?;
    if engine.is_recording() {
        return Err("Stop recording before updating the model.".into());
    }
    let manager = Arc::clone(manager.inner());
    let engine = Arc::clone(engine.inner());
    let repo = Arc::clone(repo.inner());
    tauri::async_runtime::spawn_blocking(move || {
        let meta = remote_model("")?;
        if meta.sha != expected_sha { return Err("Available model changed. Check for updates again.".into()); }
        let response = agent().get("https://raw.githubusercontent.com/amirrezamortazavifard/VoxaLocal/main/models/en-fa.tzf.gz").call().map_err(network_error)?;
        let mut bytes = Vec::new();
        response.into_reader().take(meta.size+1).read_to_end(&mut bytes).map_err(|_| "Model download failed.")?;
        verify_model_blob(&bytes, &meta.sha, meta.size)?;
        if engine.is_recording() { return Err("Recording started; the model update was not installed. Try again after stopping.".into()); }
        // Never overwrite the bundled fallback or switch the model during the current session.
        let filename = format!("en-fa-{}.tzf", &meta.sha[..12]);
        manager.install_asr_model_bytes(&filename, &bytes)?;
        repo.set("active_asr_model", &filename)?;
        repo.set("installed_model_blob", &meta.sha)?;
        Ok(())
    }).await.map_err(|_| "Model installation task failed.".to_string())?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starts_offline_and_never_exposes_a_key() {
        let state = OnlineState::default();
        assert!(!state.status().enabled);
        assert!(state.credentials().is_err());
        state.session.write().key = "secret".into();
        let public = serde_json::to_string(&state.status()).unwrap();
        assert!(!public.contains("secret"));
    }
    #[test]
    fn extracts_only_final_model_text() {
        let response = json!({"status":"completed","steps":[{"type":"thought","content":[{"type":"text","text":"private"}]},{"type":"model_output","content":[{"type":"text","text":"سلام"}]}]});
        assert_eq!(extract_text(&response).unwrap(), "سلام");
        assert!(extract_text(&json!({"status":"failed"})).is_err());
        assert!(extract_text(&json!({"status":"completed","steps":[]})).is_err());
    }
    #[test]
    fn rejects_tampered_model_and_invalid_ids() {
        assert!(
            verify_model_blob(b"hello\n", "ce013625030ba8dba906f756967f9e9ca394464a", 6).is_ok()
        );
        assert!(verify_model_blob(b"wrong", BUNDLED_MODEL_SHA, 5).is_err());
        assert!(validate_model("gemini-4-hydrogen").is_ok());
        assert!(validate_model("../evil?key=secret").is_err());
    }
}
