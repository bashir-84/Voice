use super::{capture::{open_capture_stream, AudioBlock}, devices::get_input_device, resampler::AudioResampler};
use cpal::traits::{DeviceTrait, HostTrait};
use crossbeam_channel::{bounded, Receiver};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{fs::{self, File, OpenOptions}, io::{self, BufRead, BufReader, Read, Write}, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread};
use tauri::{AppHandle, Emitter, Manager};

const RATE: usize = 16000;
const SEGMENT: usize = RATE * 300;

#[derive(Default)]
pub struct Meeting(Mutex<Option<Running>>);

struct Running {
    id: String,
    stop: Arc<AtomicBool>,
    worker: thread::JoinHandle<Result<(), String>>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Line {
    source: String,
    seconds: f64,
    text: String,
}

fn root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("meetings"))
}

fn publish(app: &AppHandle, folder: &Path, source: &str, offset: usize, events: Vec<tinyasr::Event>) -> io::Result<()> {
    for event in events {
        let tinyasr::Event::Commit(words) = event else { continue };
        let Some(first) = words.first() else { continue };
        let seconds = offset as f64 / RATE as f64 + f64::from(first.start);
        let words: Vec<_> = words.into_iter().map(crate::asr::events::WordItem::from).collect();
        let language = fs::read_to_string(folder.join("language"))?;
        let text = crate::voiceclip::words_to_text(&words, &language);
        if text.trim().is_empty() { continue; }
        let line = Line { source: source.into(), seconds, text };
        let path = folder.join(format!("{source}-{:06}.jsonl", offset / SEGMENT));
        let mut journal = OpenOptions::new().create(true).append(true).open(path)?;
        let mut bytes = serde_json::to_vec(&line)?;
        bytes.push(b'\n');
        journal.write_all(&bytes)?;
        journal.sync_data()?;
        let _ = app.emit("meeting://line", &line);
    }
    Ok(())
}

fn track(app: AppHandle, folder: PathBuf, source: &'static str, rate: u32, rx: Receiver<AudioBlock>,
    models: Arc<tinyasr::Models>, language: String) -> Result<(), String> {
    let mut resampler = AudioResampler::new(rate, RATE as u32)?;
    let languages: &[&str] = match language.as_str() {
        "both" => &["fa", "en"],
        "en" => &["en"],
        _ => &["fa"],
    };
    let new_session = || tinyasr::Session::new(&models, languages, tinyasr::Options {
        start_lang: if language == "en" { "en".into() } else { "fa".into() },
        ..Default::default()
    });
    let (tx, audio) = bounded::<(usize, Vec<f32>)>(128);
    let asr_folder = folder.clone();
    let asr_app = app.clone();
    thread::scope(|scope| {
        let recognition = scope.spawn(move || -> io::Result<()> {
            let mut session = new_session();
            let mut offset = 0;
            for (position, samples) in audio {
                let next = position / SEGMENT * SEGMENT;
                if next != offset {
                    publish(&asr_app, &asr_folder, source, offset, session.finish())?;
                    session = new_session();
                    offset = next;
                }
                publish(&asr_app, &asr_folder, source, offset, session.push(&samples))?;
            }
            publish(&asr_app, &asr_folder, source, offset, session.finish())
        });
        let record = (|| -> Result<(), String> {
            let mut position = 0;
            let mut last_sync = 0;
            let mut file: Option<File> = None;
            let mut warned = false;
            for block in rx {
                let samples = resampler.process(&block.data[..block.len])?;
                let mut remaining = samples.as_slice();
                while !remaining.is_empty() {
                    if position % SEGMENT == 0 {
                        if let Some(previous) = file.take() { previous.sync_all().map_err(|e| e.to_string())?; }
                        file = Some(File::create(folder.join(format!("{source}-{:06}.pcm", position / SEGMENT))).map_err(|e| e.to_string())?);
                    }
                    let count = remaining.len().min(SEGMENT - position % SEGMENT);
                    let chunk = &remaining[..count];
                    let bytes: Vec<_> = chunk.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
                    let current = file.as_mut().unwrap();
                    current.write_all(&bytes).map_err(|e| e.to_string())?;
                    if position + count - last_sync >= RATE {
                        current.sync_data().map_err(|e| e.to_string())?;
                        last_sync = position + count;
                    }
                    if tx.try_send((position, chunk.to_vec())).is_err() && !warned {
                        let _ = app.emit("meeting://error", "Live transcription fell behind. Recorded audio is still being saved.");
                        warned = true;
                    }
                    position += count;
                    remaining = &remaining[count..];
                }
            }
            if let Some(file) = file { file.sync_all().map_err(|e| e.to_string())?; }
            Ok(())
        })();
        drop(tx);
        let transcript = recognition.join().map_err(|_| "Meeting recognizer failed".to_string())?;
        record.and_then(|()| transcript.map_err(|e| e.to_string()))
    })
}

