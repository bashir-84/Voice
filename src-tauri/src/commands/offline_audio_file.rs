use crate::{asr::AsrEngine, storage::SettingsRepository};

const LIMITS_KEY: &str = "audio_file_limits";

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioFileLimits {
    max_mib: u32,
    max_minutes: u32,
}

impl AudioFileLimits {
    fn validate(&self) -> Result<(), String> {
        if !(1..=512).contains(&self.max_mib) || !(1..=60).contains(&self.max_minutes) {
            return Err("Use 1–512 MiB and 1–60 whole minutes.".into());
        }
        Ok(())
    }

    fn load(repo: &SettingsRepository) -> Result<Self, String> {
        let Some(raw) = repo.get(LIMITS_KEY)? else {
            return Ok(Self { max_mib: 64, max_minutes: 5 });
        };
        let limits: Self = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        limits.validate()?;
        Ok(limits)
    }
}

#[tauri::command]
pub fn get_audio_file_limits(repo: State<'_, Arc<SettingsRepository>>) -> Result<AudioFileLimits, String> {
    AudioFileLimits::load(&repo)
}

#[tauri::command]
pub fn save_audio_file_limits(repo: State<'_, Arc<SettingsRepository>>, limits: AudioFileLimits) -> Result<AudioFileLimits, String> {
    limits.validate()?;
    repo.set(LIMITS_KEY, &serde_json::to_string(&limits).map_err(|e| e.to_string())?)?;
    Ok(limits)
}
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::{fs::{self, File, OpenOptions}, io::{Read, Seek, SeekFrom, Write}, path::PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

#[derive(Default)]
pub struct OfflineJob {
    pub running: AtomicBool,
    pub(crate) cancelled: AtomicBool,
    paused: AtomicBool,
    staging: parking_lot::Mutex<Option<StagedWave>>,
    active_id: parking_lot::Mutex<Option<String>>,
}

impl OfflineJob {
    fn begin(&self, id: Option<String>) -> Result<(), String> {
        let mut active = self.active_id.lock();
        if self.running.swap(true, Ordering::AcqRel) { return Err("An audio file is already being processed.".into()); }
        self.cancelled.store(false, Ordering::Release);
        self.paused.store(false, Ordering::Release);
        *active = id;
        Ok(())
    }

    fn finish(&self) {
        *self.active_id.lock() = None;
        self.running.store(false, Ordering::Release);
    }
}
struct StagedWave {
    id: String,
    path: PathBuf,
    expected: u64,
    written: u64,
}

impl Drop for StagedWave {
    fn drop(&mut self) { let _ = fs::remove_file(&self.path); }
}

#[tauri::command]
pub fn begin_staged_wave(app: AppHandle, job: State<'_, Arc<OfflineJob>>, repo: State<'_, Arc<SettingsRepository>>,
    id: String, size: u64) -> Result<(), String> {
    let id = uuid::Uuid::parse_str(&id).map_err(|_| "Invalid audio job id.")?.to_string();
    let limit = u64::from(AudioFileLimits::load(&repo)?.max_mib) * 1024 * 1024;
    if size < 12 || size > limit { return Err("Invalid audio file or file size exceeds the configured limit.".into()); }
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("audio-conversion");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if let Ok(available) = crate::audio::meeting::free_space(&dir) {
        if available < size { return Err("Not enough disk space to prepare this audio file file.".into()); }
    }
    let path = dir.join(format!("{id}.wav.part"));
    let mut staging = job.staging.lock();
    if staging.is_some() { return Err("Another audio file is being prepared.".into()); }
    OpenOptions::new().create_new(true).write(true).open(&path).map_err(|e| e.to_string())?;
    *staging = Some(StagedWave { id, path, expected: size, written: 0 });
    Ok(())
}

#[tauri::command]
pub fn append_staged_wave(job: State<'_, Arc<OfflineJob>>, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else { return Err("Expected binary audio file data.".into()); };
    if bytes.len() <= 36 || bytes.len() > 1024 * 1024 + 36 { return Err("Invalid audio file chunk size.".into()); }
    let (id, chunk) = bytes.split_at(36);
    let mut staging = job.staging.lock();
    let wave = staging.as_mut().filter(|wave| wave.id.as_bytes() == id).ok_or("audio file job is no longer active.")?;
    if wave.written + chunk.len() as u64 > wave.expected { return Err("audio file exceeds its declared size.".into()); }
    OpenOptions::new().append(true).open(&wave.path).and_then(|mut file| file.write_all(chunk)).map_err(|e| e.to_string())?;
    wave.written += chunk.len() as u64;
    Ok(())
}

#[tauri::command]
pub fn discard_staged_wave(job: State<'_, Arc<OfflineJob>>, id: String) {
    let mut staging = job.staging.lock();
    if staging.as_ref().is_some_and(|wave| wave.id == id) { *staging = None; }
}

#[tauri::command]
pub async fn transcribe_staged_wave(app: AppHandle, engine: State<'_, Arc<AsrEngine>>, job: State<'_, Arc<OfflineJob>>,
    repo: State<'_, Arc<SettingsRepository>>, id: String, language: String, format: Option<String>) -> Result<TimedTranscript, String> {
    let limits = AudioFileLimits::load(&repo)?;
    let wave = {
        let mut staging = job.staging.lock();
        let wave = staging.as_ref().filter(|wave| wave.id == id && wave.expected == wave.written)
            .ok_or("audio file was not fully received.")?;
        if wave.written > u64::from(limits.max_mib) * 1024 * 1024 { return Err("audio file exceeds the configured size limit.".into()); }
        staging.take().unwrap()
    };
    job.begin(Some(id.clone()))?;
    let _ = app.emit("voiceclip://audio-file-started", Some(id));
    let job = Arc::clone(&job);
    let worker_job = Arc::clone(&job);
    let engine = Arc::clone(&engine);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _staged = wave;
        if (engine.is_recording() && !engine.performance.read().priority) || app.state::<crate::audio::meeting::Meeting>().active() { return Err("Stop recording first.".into()); }
        let file = File::open(&_staged.path).map_err(|e| e.to_string())?;
        if let Some(extension @ ("mp3" | "m4a")) = format.as_deref() {
            let (input, total) = compressed_input(file, extension, limits.max_minutes)?;
            return decode_stream(&app, &engine, &worker_job, &language, input, total);
        }
        let input = WaveInput::open(file, limits.max_minutes)?;
        let count = input.frames;
        decode_stream(&app, &engine, &worker_job, &language, input, count)
    }).await;
    job.finish();
    result.map_err(|e| e.to_string())?
}

