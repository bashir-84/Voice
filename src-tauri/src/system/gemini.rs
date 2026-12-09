use std::time::Instant;

use base64::Engine as _;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::updater::build_https_agent;

pub const GEMINI_SETTINGS_KEY: &str = "gemini_settings";
pub const EXECUTION_MODE_KEY: &str = "execution_mode";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-flash";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    Offline,
    Online,
}

impl Default for ExecutionMode {
    fn default() -> Self {
        Self::Offline
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeminiPromptPreset {
    Grammar,
    Formal,
    Summarize,
    TranslateFaEn,
    Custom,
}

impl Default for GeminiPromptPreset {
    fn default() -> Self {
        Self::Grammar
    }
}

impl GeminiPromptPreset {
    pub fn instruction(self, custom_prompt: &str) -> String {
        match self {
            Self::Grammar => "Correct punctuation, half-spaces (ZWNJ in Persian), spelling, and minor ASR recognition errors in the following transcript. Preserve the original language, meaning, and tone. Return ONLY the corrected text without commentary.".to_string(),
            Self::Formal => "Rewrite the following dictated transcript into clear, polite, formal business prose in the same language. Fix grammar and punctuation without inventing facts. Return ONLY the rewritten text.".to_string(),
            Self::Summarize => "Summarize the key points of the following transcript concisely as clean bullet points in the original language. Return ONLY the summary.".to_string(),
            Self::TranslateFaEn => "If the transcript is mainly Persian, translate it into natural fluent English. If it is mainly English, translate it into natural fluent Persian with proper half-spaces (ZWNJ). Return ONLY the translation.".to_string(),
            Self::Custom => {
                let trimmed = custom_prompt.trim();
                if trimmed.is_empty() {
                    Self::Grammar.instruction("")
                } else {
                    trimmed.to_string()
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiSettings {
    #[serde(default)]
    pub api_key: String,
    #[serde(default = "default_gemini_model")]
    pub model: String,
    #[serde(default)]
    pub preset: GeminiPromptPreset,
    #[serde(default = "default_custom_prompt")]
    pub custom_prompt: String,
    #[serde(default = "default_true")]
    pub auto_refine_dictation: bool,
}

fn default_gemini_model() -> String {
    DEFAULT_GEMINI_MODEL.to_string()
}

fn default_custom_prompt() -> String {
    GeminiPromptPreset::Grammar.instruction("")
}

fn default_true() -> bool {
    true
}

impl Default for GeminiSettings {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            model: default_gemini_model(),
            preset: GeminiPromptPreset::Grammar,
            custom_prompt: default_custom_prompt(),
            auto_refine_dictation: true,
        }
    }
}

impl GeminiSettings {
    pub fn from_persisted_json(raw: &str) -> Self {
        match serde_json::from_str::<GeminiSettings>(raw) {
            Ok(mut parsed) => {
                if parsed.model.trim().is_empty() {
                    parsed.model = default_gemini_model();
                } else {
                    parsed.model = parsed.model.trim().to_string();
                }
                parsed.api_key = parsed.api_key.trim().to_string();
                parsed
            }
            Err(err) => {
                log::warn!("Corrupt Gemini settings JSON ({err}); using safe defaults.");
                Self::default()
            }
        }
    }

    pub fn to_public(&self) -> GeminiSettingsPublic {
        let trimmed = self.api_key.trim();
        GeminiSettingsPublic {
            has_api_key: !trimmed.is_empty(),
            masked_api_key: mask_api_key(trimmed),
            model: self.model.clone(),
            preset: self.preset,
            custom_prompt: self.custom_prompt.clone(),
            auto_refine_dictation: self.auto_refine_dictation,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiSettingsPublic {
    pub has_api_key: bool,
    pub masked_api_key: String,
    pub model: String,
    pub preset: GeminiPromptPreset,
    pub custom_prompt: String,
    pub auto_refine_dictation: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiSettingsUpdate {
    pub api_key: Option<String>,
    pub model: String,
    pub preset: GeminiPromptPreset,
    pub custom_prompt: String,
    pub auto_refine_dictation: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionModePayload {
    pub mode: ExecutionMode,
    pub has_api_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub model: String,
    pub message: String,
    pub reply_preview: Option<String>,
}

pub struct GeminiState {
    settings: RwLock<GeminiSettings>,
    execution_mode: RwLock<ExecutionMode>,
}

impl GeminiState {
    pub fn new() -> Self {
        Self {
            settings: RwLock::new(GeminiSettings::default()),
            execution_mode: RwLock::new(ExecutionMode::Offline),
        }
    }

    pub fn hydrate(&self, settings: GeminiSettings, mode: ExecutionMode) {
        let effective_mode = if settings.api_key.trim().is_empty() {
            ExecutionMode::Offline
        } else {
            mode
        };
        *self.settings.write() = settings;
        *self.execution_mode.write() = effective_mode;
    }

    pub fn public_settings(&self) -> GeminiSettingsPublic {
        self.settings.read().to_public()
    }

    pub fn settings_snapshot(&self) -> GeminiSettings {
        self.settings.read().clone()
    }

    pub fn has_api_key(&self) -> bool {
        !self.settings.read().api_key.trim().is_empty()
    }

    pub fn execution_mode(&self) -> ExecutionMode {
        *self.execution_mode.read()
    }

    pub fn execution_mode_payload(&self) -> ExecutionModePayload {
        ExecutionModePayload {
            mode: self.execution_mode(),
            has_api_key: self.has_api_key(),
        }
    }

    pub fn apply_update(&self, update: GeminiSettingsUpdate) -> Result<GeminiSettings, String> {
        let mut current = self.settings.read().clone();

        if let Some(new_key) = update.api_key {
            let trimmed = new_key.trim();
            if !trimmed.is_empty() {
                current.api_key = validate_api_key(trimmed)?;
            }
        }

        let model = sanitize_model_id(&update.model)?;
        current.model = model;
        current.preset = update.preset;
        current.custom_prompt = update.custom_prompt.trim().to_string();
        current.auto_refine_dictation = update.auto_refine_dictation;

        *self.settings.write() = current.clone();
        Ok(current)
    }

    pub fn clear_api_key(&self) -> GeminiSettings {
        let mut current = self.settings.write();
        current.api_key.clear();
        *self.execution_mode.write() = ExecutionMode::Offline;
        current.clone()
    }

    pub fn set_execution_mode(&self, mode: ExecutionMode) -> Result<ExecutionModePayload, String> {
        if mode == ExecutionMode::Online && !self.has_api_key() {
            return Err(
                "GEMINI_KEY_REQUIRED: Add and save a Gemini API key before switching to Online mode."
                    .to_string(),
            );
        }
        *self.execution_mode.write() = mode;
        Ok(self.execution_mode_payload())
    }
}

impl Default for GeminiState {
    fn default() -> Self {
        Self::new()
    }
}

pub fn mask_api_key(key: &str) -> String {
    let k = key.trim();
    if k.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = k.chars().collect();
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}••••{suffix}")
}

pub fn validate_api_key(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Gemini API key cannot be empty.".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("Gemini API key must not contain spaces or newlines.".to_string());
    }
    if trimmed.len() < 16 {
        return Err(
            "Gemini API key looks too short. Expected a valid Google AI Studio key.".to_string(),
        );
    }
    Ok(trimmed.to_string())
}

pub fn sanitize_model_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(DEFAULT_GEMINI_MODEL.to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
    {
        return Err("Invalid Gemini model identifier.".to_string());
    }
    Ok(trimmed.to_string())
}

pub fn test_gemini_api(api_key: &str, model: &str) -> GeminiTestResult {
    let clean_key = match validate_api_key(api_key) {
        Ok(k) => k,
        Err(e) => {
            return GeminiTestResult {
                ok: false,
                latency_ms: 0,
                model: model.to_string(),
                message: e,
                reply_preview: None,
            }
        }
    };
    let clean_model = match sanitize_model_id(model) {
        Ok(m) => m,
        Err(e) => {
            return GeminiTestResult {
                ok: false,
                latency_ms: 0,
                model: model.to_string(),
                message: e,
                reply_preview: None,
            }
        }
    };

    let started = Instant::now();
    match call_gemini_generate(
        &clean_key,
        &clean_model,
        "Reply with exactly the word: OK",
        "ping",
        0.0,
        512,
    ) {
        Ok(reply) => GeminiTestResult {
            ok: true,
            latency_ms: started.elapsed().as_millis() as u64,
            model: clean_model,
            message: "Connected to Gemini API successfully.".to_string(),
            reply_preview: Some(reply),
        },
        Err(err) => GeminiTestResult {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            model: clean_model,
            message: err,
            reply_preview: None,
        },
    }
}

pub fn enhance_text_with_gemini(
    api_key: &str,
    model: &str,
    instruction: &str,
    transcript: &str,
) -> Result<String, String> {
    if transcript.trim().is_empty() {
        return Ok(transcript.to_string());
    }
    let clean_key = validate_api_key(api_key)?;
    let clean_model = sanitize_model_id(model)?;
    call_gemini_generate(&clean_key, &clean_model, instruction, transcript, 0.2, 2048)
}

/// Encode raw 16-kHz mono f32 PCM samples to a minimal valid WAV byte buffer.
pub fn pcm_f32_to_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let num_samples = samples.len() as u32;
    // Convert f32 → i16
    let pcm_i16: Vec<i16> = samples
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect();
    let data_bytes = num_samples * 2; // 2 bytes per i16 sample
    let chunk_size = 36 + data_bytes;

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    // RIFF header
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&chunk_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    // fmt chunk
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    // data chunk
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for s in &pcm_i16 {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    buf
}

/// Transcribe raw audio (f32 PCM at any sample rate, mono) using the Gemini multimodal API.
/// The audio is resampled to 16 kHz internally only if the mime type is audio/wav.
/// For arbitrary file bytes (e.g. mp3, m4a, ogg), pass them as-is with the correct mime_type.
pub fn transcribe_audio_pcm_with_gemini(
    api_key: &str,
    model: &str,
    pcm_samples: &[f32],
    sample_rate: u32,
    language_hint: &str,
) -> Result<String, String> {
    let clean_key = validate_api_key(api_key)?;
    let clean_model = sanitize_model_id(model)?;

    let wav_bytes = pcm_f32_to_wav(pcm_samples, sample_rate);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&wav_bytes);

    let lang_instruction = if language_hint.starts_with("fa") {
        "The audio is in Persian (Farsi). Transcribe every spoken word exactly as said, with correct Persian spelling and half-spaces (نیم‌فاصله / ZWNJ). Return ONLY the transcribed text, nothing else."
    } else if language_hint.starts_with("en") {
        "Transcribe this audio in English exactly as spoken. Return ONLY the transcribed text."
    } else {
        "The audio may be in Persian, English, or a mix of both. Transcribe every word exactly as spoken, with correct Persian spelling/half-spaces where Persian is used. Return ONLY the transcribed text, nothing else."
    };

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{clean_model}:generateContent"
    );
    let agent = build_https_agent(10, 60)?;
    let payload = json!({
        "contents": [{
            "parts": [
                { "text": lang_instruction },
                {
                    "inline_data": {
                        "mime_type": "audio/wav",
                        "data": b64
                    }
                }
            ]
        }],
        "generationConfig": {
            "temperature": 0.0,
            "maxOutputTokens": 8192
        }
    });

    let resp = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("x-goog-api-key", &clean_key)
        .send_json(payload)
        .map_err(|e| format!("Network error while calling Gemini transcription API: {e}"))?;

    let body: Value = resp
        .into_json()
        .map_err(|e| format!("Failed to parse Gemini transcription response: {e}"))?;

    extract_gemini_text(&body)
}

/// Transcribe an audio file by its raw bytes and MIME type using Gemini multimodal API.
/// Suitable for mp3, wav, ogg, m4a, flac, aac, etc.
pub fn transcribe_audio_file_with_gemini(
    api_key: &str,
    model: &str,
    file_bytes: &[u8],
    mime_type: &str,
    language_hint: &str,
) -> Result<String, String> {
    if file_bytes.len() > 20 * 1024 * 1024 {
        return Err(
            "Audio file is too large for inline Gemini transcription (max 20 MB). \
             Please use the offline mode for long recordings."
                .to_string(),
        );
    }

    let clean_key = validate_api_key(api_key)?;
    let clean_model = sanitize_model_id(model)?;

    let b64 = base64::engine::general_purpose::STANDARD.encode(file_bytes);

    let lang_instruction = if language_hint.starts_with("fa") {
        "The audio is in Persian (Farsi). Transcribe every spoken word exactly as said, with correct Persian spelling and half-spaces (نیم‌فاصله / ZWNJ). Return ONLY the transcribed text, nothing else."
    } else if language_hint.starts_with("en") {
        "Transcribe this audio in English exactly as spoken. Return ONLY the transcribed text."
    } else {
        "The audio may be in Persian, English, or a mix of both. Transcribe every word exactly as spoken with correct Persian spelling/half-spaces where applicable. Return ONLY the transcribed text."
    };

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{clean_model}:generateContent"
    );
    let agent = build_https_agent(10, 90)?;
    let payload = json!({
        "contents": [{
            "parts": [
                { "text": lang_instruction },
                {
                    "inline_data": {
                        "mime_type": mime_type,
                        "data": b64
                    }
                }
            ]
        }],
        "generationConfig": {
            "temperature": 0.0,
            "maxOutputTokens": 8192
        }
    });

    let resp = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("x-goog-api-key", &clean_key)
        .send_json(payload)
        .map_err(|e| match e {
            ureq::Error::Transport(t) => {
                format!("Network error while calling Gemini file transcription API: {t}")
            }
            ureq::Error::Status(s, r) => {
                let body = r.into_string().unwrap_or_default();
                format!("Gemini API error ({s}): {body}")
            }
        })?;

    let body: Value = resp
        .into_json()
        .map_err(|e| format!("Failed to parse Gemini file transcription response: {e}"))?;

    extract_gemini_text(&body)
}

fn call_gemini_generate(
    api_key: &str,
    model: &str,
    instruction: &str,
    user_text: &str,
    temperature: f32,
    max_output_tokens: u32,
) -> Result<String, String> {
    let url =
        format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent");
    let agent = build_https_agent(10, 25)?;
    let payload = json!({
        "systemInstruction": {
            "parts": [{ "text": instruction }]
        },
        "contents": [{
            "role": "user",
            "parts": [{ "text": user_text }]
        }],
        "generationConfig": {
            "temperature": temperature,
            "maxOutputTokens": max_output_tokens
        }
    });

    let resp = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("x-goog-api-key", api_key)
        .send_json(payload);

    match resp {
        Ok(ok_resp) => {
            let body: Value = ok_resp
                .into_json()
                .map_err(|e| format!("Failed to parse Gemini JSON response: {e}"))?;
            extract_gemini_text(&body)
        }
        Err(ureq::Error::Status(status, err_resp)) => {
            let err_body = err_resp.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<Value>(&err_body)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| format!("HTTP {status}"));
            Err(match status {
                400 | 401 | 403 => format!("Authentication/API error ({status}): {detail}"),
                404 => format!("Model '{model}' not found ({status}): {detail}"),
                429 => format!("Gemini API quota or rate limit exceeded (429): {detail}"),
                _ => format!("Gemini API error ({status}): {detail}"),
            })
        }
        Err(ureq::Error::Transport(tr)) => Err(format!(
            "Network unreachable while contacting Gemini API: {tr}"
        )),
    }
}

pub fn extract_gemini_text(body: &Value) -> Result<String, String> {
    let text = body["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(t) = text {
        return Ok(t.to_string());
    }

    if let Some(reason) = body["candidates"][0]["finishReason"].as_str() {
        return Err(format!(
            "Gemini returned empty content (finishReason: {reason})."
        ));
    }

    Err("Gemini returned an empty or unexpected response.".to_string())
}

