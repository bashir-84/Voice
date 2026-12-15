use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use std::collections::VecDeque;
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

use crate::asr::events::AudioLevelPayload;
use crate::asr::AsrEngine;
use crate::audio::buffer::{calculate_rms_and_peak, AudioBufferStats};
use crate::audio::conditioning::{AudioConditioner, StereoSmartDownmixer};
use crate::audio::devices::get_input_device;
use crate::audio::resampler::AudioResampler;

pub const AUDIO_CHUNK_CAPACITY: usize = 2048;

/// Fixed-capacity audio block to guarantee zero heap allocation inside CPAL real-time callback.
#[derive(Clone, Copy)]
pub struct AudioBlock {
    pub data: [f32; AUDIO_CHUNK_CAPACITY],
    pub len: usize,
    pub(crate) meeting_us: u64,
}

impl AudioBlock {
    #[inline(always)]
    pub fn new() -> Self {
        Self {
            data: [0.0f32; AUDIO_CHUNK_CAPACITY],
            len: 0,
            meeting_us: 0,
        }
    }
}

enum CaptureControl {
    Stop,
}

pub struct AudioCapture {
    source: RwLock<String>,
    selected_device_name: Arc<RwLock<Option<String>>>,
    control_tx: Arc<RwLock<Option<Sender<CaptureControl>>>>,
    is_running: Arc<AtomicBool>,
    capture_handle: Arc<RwLock<Option<JoinHandle<()>>>>,
    stats: Arc<AudioBufferStats>,
}

impl AudioCapture {
    pub fn new() -> Self {
        Self {
            source: RwLock::new("microphone".into()),
            selected_device_name: Arc::new(RwLock::new(None)),
            control_tx: Arc::new(RwLock::new(None)),
            is_running: Arc::new(AtomicBool::new(false)),
            capture_handle: Arc::new(RwLock::new(None)),
            stats: Arc::new(AudioBufferStats::new()),
        }
    }

    pub fn set_selected_device(&self, name: Option<String>) {
        *self.selected_device_name.write() = name;
    }

    pub fn get_selected_device(&self) -> Option<String> {
        self.selected_device_name.read().clone()
    }

    pub fn is_capturing(&self) -> bool {
        self.is_running.load(Ordering::SeqCst)
    }

    pub fn stats(&self) -> Arc<AudioBufferStats> {
        Arc::clone(&self.stats)
    }

    pub fn source(&self) -> String {
        self.source.read().clone()
    }

    pub fn set_source(&self, source: String) -> Result<(), String> {
        if !matches!(source.as_str(), "microphone" | "system" | "mixed") {
            return Err("Invalid audio source.".into());
        }
        *self.source.write() = source;
        Ok(())
    }

