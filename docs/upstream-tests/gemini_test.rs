use serde_json::json;
use voxlocal_lib::system::gemini::{
    extract_gemini_text, mask_api_key, pcm_f32_to_wav, sanitize_model_id,
    transcribe_audio_file_with_gemini, validate_api_key, ExecutionMode, GeminiPromptPreset,
    GeminiSettings, GeminiSettingsUpdate, GeminiState, DEFAULT_GEMINI_MODEL,
};

#[test]
fn gemini_state_defaults_to_offline_without_key() {
    let state = GeminiState::new();
    assert_eq!(state.execution_mode(), ExecutionMode::Offline);
    assert!(!state.has_api_key());

    let pub_settings = state.public_settings();
    assert!(!pub_settings.has_api_key);
    assert!(pub_settings.masked_api_key.is_empty());
    assert_eq!(pub_settings.model, DEFAULT_GEMINI_MODEL);
    assert_eq!(pub_settings.preset, GeminiPromptPreset::Grammar);
    assert!(pub_settings.auto_refine_dictation);
}

#[test]
fn switching_to_online_requires_api_key_and_reverts_when_deleted() {
    let state = GeminiState::new();

    let err = state
        .set_execution_mode(ExecutionMode::Online)
        .expect_err("Online mode must fail without a saved API key");
    assert!(
        err.contains("GEMINI_KEY_REQUIRED"),
        "Unexpected error message: {err}"
    );
    assert_eq!(state.execution_mode(), ExecutionMode::Offline);

    state
        .apply_update(GeminiSettingsUpdate {
            api_key: Some("AIzaSyTestKeyExample1234567890".to_string()),
            model: "gemini-2.5-flash".to_string(),
            preset: GeminiPromptPreset::Formal,
            custom_prompt: String::new(),
            auto_refine_dictation: true,
        })
        .expect("Valid key should save cleanly");

    let payload = state
        .set_execution_mode(ExecutionMode::Online)
        .expect("Online mode should succeed after key is saved");
    assert_eq!(payload.mode, ExecutionMode::Online);
    assert!(payload.has_api_key);

    // Clearing the API key must force execution mode back to Offline.
    let cleared = state.clear_api_key();
    assert!(cleared.api_key.is_empty());
    assert!(!state.has_api_key());
    assert_eq!(state.execution_mode(), ExecutionMode::Offline);
}

#[test]
fn apply_update_preserves_existing_key_when_omitted_and_masks_public_output() {
    let state = GeminiState::new();
    let sample_key = "AIzaSyAbCdEfGhIjKlMnOpQrStUvWxYz9876";

    state
        .apply_update(GeminiSettingsUpdate {
            api_key: Some(sample_key.to_string()),
            model: "gemini-2.5-pro".to_string(),
            preset: GeminiPromptPreset::Grammar,
            custom_prompt: "  custom instructions  ".to_string(),
            auto_refine_dictation: false,
        })
        .expect("Initial save should succeed");

    // Updating model/preset with None preserves existing secret key.
    let updated = state
        .apply_update(GeminiSettingsUpdate {
            api_key: None,
            model: "gemini-2.5-flash-lite".to_string(),
            preset: GeminiPromptPreset::Custom,
            custom_prompt: "Fix only punctuation".to_string(),
            auto_refine_dictation: true,
        })
        .expect("Update without api_key should preserve existing key");

    assert_eq!(updated.api_key, sample_key);
    assert_eq!(updated.model, "gemini-2.5-flash-lite");
    assert_eq!(updated.preset, GeminiPromptPreset::Custom);
    assert!(updated.auto_refine_dictation);

    let pub_settings = state.public_settings();
    assert!(pub_settings.has_api_key);
    assert_eq!(pub_settings.masked_api_key, "AIza••••9876");
    assert!(!pub_settings.masked_api_key.contains("AbCdEfGh"));
}

#[test]
fn key_masking_and_validation_rejects_invalid_inputs() {
    assert_eq!(mask_api_key(""), "");
    assert_eq!(mask_api_key("short"), "••••••••");
    assert_eq!(mask_api_key("AIza1234567890wxyz"), "AIza••••wxyz");

    assert!(validate_api_key("").is_err());
    assert!(validate_api_key("tiny").is_err());
    assert!(validate_api_key("AIzaSyInvalid key with spaces 12345").is_err());
    assert!(validate_api_key("  AIzaSyValidKeyWithoutSpaces1234  ").is_ok());

    assert_eq!(sanitize_model_id("").unwrap(), DEFAULT_GEMINI_MODEL);
    assert_eq!(
        sanitize_model_id("  gemini-2.5-flash  ").unwrap(),
        "gemini-2.5-flash"
    );
    assert!(sanitize_model_id("gemini/bad?model").is_err());
}

#[test]
fn hydrate_never_enters_online_mode_if_persisted_key_is_empty() {
    let state = GeminiState::new();
    let settings = GeminiSettings::from_persisted_json(
        r#"{"apiKey":"","model":"","preset":"summarize","customPrompt":"","autoRefineDictation":false}"#,
    );
    assert_eq!(settings.model, DEFAULT_GEMINI_MODEL);
    assert_eq!(settings.preset, GeminiPromptPreset::Summarize);

    state.hydrate(settings, ExecutionMode::Online);
    assert_eq!(state.execution_mode(), ExecutionMode::Offline);
}

#[test]
fn prompt_presets_and_response_extractor_behave_as_expected() {
    for preset in [
        GeminiPromptPreset::Grammar,
        GeminiPromptPreset::Formal,
        GeminiPromptPreset::Summarize,
        GeminiPromptPreset::TranslateFaEn,
    ] {
        assert!(!preset.instruction("").is_empty());
    }
    assert_eq!(
        GeminiPromptPreset::Custom.instruction("Make this concise."),
        "Make this concise."
    );
    assert_eq!(
        GeminiPromptPreset::Custom.instruction("   "),
        GeminiPromptPreset::Grammar.instruction("")
    );

    let ok_payload = json!({
        "candidates": [{
            "content": {
                "parts": [{ "text": "  سلام دنیا، متن اصلاح شد.  " }]
            },
            "finishReason": "STOP"
        }]
    });
    assert_eq!(
        extract_gemini_text(&ok_payload).unwrap(),
        "سلام دنیا، متن اصلاح شد."
    );

    let blocked_payload = json!({
        "candidates": [{
            "finishReason": "SAFETY"
        }]
    });
    let err = extract_gemini_text(&blocked_payload).unwrap_err();
    assert!(err.contains("SAFETY"));

    assert!(extract_gemini_text(&json!({})).is_err());
}

#[test]
fn pcm_f32_to_wav_produces_valid_16k_mono_header_and_size() {
    let samples = vec![0.0_f32, 0.5, -0.5, 1.0, -1.0];
    let wav = pcm_f32_to_wav(&samples, 16_000);
    assert_eq!(wav.len(), 44 + samples.len() * 2);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(&wav[12..16], b"fmt ");
    assert_eq!(&wav[36..40], b"data");
    let sr = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
    assert_eq!(sr, 16_000);
}

#[test]
fn online_file_transcription_rejects_oversized_files_before_network() {
    let oversized = vec![0_u8; 20 * 1024 * 1024 + 1];
    let err = transcribe_audio_file_with_gemini(
        "AIzaSyTestKeyExample1234567890",
        "gemini-2.5-flash",
        &oversized,
        "audio/wav",
        "fa",
    )
    .expect_err("Files > 20MB should be rejected locally");
    assert!(err.contains("20 MB"));
}