fn lines(folder: &Path) -> io::Result<Vec<Line>> {
    let mut lines = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("jsonl") { continue; }
        for line in BufReader::new(File::open(path)?).lines() {
            if let Ok(value) = serde_json::from_str::<Line>(&line?) { lines.push(value); }
        }
    }
    lines.sort_by(|a,b| a.seconds.total_cmp(&b.seconds));
    Ok(lines)
}

fn finalize(folder: &Path) -> io::Result<()> {
    let text = lines(folder)?.into_iter().map(|line| {
        let label = if line.source == "microphone" { "من / Microphone" } else { "جلسه / Computer" };
        format!("[{:02}:{:02}] {label} — {}\n", line.seconds as u64 / 60, line.seconds as u64 % 60, line.text)
    }).collect::<String>();
    let mut text_file = File::create(folder.join("transcript.tmp"))?;
    text_file.write_all(text.as_bytes())?;
    text_file.sync_all()?;
    drop(text_file);
    fs::rename(folder.join("transcript.tmp"), folder.join("transcript.txt"))?;
    for source in ["microphone", "system"] {
        let mut paths = fs::read_dir(folder)?.collect::<Result<Vec<_>, _>>()?;
        paths.retain(|p| p.file_name().to_string_lossy().starts_with(source) && p.path().extension().is_some_and(|e| e == "pcm"));
        if paths.is_empty() { continue; }
        paths.sort_by_key(|p| p.file_name());
        let mut length = 0u64;
        for path in &paths { length += path.metadata()?.len() & !1; }
        let length = u32::try_from(length).ok().filter(|n| *n <= u32::MAX - 36)
            .ok_or_else(|| io::Error::other("Recording exceeds WAV size limit"))?;
        let mut wav = File::create(folder.join(format!("{source}.tmp")))?;
        wav.write_all(b"RIFF")?;
        wav.write_all(&(length + 36).to_le_bytes())?;
        wav.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0")?;
        wav.write_all(&(RATE as u32).to_le_bytes())?;
        wav.write_all(&(RATE as u32 * 2).to_le_bytes())?;
        wav.write_all(b"\x02\0\x10\0data")?;
        wav.write_all(&length.to_le_bytes())?;
        for path in paths {
            let length = path.metadata()?.len() & !1;
            io::copy(&mut io::Read::take(File::open(path.path())?, length), &mut wav)?;
        }
        wav.sync_all()?;
        drop(wav);
        fs::rename(folder.join(format!("{source}.tmp")), folder.join(format!("{source}.wav")))?;
    }
    let mic = folder.join("microphone.wav");
    let system = folder.join("system.wav");
    if mic.is_file() && system.is_file() {
        let mut microphone = BufReader::new(File::open(mic)?);
        let mut computer = BufReader::new(File::open(system)?);
        let mut header = [0; 44];
        microphone.read_exact(&mut header)?;
        let mic_length = u32::from_le_bytes(header[40..44].try_into().unwrap());
        computer.read_exact(&mut header)?;
        let computer_length = u32::from_le_bytes(header[40..44].try_into().unwrap());
        let length = mic_length.max(computer_length).checked_mul(2)
            .filter(|n| *n <= u32::MAX - 36)
            .ok_or_else(|| io::Error::other("Combined WAV exceeds size limit"))?;
        header[4..8].copy_from_slice(&(length + 36).to_le_bytes());
        header[22..24].copy_from_slice(&2u16.to_le_bytes());
        header[28..32].copy_from_slice(&(RATE as u32 * 4).to_le_bytes());
        header[32..34].copy_from_slice(&4u16.to_le_bytes());
        header[40..44].copy_from_slice(&length.to_le_bytes());
        let mut output = io::BufWriter::new(File::create(folder.join("meeting.tmp"))?);
        output.write_all(&header)?;
        for position in (0..mic_length.max(computer_length)).step_by(2) {
            let mut frame = [0; 4];
            if position < mic_length { microphone.read_exact(&mut frame[..2])?; }
            if position < computer_length { computer.read_exact(&mut frame[2..])?; }
            output.write_all(&frame)?;
        }
        output.flush()?;
        output.get_ref().sync_all()?;
        drop(output);
        fs::rename(folder.join("meeting.tmp"), folder.join("meeting.wav"))?;
    }
    Ok(())
}