fn compressed_input(file: File, extension: &str, max_minutes: u32)
    -> Result<(impl Iterator<Item = Result<(Vec<f32>, u64), String>>, u64), String>
{
    use symphonia::core::{
        audio::SampleBuffer, codecs::{DecoderOptions, CODEC_TYPE_AAC, CODEC_TYPE_ALAC, CODEC_TYPE_MP3},
        errors::Error, formats::FormatOptions, io::MediaSourceStream,
        meta::MetadataOptions, probe::Hint,
    };

    let file_size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut hint = Hint::new();
    hint.with_extension(extension);
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|error| format!("Could not open this audio file: {error}"))?.format;
    let track = format.tracks().iter().find(|track| match extension {
        "mp3" => track.codec_params.codec == CODEC_TYPE_MP3,
        _ => matches!(track.codec_params.codec, CODEC_TYPE_AAC | CODEC_TYPE_ALAC),
    })
        .ok_or("No supported audio track was found. M4A requires AAC or ALAC.")?;
    let track_id = track.id;
    // Container durations use track ticks. Fall back to compressed packet bytes.
    let ticks = track.codec_params.n_frames.filter(|n| *n > 0);
    let total = ticks.unwrap_or(file_size);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|error| format!("Unsupported audio codec: {error}"))?;
    let mut resampler: Option<(u32, crate::audio::resampler::AudioResampler)> = None;
    let mut total_frames = 0u64;
    let mut finished = false;

    let chunks = std::iter::from_fn(move || {
        if finished { return None; }
        let result = (|| {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    finished = true;
                    let (_, resampler) = resampler.as_mut().ok_or("No audio samples were decoded.")?;
                    return resampler.flush().map(|samples| (samples, 0));
                }
                Err(error) => return Err(format!("Could not read the audio packet: {error}")),
            };
            if packet.track_id() != track_id { return Ok((Vec::new(), 0)); }
            let units = if ticks.is_some() { packet.dur() } else { packet.data.len() as u64 };
            let decoded = decoder.decode(&packet)
                .map_err(|error| format!("Could not decode the audio packet: {error}"))?;
            let spec = *decoded.spec();
            let channels = spec.channels.count();
            if !(1..=8).contains(&channels) || !(8000..=192000).contains(&spec.rate) || decoded.capacity() > 262144 {
                return Err("Unsupported audio channel count, sample rate or packet size.".into());
            }
            if resampler.is_none() {
                resampler = Some((spec.rate, crate::audio::resampler::AudioResampler::new(spec.rate, 16000)?));
            }
            let (rate, resampler) = resampler.as_mut().unwrap();
            if *rate != spec.rate { return Err("The audio sample rate changed during decoding.".into()); }
            let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            buffer.copy_interleaved_ref(decoded);
            let mono: Vec<f32> = buffer.samples().chunks_exact(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32).collect();
            let frames = mono.len() as u64;
            total_frames += frames;
            if total_frames > u64::from(*rate) * 60 * u64::from(max_minutes) {
                return Err(format!("Audio is longer than {max_minutes} minutes."));
            }
            resampler.process(&mono).map(|samples| (samples, units))
        })();
        if result.is_err() { finished = true; }
        Some(result)
    });
    Ok((chunks, total))
}

