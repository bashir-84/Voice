use voxlocal_lib::asr::{
    apply_custom_dictionary, parse_dictionary_json, VocalModeConfig, WordItem,
};
use voxlocal_lib::audio::conditioning::{AudioConditioner, StereoSmartDownmixer};

#[test]
fn stereo_smart_downmixer_rescues_dead_channel_without_halving_gain() {
    let mut dm = StereoSmartDownmixer::new();
    // Feed 3000 frames where left channel has speech signal and right channel is dead (0.0)
    let mut out = 0.0;
    for i in 0..3000 {
        let s = ((i as f32) * 0.05).sin() * 0.4;
        out = dm.downmix_stereo_sample(s, 0.0);
    }
    let test_val = dm.downmix_stereo_sample(0.5, 0.0);
    let _ = out;
    assert!(
        (test_val - 0.5).abs() < 0.01,
        "Expected full mono gain 0.5 when R channel is dead, got {test_val}"
    );

    // Balanced stereo channels should remain normal (L + R) / 2
    let mut balanced = StereoSmartDownmixer::new();
    for i in 0..3000 {
        let s = ((i as f32) * 0.05).sin() * 0.4;
        let _ = balanced.downmix_stereo_sample(s, s);
    }
    let b_val = balanced.downmix_stereo_sample(0.4, 0.2);
    assert!(
        (b_val - 0.3).abs() < 0.01,
        "Expected balanced stereo downmix 0.3, got {b_val}"
    );
}

#[test]
fn audio_conditioner_removes_dc_and_boosts_weak_speech_without_boosting_noise() {
    let mut cond = AudioConditioner::new(16_000);

    // 1. Feed DC-biased quiet background noise (0.25 DC + 0.001 noise) -> DC stripped, noise gain stays ~1.0x
    for _ in 0..15 {
        let mut frame: Vec<f32> = (0..640)
            .map(|i| 0.25 + ((i as f32) * 0.7).sin() * 0.001)
            .collect();
        cond.process_in_place(&mut frame);
    }
    assert!(
        cond.current_gain() < 1.15,
        "Quiet background noise should not ramp AGC gain up; got {}",
        cond.current_gain()
    );

    // 2. Feed weak 250 Hz speech-like tone (amplitude 0.025) with DC offset -> gain boosts smoothly & DC gone
    let mut last_frame = Vec::new();
    for block_idx in 0..25 {
        let mut frame: Vec<f32> = (0..640)
            .map(|i| {
                let n = block_idx * 640 + i;
                0.25 + (n as f32 * 2.0 * std::f32::consts::PI * 250.0 / 16_000.0).sin() * 0.025
            })
            .collect();
        cond.process_in_place(&mut frame);
        last_frame = frame;
    }

    let mean: f32 = last_frame.iter().sum::<f32>() / last_frame.len() as f32;
    assert!(
        mean.abs() < 0.02,
        "Expected DC bias removed cleanly, mean={mean}"
    );
    assert!(
        cond.current_gain() > 1.8,
        "Expected weak speech AGC gain > 1.8, got {}",
        cond.current_gain()
    );
    assert!(
        last_frame.iter().all(|&s| s.abs() <= 0.99),
        "Soft limiter must keep samples safely bounded below 1.0"
    );
}

#[test]
fn custom_dictionary_normalizes_compounds_and_long_typos_without_corrupting_normal_words() {
    let dict = parse_dictionary_json(
        r#"[
            {"id":"1","word":"VoxaLocal","category":"Brand"},
            {"id":"2","word":"TinyASR","category":"Tech"},
            {"id":"3","word":"هوش مصنوعی","category":"Term"},
            {"id":"4","word":"Zipformer2","category":"Tech"}
        ]"#,
    );
    assert_eq!(dict.len(), 4);

    let words = vec![
        WordItem {
            text: "voxa".into(),
            start: 0.0,
            end: 0.3,
            join: false,
        },
        WordItem {
            text: "local,".into(),
            start: 0.3,
            end: 0.6,
            join: false,
        },
        WordItem {
            text: "tinyasr".into(),
            start: 0.7,
            end: 1.0,
            join: false,
        },
        WordItem {
            text: "zipformr2".into(),
            start: 1.1,
            end: 1.5,
            join: false,
        },
        WordItem {
            text: "سلام".into(),
            start: 1.6,
            end: 1.9,
            join: false,
        },
        WordItem {
            text: "local".into(),
            start: 2.0,
            end: 2.3,
            join: false,
        },
    ];

    let fixed = apply_custom_dictionary(words, &dict);
    assert_eq!(fixed.len(), 5);
    assert_eq!(fixed[0].text, "VoxaLocal,");
    assert_eq!(fixed[0].start, 0.0);
    assert_eq!(fixed[0].end, 0.6);
    assert_eq!(fixed[1].text, "TinyASR");
    assert_eq!(fixed[2].text, "Zipformer2");
    assert_eq!(fixed[3].text, "سلام");
    assert_eq!(fixed[4].text, "local");
}

#[test]
fn vocal_mode_config_handles_legacy_and_full_json() {
    let legacy = VocalModeConfig::from_persisted_json(
        r#"{"vadThreshold":0.35,"silenceTimeout":4.5,"soundFeedback":false}"#,
    );
    assert!((legacy.vad_threshold - 0.35).abs() < 1e-5);
    assert!((legacy.silence_timeout - 4.5).abs() < 1e-5);
    assert!(!legacy.sound_feedback);
    assert!(!legacy.auto_stop_on_silence);

    let full = VocalModeConfig::from_persisted_json(
        r#"{"vadThreshold":0.6,"silenceTimeout":2.5,"soundFeedback":true,"autoStopOnSilence":true}"#,
    );
    assert!(full.auto_stop_on_silence);
}