impl Meeting {
    pub fn active(&self) -> bool { self.0.lock().is_some() }
}

#[tauri::command]
pub async fn start_meeting(app: AppHandle, source: String, language: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let meeting = app.state::<Meeting>();
        let mut active = meeting.0.lock();
        let engine = app.state::<Arc<crate::asr::AsrEngine>>();
        let capture = app.state::<Arc<super::AudioCapture>>();
        if active.is_some() || engine.is_recording() || capture.is_capturing()
            || app.state::<Arc<crate::commands::offline_audio_file::OfflineJob>>().running.load(Ordering::Acquire) {
            return Err("Audio capture or transcription is already running.".into());
        }
        let sources: &[&str] = match source.as_str() {
            "microphone" => &["microphone"],
            "system" => &["system"],
            "mixed" => &["microphone", "system"],
            _ => return Err("Unknown audio source.".into()),
        };
        let models = engine.ensure_models_loaded()?;
        let language = language.unwrap_or_else(|| {
            let mode = engine.settings().language_mode;
            if mode == "fa,en" { "both".into() } else { mode }
        });
        if !matches!(language.as_str(), "fa" | "en" | "both") {
            return Err("Unknown meeting language.".into());
        }
        let microphone = capture.get_selected_device();
        let id = uuid::Uuid::new_v4().to_string();
        let folder = root(&app)?.join(&id);
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        fs::write(folder.join("language"), &language).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop_worker = stop.clone();
        let worker_app = app.clone();
        let (ready_tx, ready_rx) = bounded(1);
        let worker = thread::spawn(move || {
            let setup = || -> Result<Vec<_>, String> {
                let mut inputs = Vec::new();
                for &source in sources {
                    let (device, config) = if source == "microphone" {
                        get_input_device(microphone.as_deref())?
                    } else {
                        let device = cpal::default_host().default_output_device().ok_or("No Windows playback device")?;
                        let config = device.default_output_config().map_err(|e| e.to_string())?;
                        (device, config)
                    };
                    let rate = config.sample_rate().0;
                    let (tx, rx) = bounded(256);
                    let error_app = worker_app.clone();
                    let error_stop = stop_worker.clone();
                    let stream = open_capture_stream(device, config, tx, Arc::new(super::buffer::AudioBufferStats::new()), move |error| {
                        let _ = error_app.emit("meeting://error", error.to_string());
                        error_stop.store(true, Ordering::Release);
                    })?;
                    inputs.push((source, rate, rx, stream));
                }
                Ok(inputs)
            };
            let inputs = match setup() {
                Ok(inputs) => inputs,
                Err(error) => { let _ = ready_tx.send(Err(error.clone())); return Err(error); }
            };
            let mut streams = Vec::new();
            let mut workers = Vec::new();
            for (source, rate, rx, stream) in inputs {
                streams.push(stream);
                let (app, folder, models, language, stop) =
                    (worker_app.clone(), folder.clone(), models.clone(), language.clone(), stop_worker.clone());
                workers.push(thread::spawn(move || {
                    let result = track(app.clone(), folder, source, rate, rx, models, language);
                    if let Err(error) = &result {
                        let _ = app.emit("meeting://error", error);
                        stop.store(true, Ordering::Release);
                    }
                    result
                }));
            }
            let _ = ready_tx.send(Ok(()));
            while !stop_worker.load(Ordering::Acquire) { thread::sleep(std::time::Duration::from_millis(20)); }
            drop(streams);
            let mut result = Ok(());
            for worker in workers {
                match worker.join() {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => result = Err(error),
                    Err(_) => result = Err("Meeting recording worker failed".into()),
                }
            }
            result.and_then(|()| finalize(&folder).map_err(|e| e.to_string()))
        });
        match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(())) => { *active = Some(Running { id: id.clone(), stop, worker }); Ok(id) }
            Ok(Err(error)) => Err(error),
            Err(_) => { stop.store(true, Ordering::Release); Err("Meeting capture timed out.".into()) }
        }
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn stop_meeting(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Meeting>();
        let mut active = state.0.lock();
        let running = active.take().ok_or("No active meeting")?;
        running.stop.store(true, Ordering::Release);
        running.worker.join().map_err(|_| "Meeting recording failed".to_string())??;
        Ok(root(&app)?.join(running.id).to_string_lossy().into_owned())
    }).await.map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct MeetingEntry {
    id: String,
    title: Option<String>,
}