struct WaveInput {
    file: File,
    channels: usize,
    frames: u64,
    remaining: u64,
    resampler: crate::audio::resampler::AudioResampler,
    finished: bool,
}

impl WaveInput {
    fn open(mut file: File, max_minutes: u32) -> Result<Self, String> {
        fn read(file: &mut File, bytes: &mut [u8]) -> Result<(), String> {
            file.read_exact(bytes).map_err(|_| "The WAV file is truncated.".into())
        }
        let length = file.metadata().map_err(|e| e.to_string())?.len();
        let mut header = [0; 12];
        read(&mut file, &mut header)?;
        if &header[..4] != b"RIFF" || &header[8..] != b"WAVE" { return Err("Expected a RIFF WAV file.".into()); }
        let mut format = None;
        loop {
            let mut chunk = [0; 8];
            read(&mut file, &mut chunk)?;
            let size = u64::from(u32::from_le_bytes(chunk[4..].try_into().unwrap()));
            let start = file.stream_position().map_err(|e| e.to_string())?;
            if start + size > length { return Err("The WAV file is truncated.".into()); }
            if &chunk[..4] == b"data" {
                let (channels, rate) = format.ok_or("The WAV format header is missing.")?;
                let frame_bytes = 2 * channels as u64;
                let frames = size / frame_bytes;
                if size % frame_bytes != 0 || frames == 0 || frames > u64::from(rate) * 60 * u64::from(max_minutes) {
                    return Err(format!("Invalid PCM samples or audio longer than {max_minutes} minutes."));
                }
                return Ok(Self { file, channels, frames, remaining: frames, finished: false,
                    resampler: crate::audio::resampler::AudioResampler::new(rate, 16000)? });
            }
            if &chunk[..4] == b"fmt " && size >= 16 {
                let mut fmt = [0; 16];
                read(&mut file, &mut fmt)?;
                let channels = usize::from(u16::from_le_bytes([fmt[2], fmt[3]]));
                let rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
                if u16::from_le_bytes([fmt[0], fmt[1]]) != 1 || !(1..=8).contains(&channels) ||
                    !(8000..=192000).contains(&rate) || u16::from_le_bytes([fmt[14], fmt[15]]) != 16 ||
                    usize::from(u16::from_le_bytes([fmt[12], fmt[13]])) != 2 * channels {
                    return Err("This streaming WAV reader requires 16-bit PCM.".into());
                }
                format = Some((channels, rate));
            }
            file.seek(SeekFrom::Start(start + size + size % 2)).map_err(|e| e.to_string())?;
        }
    }
}