    pub fn start_capture(&self, app: AppHandle, asr_engine: Arc<AsrEngine>) -> Result<(), String> {
        if self.is_running.load(Ordering::SeqCst) {
            log::warn!("Audio capture is already running");
            return Ok(());
        }

        let device_name = self.selected_device_name.read().clone();
        let source = self.source();
        let system_device = || {
            let device = cpal::default_host().default_output_device()
                .ok_or("No default Windows playback device.")?;
            let config = device.default_output_config().map_err(|e| e.to_string())?;
            Ok::<_, String>((device, config))
        };
        let (device, supported_config) = if source == "system" {
            system_device()?
        } else {
            get_input_device(device_name.as_deref())?
        };
        let secondary = if source == "mixed" {
            match system_device() {
                Ok(device) => Some(device),
                Err(error) => {
                    log::warn!("System audio unavailable; using microphone: {error}");
                    None
                }
            }
        } else {
            None
        };
        let sample_rate = supported_config.sample_rate().0;
        let session_id = asr_engine.active_session_id();
        let primary_source = if source == "system" { "system" } else { "microphone" };
        let primary_health = super::health::InputHealth::new();
        let secondary_health = (source == "mixed").then(super::health::InputHealth::new);

        let (audio_tx, audio_rx) = bounded::<AudioBlock>(128);
        let (ready_tx, ready_rx) = bounded::<Result<(), String>>(1);
        let (control_tx, control_rx) = bounded::<CaptureControl>(1);

        let stats_clone = Arc::clone(&self.stats);
        let is_running_clone = Arc::clone(&self.is_running);
        self.is_running.store(true, Ordering::SeqCst);
        *self.control_tx.write() = Some(control_tx);

        let capture_worker = thread::Builder::new()
            .name("voxlocal-audio-capture-thread".to_string())
            .spawn(move || {
                let primary_failed = primary_health.clone();
                let err_fn = move |_| primary_failed.fail();

                let setup = (|| {
                    let stream = open_capture_stream(device, supported_config, audio_tx, Arc::clone(&stats_clone), primary_health.clone(), err_fn.clone())?;
                    let secondary = if let Some(((device, config), health)) = secondary.zip(secondary_health.clone()) {
                        let open_secondary = || {
                            let resampler = AudioResampler::new(config.sample_rate().0, 16000)?;
                            let (tx, rx) = bounded(128);
                            let mut reported = false;
                            let failed = health.clone();
                            let stream = open_capture_stream(device, config, tx, stats_clone, health, move |error| {
                                failed.fail();
                                if !reported {
                                    log::warn!("System audio disconnected; continuing with microphone: {error}");
                                    reported = true;
                                }
                            })?;
                            Ok::<_, String>((stream, rx, resampler))
                        };
                        match open_secondary() {
                            Ok(stream) => Some(stream),
                            Err(error) => {
                                log::warn!("System audio unavailable; using microphone: {error}");
                                None
                            }
                        }
                    } else {
                        None
                    };
                    Ok::<_, String>((stream, secondary))
                })();
                let (stream, secondary) = match setup {
                    Ok(streams) => streams,
                    Err(error) => { let _ = ready_tx.send(Err(error)); return; }
                };
                let (secondary_stream, mixer) = match secondary {
                    Some((stream, rx, resampler)) => (Some(stream), Some((rx, resampler, VecDeque::new()))),
                    None => (None, None),
                };

                let _ = ready_tx.send(Ok(()));
                let is_running_proc = Arc::clone(&is_running_clone);
                let app_proc = app.clone();
                let asr_engine_proc = Arc::clone(&asr_engine);
                let proc_handle = thread::spawn(move || {
                    run_capture_processing_loop(
                        app_proc,
                        asr_engine_proc,
                        audio_rx,
                        sample_rate,
                        is_running_proc,
                        mixer,
                    );
                });

                let mut primary = super::health::HealthReporter::new(primary_health, primary_source);
                let mut secondary = secondary_health.map(|state| {
                    if secondary_stream.is_none() { state.fail(); }
                    super::health::HealthReporter::new(state, "system")
                });
                while let Err(crossbeam_channel::RecvTimeoutError::Timeout) = control_rx.recv_timeout(Duration::from_millis(50)) {
                    if let Some(id) = session_id.as_deref() {
                        primary.poll(&app, id);
                        if let Some(reporter) = secondary.as_mut() { reporter.poll(&app, id); }
                    }
                }

                let _ = stream.pause();
                drop(stream);
                drop(secondary_stream);

                is_running_clone.store(false, Ordering::SeqCst);
                let _ = proc_handle.join();
                log::info!("Audio capture stream stopped cleanly on capture thread.");
            })
            .map_err(|e| format!("Failed to spawn audio capture thread: {e}"))?;

        *self.capture_handle.write() = Some(capture_worker);
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(()),
            result => {
                self.stop_capture();
                Err(match result {
                    Ok(Err(error)) => error,
                    _ => "Audio capture startup timed out.".into(),
                })
            }
        }
    }

    pub fn stop_capture(&self) {
        if !self.is_running.swap(false, Ordering::SeqCst) {
            return;
        }

        if let Some(tx) = self.control_tx.write().take() {
            let _ = tx.send(CaptureControl::Stop);
        }

        if let Some(handle) = self.capture_handle.write().take() {
            let _ = handle.join();
        }

        log::info!("CPAL audio capture stopped.");
    }
}