#[tauri::command]
pub fn list_meetings(app: AppHandle) -> Result<Vec<MeetingEntry>, String> {
    let root = root(&app)?;
    if !root.exists() { return Ok(Vec::new()); }
    let mut ids: Vec<_> = fs::read_dir(&root).map_err(|e| e.to_string())?.filter_map(Result::ok)
        .filter(|entry| entry.path().join("language").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|id| uuid::Uuid::parse_str(id).is_ok()).collect();
    ids.sort_by_key(|id| std::cmp::Reverse(root_modified(&app, id)));
    Ok(ids.into_iter().map(|id| {
        let title = fs::read_to_string(root.join(&id).join("title.txt")).ok();
        MeetingEntry { id, title }
    }).collect())
}

fn root_modified(app: &AppHandle, id: &str) -> Option<std::time::SystemTime> {
    fs::metadata(root(app).ok()?.join(id)).ok()?.modified().ok()
}

#[tauri::command]
pub async fn recover_meeting(app: AppHandle, id: String) -> Result<(String, Vec<Line>), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Meeting>();
        let active = state.0.lock();
        if active.is_some() { return Err("End the active meeting before recovering another.".into()); }
        let id = uuid::Uuid::parse_str(&id).map_err(|e| e.to_string())?;
        let folder = root(&app)?.join(id.to_string());
        finalize(&folder).map_err(|e| e.to_string())?;
        let text = lines(&folder).map_err(|e| e.to_string())?;
        Ok((folder.to_string_lossy().into_owned(), text))
    }).await.map_err(|e| e.to_string())?
}