impl Iterator for WaveInput {
    type Item = Result<(Vec<f32>, u64), String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            if self.finished { return None; }
            self.finished = true;
            return Some(self.resampler.flush().map(|samples| (samples, 0)));
        }
        let frames = self.remaining.min(8192);
        self.remaining -= frames;
        let mut bytes = vec![0; frames as usize * self.channels * 2];
        if let Err(error) = self.file.read_exact(&mut bytes) { return Some(Err(error.to_string())); }
        let mono: Vec<_> = bytes.chunks_exact(self.channels * 2).map(|frame| {
            let sum = frame.chunks_exact(2).map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]]))).sum::<f32>();
            sum / (32768.0 * self.channels as f32)
        }).collect();
        Some(self.resampler.process(&mono).map(|samples| (samples, frames)))
    }
}

#[tauri::command]
pub fn pause_offline_audio_file(job: State<'_, Arc<OfflineJob>>, id: String, paused: bool) -> Result<(), String> {
    let active = job.active_id.lock();
    if active.as_deref() != Some(id.as_str()) || job.cancelled.load(Ordering::Acquire) {
        return Err("This conversion is no longer active.".into());
    }
    job.paused.store(paused, Ordering::Release);
    Ok(())
}

#[tauri::command]
pub fn cancel_offline_audio_file(job: State<'_, Arc<OfflineJob>>, id: String) {
    let active = job.active_id.lock();
    if active.as_deref() == Some(id.as_str()) { job.cancelled.store(true, Ordering::Release); }
}

#[tauri::command]
pub async fn transcribe_offline_audio_file(
    app: AppHandle,
    engine: State<'_, Arc<AsrEngine>>,
    job: State<'_, Arc<OfflineJob>>,
    request: tauri::ipc::Request<'_>,
    repo: State<'_, Arc<SettingsRepository>>,
) -> Result<TimedTranscript, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected binary audio samples.".into());
    };
    let max_minutes = AudioFileLimits::load(&repo)?.max_minutes;
    let (id, offset) = if bytes.first() == Some(&255) {
        let id = bytes.get(1..37).and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|id| uuid::Uuid::parse_str(id).ok()).ok_or("Invalid audio job id.")?;
        (Some(id.to_string()), 37)
    } else { (None, 0) };
    job.begin(id.clone())?;
    let job = Arc::clone(&job);
    let engine = Arc::clone(&engine);
    let _ = app.emit("voiceclip://audio-file-started", id);
    let bytes = bytes.clone();
    let worker_job = Arc::clone(&job);
    let result = tauri::async_runtime::spawn_blocking(move || {
        if (engine.is_recording() && !engine.performance.read().priority) || app.state::<crate::audio::meeting::Meeting>().active() { return Err("Stop recording first.".into()); }
        let (language, pcm) = parse_audio_request(&bytes[offset..], max_minutes)?;
        decode_timed(&app, &engine, &worker_job, &pcm, language)
    }).await;
    job.finish();
    result.map_err(|e| e.to_string())?
}

pub(crate) fn decode(app: &AppHandle, engine: &AsrEngine, job: &OfflineJob, pcm: &[i16], language: &str) -> Result<String, String> {
    decode_timed(app, engine, job, pcm, language).map(|result| result.text)
}

#[derive(serde::Serialize)]
pub struct TimedTranscript {
    version: u32,
    text: String,
    segments: Vec<serde_json::Value>,
}