pub(super) fn open_capture_stream(
    device: cpal::Device,
    supported: cpal::SupportedStreamConfig,
    audio_tx: Sender<AudioBlock>,
    stats_clone: Arc<AudioBufferStats>,
    health: Arc<super::health::InputHealth>,
    err_fn: impl FnMut(cpal::StreamError) + Send + 'static,
) -> Result<cpal::Stream, String> {
    let sample_format = supported.sample_format();
    let channels = supported.channels() as usize;
    let rate = supported.sample_rate().0;
    let mut meter = super::health::Meter::new(health, rate, channels);
    let config = supported.into();
    let stream = match sample_format {
        SampleFormat::F32 => {
            let tx = audio_tx.clone();
            let stats = Arc::clone(&stats_clone);
            let mut downmixer = StereoSmartDownmixer::new();
            device.build_input_stream(
                &config,
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    let Some((skip, start)) = meter.recording_window(data.len() / channels, rate) else { return; };
                    let data = &data[skip * channels..];
                    meter.observe(data.iter().map(|&sample| f64::from(sample)));
                    push_downmixed_f32(data, channels, &tx, &stats, &mut downmixer, start, rate);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let tx = audio_tx.clone();
            let stats = Arc::clone(&stats_clone);
            let mut downmixer = StereoSmartDownmixer::new();
            device.build_input_stream(
                &config,
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    let Some((skip, start)) = meter.recording_window(data.len() / channels, rate) else { return; };
                    let data = &data[skip * channels..];
                    meter.observe(data.iter().map(|&sample| f64::from(sample) / 32768.0));
                    push_downmixed_i16(data, channels, &tx, &stats, &mut downmixer, start, rate);
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let tx = audio_tx.clone();
            let stats = Arc::clone(&stats_clone);
            let mut downmixer = StereoSmartDownmixer::new();
            device.build_input_stream(
                &config,
                move |data: &[u16], _: &cpal::InputCallbackInfo| {
                    let Some((skip, start)) = meter.recording_window(data.len() / channels, rate) else { return; };
                    let data = &data[skip * channels..];
                    meter.observe(data.iter().map(|&sample| (f64::from(sample) - 32768.0) / 32768.0));
                    push_downmixed_u16(data, channels, &tx, &stats, &mut downmixer, start, rate);
                },
                err_fn,
                None,
            )
        }
        _ => return Err("Unsupported audio sample format.".into()),
    }.map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

/// Zero-allocation mono downmixing from f32 input into fixed-size stack blocks.
#[inline(always)]
fn push_downmixed_f32(
    data: &[f32],
    channels: usize,
    tx: &Sender<AudioBlock>,
    stats: &AudioBufferStats,
    downmixer: &mut StereoSmartDownmixer,
    start: u64,
    rate: u32,
) {
    if channels == 0 {
        return;
    }

    let total_frames = data.len() / channels;
    let mut frame_idx = 0;
    let ch_f32 = channels as f32;

    while frame_idx < total_frames {
        let mut block = AudioBlock::new();
        let chunk_frames = (total_frames - frame_idx).min(AUDIO_CHUNK_CAPACITY);

        if channels == 1 {
            for i in 0..chunk_frames {
                block.data[i] = data[frame_idx + i].clamp(-1.0, 1.0);
            }
        } else if channels == 2 {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * 2;
                block.data[i] = downmixer.downmix_stereo_sample(data[start], data[start + 1]);
            }
        } else {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * channels;
                let frame = &data[start..start + channels];
                let sum: f32 = frame.iter().sum();
                block.data[i] = (sum / ch_f32).clamp(-1.0, 1.0);
            }
        }

        block.len = chunk_frames;
        if start > 0 { block.meeting_us = start + frame_idx as u64 * 1_000_000 / u64::from(rate); }
        stats.record_captured(chunk_frames);

        if tx.try_send(block).is_err() {
            stats.record_dropped(chunk_frames);
        }

        frame_idx += chunk_frames;
    }
}

/// Zero-allocation mono downmixing from i16 input into fixed-size stack blocks.
#[inline(always)]
fn push_downmixed_i16(
    data: &[i16],
    channels: usize,
    tx: &Sender<AudioBlock>,
    stats: &AudioBufferStats,
    downmixer: &mut StereoSmartDownmixer,
    start: u64,
    rate: u32,
) {
    if channels == 0 {
        return;
    }

    let total_frames = data.len() / channels;
    let mut frame_idx = 0;
    let scale = 1.0 / 32768.0;
    let ch_f32 = channels as f32;

    while frame_idx < total_frames {
        let mut block = AudioBlock::new();
        let chunk_frames = (total_frames - frame_idx).min(AUDIO_CHUNK_CAPACITY);

        if channels == 1 {
            for i in 0..chunk_frames {
                block.data[i] = (data[frame_idx + i] as f32 * scale).clamp(-1.0, 1.0);
            }
        } else if channels == 2 {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * 2;
                block.data[i] = downmixer.downmix_stereo_sample(
                    data[start] as f32 * scale,
                    data[start + 1] as f32 * scale,
                );
            }
        } else {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * channels;
                let frame = &data[start..start + channels];
                let sum: f32 = frame.iter().map(|&s| s as f32 * scale).sum();
                block.data[i] = (sum / ch_f32).clamp(-1.0, 1.0);
            }
        }

        block.len = chunk_frames;
        if start > 0 { block.meeting_us = start + frame_idx as u64 * 1_000_000 / u64::from(rate); }
        stats.record_captured(chunk_frames);

        if tx.try_send(block).is_err() {
            stats.record_dropped(chunk_frames);
        }

        frame_idx += chunk_frames;
    }
}