fn encode_meeting_mp3(source: &Path, destination: &Path) -> io::Result<()> {
    let mut command = std::process::Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let result = command.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(source)
        .args(["-map", "0:a:0", "-c:a", "libmp3lame", "-b:a", "32k", "-f", "mp3"])
        .arg(destination)
        .output()
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                io::Error::new(error.kind(), "FFmpeg is required to export meeting audio as MP3.")
            } else { error }
        })?;
    if !result.status.success() {
        return Err(io::Error::other(format!("MP3 export failed: {}", String::from_utf8_lossy(&result.stderr).trim())));
    }
    File::options().write(true).open(destination)?.sync_all()
}

#[tauri::command]
pub async fn save_meeting(app: AppHandle, id: String, name: String, destination: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Meeting>();
        let active = state.0.lock();
        if active.is_some() { return Err("End the active meeting before saving.".into()); }
        let id = uuid::Uuid::parse_str(&id).map_err(|e| e.to_string())?;
        let folder = root(&app)?.join(id.to_string());
        let name = name.trim();
        if name.is_empty() || name.ends_with('.') || name.chars().count() > 100 ||
            name.chars().any(|c| c.is_control() || r#"<>:"/\|?*"#.contains(c)) {
            return Err("Enter a valid Windows folder name (up to 100 characters).".into());
        }
        let destination = PathBuf::from(destination);
        if !destination.is_absolute() || !destination.is_dir() {
            return Err("Choose an existing destination folder.".into());
        }
        finalize(&folder).map_err(|e| e.to_string())?;
        let output = destination.join(name);
        fs::create_dir(&output).map_err(|e| format!("Could not create the meeting folder: {e}"))?;
        let audio = if folder.join("meeting.wav").is_file() { "meeting.wav" }
            else if folder.join("microphone.wav").is_file() { "microphone.wav" } else { "system.wav" };
        let mut created = Vec::new();
        let result = (|| -> io::Result<()> {
            let text_path = output.join(format!("{name}.txt"));
            let mut target = OpenOptions::new().create_new(true).write(true).open(&text_path)?;
            created.push(text_path);
            io::copy(&mut File::open(folder.join("transcript.txt"))?, &mut target)?;
            target.sync_all()?;
            if folder.join(audio).is_file() {
                let audio_path = output.join(format!("{name}.mp3"));
                OpenOptions::new().create_new(true).write(true).open(&audio_path)?;
                created.push(audio_path.clone());
                encode_meeting_mp3(&folder.join(audio), &audio_path)?;
            }
            let mut title = File::create(folder.join("title.tmp"))?;
            title.write_all(name.as_bytes())?;
            title.sync_all()?;
            drop(title);
            fs::rename(folder.join("title.tmp"), folder.join("title.txt"))
        })();
        if let Err(error) = result {
            for path in created { let _ = fs::remove_file(path); }
            let _ = fs::remove_dir(&output);
            return Err(error.to_string());
        }
        Ok(output.to_string_lossy().into_owned())
    }).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_merges_audio_parts_and_ignores_a_torn_transcript_line() {
        let folder = std::env::temp_dir().join(format!("voiceclip-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("microphone-000000.pcm"), [1, 0]).unwrap();
        fs::write(folder.join("microphone-000001.pcm"), [2, 0, 9]).unwrap();
        fs::write(folder.join("system-000000.pcm"), [3, 0]).unwrap();
        fs::write(folder.join("system-000000.jsonl"),
            b"{\"source\":\"system\",\"seconds\":1,\"text\":\"Hello\"}\n{").unwrap();
        finalize(&folder).unwrap();
        finalize(&folder).unwrap();
        assert_eq!(&fs::read(folder.join("microphone.wav")).unwrap()[44..], &[1, 0, 2, 0]);
        assert_eq!(&fs::read(folder.join("meeting.wav")).unwrap()[44..], &[1, 0, 3, 0, 2, 0, 0, 0]);
        assert!(fs::read_to_string(folder.join("transcript.txt")).unwrap().contains("Hello"));
        assert!(folder.join("microphone-000001.pcm").exists());
        fs::remove_dir_all(folder).unwrap();
    }
}