fn decode_timed(app: &AppHandle, engine: &AsrEngine, job: &OfflineJob, pcm: &[i16], language: &str) -> Result<TimedTranscript, String> {
    let chunks = pcm.chunks(16000).map(|chunk| {
        let samples = chunk.iter().map(|&sample| f32::from(sample) / 32768.0).collect();
        Ok((samples, chunk.len() as u64))
    });
    decode_stream(app, engine, job, language, chunks, pcm.len() as u64)
}

fn decode_stream(app: &AppHandle, engine: &AsrEngine, job: &OfflineJob, language: &str,
    chunks: impl Iterator<Item = Result<(Vec<f32>, u64), String>>, count: u64) -> Result<TimedTranscript, String> {
    let (languages, start_lang): (&[&str], &str) = match language {
        "fa" => (&["fa"], "fa"),
        "en" => (&["en"], "en"),
        "fa,en" => (&["fa", "en"], "fa"),
        _ => return Err("Choose Persian, English, or both.".into()),
    };
    if job.cancelled.load(Ordering::Acquire) { return Err("Transcription cancelled.".into()); }
    let id = job.active_id.lock().clone();
    let report = |stage: &str, progress: f64| {
        let _ = app.emit("voiceclip://audio-file-progress",
            serde_json::json!({ "id": id, "stage": stage, "progress": progress }));
    };
    report("model", 0.0);
    let model = engine.ensure_models_loaded()?;
    let mut session = tinyasr::Session::new(&model, languages, tinyasr::Options { start_lang: start_lang.into(), ..Default::default() });
    let mut words = Vec::new();
    let mut ranges = Vec::new();
    let mut append = |events: Vec<tinyasr::Event>| {
        for event in events {
            if let tinyasr::Event::Commit(items) = event {
                let start = words.len();
                words.extend(items.into_iter().map(|word| crate::asr::events::WordItem { text: word.text, start: word.start, end: word.end, join: word.join }));
                ranges.push(start..words.len());
            }
        }
    };
    report("speech", 0.0);
    let mut waiting = false;
    let mut last_progress = std::time::Instant::now();
    let mut processed = 0;
    let mut sample_count = 0u64;
    let mut chunks = chunks;
    loop {
        while (job.paused.load(Ordering::Acquire) || engine.is_recording()) && !job.cancelled.load(Ordering::Acquire) {
            if !waiting && engine.is_recording() {
                report("waiting", 0.0);
                waiting = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        if job.cancelled.load(Ordering::Acquire) { return Err("Transcription cancelled.".into()); }
        if waiting {
            report("speech", 0.0);
            waiting = false;
        }
        let Some(chunk) = chunks.next() else { break };
        let (samples, units) = chunk?;
        processed += units;
        sample_count += samples.len() as u64;
        if !samples.is_empty() { append(session.push(&samples)); }
        if count > 0 && last_progress.elapsed().as_millis() >= 250 {
            let progress = (processed as f64 / count as f64).min(0.99);
            report("speech", progress);
            last_progress = std::time::Instant::now();
        }
    }
    report("finalizing", 1.0);
    append(session.finish());
    if job.cancelled.load(Ordering::Acquire) { return Err("Transcription cancelled.".into()); }
    let text = crate::voiceclip::words_to_text(&words, language);
    let dictionary = crate::asr::personal_dictionary::Dictionary::snapshot(app);
    let mut last_end = 0;
    let segments = ranges.into_iter().enumerate().filter_map(|(id, range)| {
        let group = &words[range];
        let (first, last) = (group.first()?, group.last()?);
        if !first.start.is_finite() || !last.end.is_finite() || first.start < 0.0 { return None; }
        let start = ((first.start * 1000.0) as u64).max(last_end);
        let end = ((last.end * 1000.0) as u64).min(sample_count * 1000 / 16000);
        if end <= start { return None; }
        last_end = end;
        Some(serde_json::json!({
            "id": id, "startMs": start, "endMs": end, "source": "file",
            "originalText": crate::voiceclip::words_to_text(group, language)
        }))
    }).collect();
    Ok(TimedTranscript { version: 1, text: if dictionary.files { dictionary.apply(text) } else { text }, segments })
}

#[tauri::command]
pub async fn choose_audio_export_folder(app: AppHandle) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().blocking_pick_folder().map(|file| {
            file.into_path().map(|path| path.to_string_lossy().into_owned()).map_err(|error| error.to_string())
        }).transpose()
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn export_audio_transcript(
    app: AppHandle, name: String, text: String, format: String, folder: Option<String>,
) -> Result<bool, String> {
    let (label, contents) = match format.as_str() {
        "txt" => ("Plain text", text),
        "md" => ("Markdown", text),
        "html" => {
            let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            ("HTML", format!(
                "<!doctype html><meta charset=\"utf-8\"><title>VoiceClip</title>\n\
                 <div dir=\"auto\" style=\"white-space:pre-wrap;overflow-wrap:anywhere;line-height:1.75\">{escaped}</div>"
            ))
        }
        _ => return Err("Unsupported transcript format.".into()),
    };
    let stem = std::path::Path::new(&name).file_stem()
        .and_then(|stem| stem.to_str()).unwrap_or("VoiceClip").to_owned();
    let file_name = format!("{stem}.{format}");
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(folder) = folder {
            let folder = PathBuf::from(folder);
            if !folder.is_absolute() || !folder.is_dir() { return Err("The export folder is unavailable.".into()); }
            for index in 0..10_000 {
                let name = if index == 0 { file_name.clone() } else { format!("{stem} ({index}).{format}") };
                match OpenOptions::new().write(true).create_new(true).open(folder.join(name)) {
                    Ok(mut file) => { file.write_all(contents.as_bytes()).map_err(|error| error.to_string())?; return Ok(true); }
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => return Err(error.to_string()),
                }
            }
            return Err("No available output name.".into());
        }
        let Some(file) = app.dialog().file()
            .set_file_name(file_name)
            .add_filter(label, &[format.as_str()])
            .blocking_save_file()
        else { return Ok(false); };
        let path = file.into_path().map_err(|error| error.to_string())?;
        std::fs::write(path, contents).map_err(|error| error.to_string())?;
        Ok(true)
    }).await.map_err(|error| error.to_string())?
}