/// Zero-allocation mono downmixing from u16 input into fixed-size stack blocks.
#[inline(always)]
fn push_downmixed_u16(
    data: &[u16],
    channels: usize,
    tx: &Sender<AudioBlock>,
    stats: &AudioBufferStats,
    downmixer: &mut StereoSmartDownmixer,
    start: u64,
    rate: u32,
) {
    if channels == 0 {
        return;
    }

    let total_frames = data.len() / channels;
    let mut frame_idx = 0;
    let scale = 1.0 / 32768.0;
    let ch_f32 = channels as f32;

    while frame_idx < total_frames {
        let mut block = AudioBlock::new();
        let chunk_frames = (total_frames - frame_idx).min(AUDIO_CHUNK_CAPACITY);

        if channels == 2 {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * 2;
                block.data[i] = downmixer.downmix_stereo_sample(
                    (data[start] as f32 - 32768.0) * scale,
                    (data[start + 1] as f32 - 32768.0) * scale,
                );
            }
        } else {
            for i in 0..chunk_frames {
                let start = (frame_idx + i) * channels;
                let frame = &data[start..start + channels];
                let sum: f32 = frame.iter().map(|&s| (s as f32 - 32768.0) * scale).sum();
                block.data[i] = (sum / ch_f32).clamp(-1.0, 1.0);
            }
        }

        block.len = chunk_frames;
        if start > 0 { block.meeting_us = start + frame_idx as u64 * 1_000_000 / u64::from(rate); }
        stats.record_captured(chunk_frames);

        if tx.try_send(block).is_err() {
            stats.record_dropped(chunk_frames);
        }

        frame_idx += chunk_frames;
    }
}

fn run_capture_processing_loop(
    app: AppHandle,
    asr_engine: Arc<AsrEngine>,
    rx: Receiver<AudioBlock>,
    source_sample_rate: u32,
    is_running: Arc<AtomicBool>,
    mut mixer: Option<(Receiver<AudioBlock>, AudioResampler, VecDeque<f32>)>,
) {
    let mut resampler = match AudioResampler::new(source_sample_rate, 16000) {
        Ok(r) => r,
        Err(e) => {
            log::error!("Failed to initialize audio resampler: {e}");
            return;
        }
    };
    let mut conditioner = AudioConditioner::new(16_000);

    let mut last_level_emit = Instant::now();
    let level_emit_interval = Duration::from_millis(50);
    let mut heard_speech = false;
    let mut quiet_samples = 0usize;
    let mut auto_stop_dispatched = false;
    let vocal_cfg = asr_engine.vocal_mode_config();
    let capture_id = asr_engine.active_session_id();
    let mut process = |mut resampled_16k: Vec<f32>| {
        conditioner.process_in_place(&mut resampled_16k);
        let (rms, peak, db) = calculate_rms_and_peak(&resampled_16k);

        // Scale adaptive threshold from user's VAD sensitivity slider (0.2..0.8)
        let sensitivity_factor =
            1.6 + vocal_cfg.vad_threshold.clamp(0.2, 0.8) * 3.0;
        let dynamic_speech_thresh =
            (conditioner.noise_floor_rms() * sensitivity_factor).max(0.003);
        let is_speech = rms > dynamic_speech_thresh || db > -48.0;

        if is_speech {
            heard_speech = true;
            quiet_samples = 0;
        } else {
            quiet_samples = quiet_samples.saturating_add(resampled_16k.len());
        }

        if last_level_emit.elapsed() >= level_emit_interval {
            let _ = app.emit(
                "audio://level",
                AudioLevelPayload {
                    rms,
                    peak,
                    db,
                    is_speech,
                },
            );
            last_level_emit = Instant::now();
        }

        asr_engine.feed_audio(resampled_16k);

        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if !auto_stop_dispatched
            && is_running.load(Ordering::Acquire)
            && vocal_cfg.auto_stop_on_silence
            && heard_speech
            && asr_engine.active_origin()
                == Some(crate::asr::SessionOrigin::QuickDictation)
            && quiet_samples as f32 / 16000.0
                >= vocal_cfg.silence_timeout.clamp(1.0, 10.0)
        {
            auto_stop_dispatched = true;
            let app_stop = app.clone();
            let expected = capture_id.clone();
            std::thread::spawn(move || {
                use tauri::Manager;
                if let Some(sm) = app_stop.try_state::<Arc<crate::shortcuts::manager::ShortcutManager>>() {
                    if let Some(id) = expected { sm.stop_on_silence(&app_stop, &id); }
                }
            });
        }
    };

    while is_running.load(Ordering::Relaxed) || !rx.is_empty() {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(block) => {
                if block.len == 0 {
                    continue;
                }
                let raw_mono_slice = &block.data[..block.len];

                match resampler.process(raw_mono_slice) {
                    Ok(mut resampled_16k) => {
                        if !resampled_16k.is_empty() {
                            if let Some((rx, resampler, pending)) = mixer.as_mut() {
                                for block in rx.try_iter() {
                                    if let Ok(samples) = resampler.process(&block.data[..block.len]) {
                                        pending.extend(samples);
                                    }
                                }
                                if pending.len() > 3200 {
                                    pending.drain(..pending.len() - 3200);
                                }
                                for sample in &mut resampled_16k {
                                    if let Some(system) = pending.pop_front() {
                                        *sample = (*sample + system).clamp(-1.0, 1.0);
                                    }
                                }
                            }
                            process(resampled_16k);
                        }
                    }
                    Err(e) => {
                        log::error!("Resampling error in capture worker: {e}");
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                if let Some((system, resampler, pending)) = mixer.as_mut() {
                    let mut samples: Vec<f32> = pending.drain(..).collect();
                    for block in system.try_iter() {
                        if let Ok(block) = resampler.process(&block.data[..block.len]) {
                            samples.extend(block);
                        }
                    }
                    if !samples.is_empty() {
                        process(samples);
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }

    if let Ok(mut flushed) = resampler.flush() {
        if !flushed.is_empty() {
            conditioner.process_in_place(&mut flushed);
            asr_engine.feed_audio(flushed);
        }
    }

    let _ = app.emit(
        "audio://level",
        AudioLevelPayload {
            rms: 0.0,
            peak: 0.0,
            db: -96.0,
            is_speech: false,
        },
    );
}