fn parse_audio_request(bytes: &[u8], max_minutes: u32) -> Result<(&'static str, Vec<i16>), String> {
    let (language, samples) = bytes.split_first().ok_or("No audio was passed.")?;
    let language = match language {
        0 => "fa",
        1 => "en",
        2 => "fa,en",
        _ => return Err("Choose Persian, English, or both.".into()),
    };
    if samples.is_empty() || samples.len() % 2 != 0 || samples.len() > 16000 * 60 * max_minutes as usize * 2 {
        return Err(format!("Invalid audio or duration exceeds {max_minutes} minutes."));
    }
    Ok((language, samples.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()))
}
#[cfg(test)]
mod tests {
    use super::parse_audio_request;

    #[test]
    fn saved_duration_limit_changes_accepted_payload_size() {
        let mut request = vec![0; 1 + 16000 * 60 * 2 + 2];
        request[0] = 1;
        assert!(parse_audio_request(&request, 1).is_err());
        assert!(parse_audio_request(&request, 2).is_ok());
    }

    #[test]
    fn invalid_audio_requests_do_not_prevent_a_valid_retry() {
        for bytes in [&[][..], &[3, 0, 0], &[0, 7]] {
            assert!(parse_audio_request(bytes, 5).is_err());
        }
        assert_eq!(parse_audio_request(&[1, 0, 128, 255, 127], 5).unwrap(), ("en", vec![-32768, 32767]));
        assert_eq!(parse_audio_request(&[0, 1, 0], 5).unwrap(), ("fa", vec![1]));
    }
}
