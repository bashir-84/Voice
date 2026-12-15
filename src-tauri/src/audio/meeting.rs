use super::{capture::{open_capture_stream, AudioBlock}, devices::get_input_device, resampler::AudioResampler};
use cpal::traits::{DeviceTrait, HostTrait};
use crossbeam_channel::{bounded, Receiver};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{fs::{self, File, OpenOptions}, io::{self, BufRead, BufReader, Read, Write}, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicBool, Ordering}}, thread};
use tauri::{AppHandle, Emitter, Manager};
use crate::asr::personal_dictionary::Dictionary;

pub mod view;

const RATE: usize = 16000;
const SEGMENT: usize = RATE * 300;

#[derive(Default)]
pub struct Meeting(Mutex<Option<Running>>, Mutex<Option<(String, Arc<AtomicBool>)>>);

#[tauri::command]
pub fn cancel_meeting_repair(app: AppHandle, id: String) -> Result<(), String> {
    let state = app.state::<Meeting>();
    let active = state.1.lock();
    let (_, cancel) = active.as_ref().filter(|(current, _)| current == &id)
        .ok_or("Repair is no longer active")?;
    cancel.store(true, Ordering::Release);
    Ok(())
}

struct Running {
    id: String,
    paused: Arc<super::health::MeetingClock>,
    stop: Arc<AtomicBool>,
    worker: thread::JoinHandle<Result<(), String>>,
    finished: Arc<AtomicBool>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Line {
    #[serde(default)]
    id: String,
    source: String,
    seconds: f64,
    #[serde(default)]
    end: Option<f64>,
    text: String,
}

fn root(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("meetings"))
}

#[cfg(windows)]
pub(crate) fn free_space(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0;
    let ok = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut()) };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(available) }
}

#[cfg(not(windows))]
pub(crate) fn free_space(_path: &Path) -> io::Result<u64> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "Available storage check is unavailable."))
}

#[tauri::command]
pub fn meeting_free_space(app: AppHandle) -> Result<u64, String> {
    let folder = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    free_space(&folder).map_err(|e| e.to_string())
}

fn wav_reserve(folder: &Path, channels: usize) -> u64 {
    let mut sizes = [0u64; 2];
    if let Ok(items) = fs::read_dir(folder) {
        for item in items.flatten() {
            if !item.path().extension().is_some_and(|ext| ext == "pcm") { continue; }
            let index = usize::from(item.file_name().to_string_lossy().starts_with("system-"));
            sizes[index] += item.metadata().map_or(0, |info| info.len());
        }
    }
    sizes[0] + sizes[1] + if channels == 2 { 2 * sizes[0].max(sizes[1]) } else { 0 }
}

fn write_lines(journal: &mut File, source: &str, offset: usize, language: &str, dictionary: &Dictionary, events: Vec<tinyasr::Event>) -> io::Result<Vec<Line>> {
    let mut lines = Vec::new();
    for event in events {
        let tinyasr::Event::Commit(words) = event else { continue };
        let Some(first) = words.first() else { continue };
        let seconds = offset as f64 / RATE as f64 + f64::from(first.start);
        let words_end = f64::from(words.last().unwrap().end);
        let words: Vec<_> = words.into_iter().map(crate::asr::events::WordItem::from).collect();
        let text = crate::voiceclip::words_to_text(&words, language);
        let text = if dictionary.meetings { dictionary.apply(text) } else { text };
        if text.trim().is_empty() { continue; }
        let id = format!("{source}-{}-{}", (seconds * RATE as f64).round() as usize, offset + (words_end * RATE as f64).round() as usize);
        let line = Line { id, source: source.into(), seconds, end: Some(offset as f64 / RATE as f64 + words_end), text };
        let mut bytes = serde_json::to_vec(&line)?;
        bytes.push(b'\n');
        journal.write_all(&bytes)?;
        lines.push(line);
    }
    Ok(lines)
}

fn publish(app: &AppHandle, folder: &Path, source: &str, offset: usize, language: &str, dictionary: &Dictionary, events: Vec<tinyasr::Event>) -> io::Result<()> {
    if events.is_empty() { return Ok(()); }
    let path = folder.join(format!("{source}-{:06}.jsonl", offset / SEGMENT));
    let mut journal = OpenOptions::new().create(true).append(true).open(path)?;
    let lines = write_lines(&mut journal, source, offset, language, dictionary, events)?;
    if lines.is_empty() { return Ok(()); }
    journal.sync_data()?;
    let session_id = folder.file_name().and_then(|id| id.to_str()).unwrap_or_default();
    let _ = app.emit("meeting://lines", serde_json::json!({ "sessionId": session_id, "lines": lines }));
    Ok(())
}

fn new_session<'a>(models: &'a tinyasr::Models, language: &str) -> tinyasr::Session<'a> {
    let languages: &[&str] = match language {
        "both" => &["fa", "en"],
        "en" => &["en"],
        _ => &["fa"],
    };
    tinyasr::Session::new(models, languages, tinyasr::Options {
        start_lang: if language == "en" { "en".into() } else { "fa".into() },
        ..Default::default()
    })
}

// Half-open intervals on the recorded 16 kHz timeline. A successful push is
// independent of whether the recognizer committed any words (including silence).
type Ranges = Vec<(usize, usize)>;

fn extend(ranges: &mut Ranges, start: usize, end: usize) {
    if let Some(last) = ranges.last_mut().filter(|last| last.1 == start) {
        last.1 = end;
    } else { ranges.push((start, end)); }
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Coverage {
    saved: Ranges,
    #[serde(default)]
    padding: Ranges,
    sent: Ranges,
    processed: Ranges,
    full: Ranges,
    disconnected: Ranges,
    repair: Ranges,
    #[serde(default)]
    live_processed: Option<Ranges>,
    rebuilt: bool,
    journal_bytes: Option<u64>,
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut file = File::options().create_new(true).write(true).open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temporary, path)
}

fn profile_lock(app: &AppHandle) -> Result<File, String> {
    let dir = root(app)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options.open(dir.join(".meeting.lock")).map_err(|_| "Meeting storage is locked or inaccessible.".into())
}

fn checked_folder(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    let dir = root(app)?.canonicalize().map_err(|e| e.to_string())?;
    let path = dir.join(uuid::Uuid::parse_str(id).map_err(|e| e.to_string())?.to_string());
    if path.canonicalize().map_err(|e| e.to_string())? != path || !path.join("language").is_file() {
        return Err("Invalid meeting folder".into());
    }
    for item in fs::read_dir(&path).map_err(|e| e.to_string())? {
        let item = item.map_err(|e| e.to_string())?;
        if item.file_type().map_err(|e| e.to_string())?.is_symlink() {
            return Err("Unexpected link in meeting storage".into());
        }
    }
    Ok(path)
}

type Ledger = Arc<Mutex<std::collections::BTreeMap<usize, Coverage>>>;

fn persist(folder: &Path, source: &str, index: usize, mut data: Coverage, finished: bool) -> io::Result<()> {
    let stem = folder.join(format!("{source}-{index:06}"));
    let start = index * SEGMENT;
    let end = start + (stem.with_extension("pcm").metadata()?.len() / 2) as usize;
    data.saved = vec![(start, end)];
    data.repair.clear();
    let mut cursor = start;
    for &(from, to) in &data.processed {
        if cursor < from { extend(&mut data.repair, cursor, from); }
        cursor = to;
    }
    if cursor < end { extend(&mut data.repair, cursor, end); }
    if finished {
        data.journal_bytes = Some(match stem.with_extension("jsonl").metadata() {
            Ok(info) => info.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            Err(e) => return Err(e),
        });
    }
    atomic_write(&stem.with_extension("coverage"), &serde_json::to_vec(&data)?)
}

fn checkpoint(ledger: &Ledger, folder: &Path, source: &str, segment: usize, end: usize, contiguous: bool) -> io::Result<()> {
    let stem = format!("{source}-{segment:06}");
    let data = ledger.lock().get(&segment).cloned().unwrap_or_default();
    persist(folder, source, segment, data, true)?;
    if contiguous && fs::metadata(folder.join(format!("{stem}.pcm")))?.len() == ((end - segment * SEGMENT) * 2) as u64 {
        fs::remove_file(folder.join(format!("{stem}.pending")))?;
    }
    Ok(())
}

fn track(app: AppHandle, folder: PathBuf, source: &'static str, rate: u32, rx: Receiver<AudioBlock>,
    models: Arc<tinyasr::Models>, language: String, stop: &AtomicBool) -> Result<(), String> {
    let mut resampler = AudioResampler::new(rate, RATE as u32)?;
    let (tx, audio) = bounded::<(usize, Vec<f32>)>(128);
    let ledger = Ledger::default();
    let processed = ledger.clone();
    let asr_folder = folder.clone();
    let asr_app = app.clone();
    let dictionary = read_dictionary(&folder).map_err(|error| error.to_string())?;
    thread::scope(|scope| {
        let recognition = scope.spawn(move || -> io::Result<()> {
            let mut session = new_session(&models, &language);
            let mut offset = 0;
            let mut last_end = 0;
            let mut segment = None;
            let mut contiguous = true;
            for (position, samples) in audio {
                let next = position / SEGMENT;
                if segment != Some(next) || position != last_end {
                    if let Some(previous) = segment {
                        publish(&asr_app, &asr_folder, source, offset, &language, &dictionary, session.finish())?;
                        if previous != next {
                            checkpoint(&processed, &asr_folder, source, previous, last_end, contiguous)?;
                        }
                    }
                    session = new_session(&models, &language);
                    offset = position;
                    segment = Some(next);
                    contiguous = position % SEGMENT == 0;
                }
                last_end = position + samples.len();
                publish(&asr_app, &asr_folder, source, offset, &language, &dictionary, session.push(&samples))?;
                extend(&mut processed.lock().entry(next).or_default().processed, position, last_end);
            }
            if let Some(segment) = segment {
                publish(&asr_app, &asr_folder, source, offset, &language, &dictionary, session.finish())?;
                checkpoint(&processed, &asr_folder, source, segment, last_end, contiguous)?;
            }
            Ok(())
        });
        let record = (|| -> Result<(), String> {
            let mut position: usize = 0;
            let mut last_sync = 0;
            let mut file: Option<File> = None;
            let mut warned = false;
            let mut disconnected = false;
            loop {
                let block = rx.recv().ok();
                let samples = match &block {
                    Some(block) => resampler.process(&block.data[..block.len])?,
                    None => resampler.flush()?,
                };
                // Loopback callbacks can stop entirely during desktop silence.
                // Keep both tracks on the same active-time axis without allocating
                // an unbounded silence buffer or counting time spent paused.
                let expected = block.as_ref().map_or(position, |b| (b.meeting_us * RATE as u64 / 1_000_000) as usize);
                let mut padding = expected.saturating_sub(position);
                if padding < RATE / 8 { padding = 0; }
                let silence = [0.0f32; 640];
                let mut actual = samples.as_slice();
                while padding > 0 || !actual.is_empty() {
                    let remaining = if padding > 0 { &silence[..padding.min(silence.len())] } else { actual };
                    if position % SEGMENT == 0 {
                        if let Some(previous) = file.take() { previous.sync_all().map_err(|e| e.to_string())?; }
                        File::create(folder.join(format!("{source}-{:06}.pending", position / SEGMENT)))
                            .and_then(|marker| marker.sync_all()).map_err(|e| e.to_string())?;
                        file = Some(File::create(folder.join(format!("{source}-{:06}.pcm", position / SEGMENT))).map_err(|e| e.to_string())?);
                    }
                    let count = remaining.len().min(SEGMENT - position % SEGMENT);
                    let chunk = &remaining[..count];
                    let bytes: Vec<_> = chunk.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
                    let current = file.as_mut().unwrap();
                    current.write_all(&bytes).map_err(|e| e.to_string())?;
                    let index = position / SEGMENT;
                    let end = position + count;
                    let failure = {
                        let mut state = ledger.lock();
                        let data = state.entry(index).or_default();
                        if padding > 0 { extend(&mut data.padding, position, end); }
                        match tx.try_send((position, chunk.to_vec())) {
                            Ok(()) => { extend(&mut data.sent, position, end); None }
                            Err(crossbeam_channel::TrySendError::Full(_)) => {
                                extend(&mut data.full, position, end); Some("full")
                            }
                            Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                                extend(&mut data.disconnected, position, end); Some("disconnected")
                            }
                        }
                    };
                    if end - last_sync >= RATE || end % SEGMENT == 0 || (failure.is_some() && !warned) {
                        current.sync_data().map_err(|e| e.to_string())?;
                        let snapshot = ledger.lock()[&index].clone();
                        // Metadata failure must not interrupt audio. The pending marker
                        // remains authoritative until the final checkpoint succeeds.
                        let _ = persist(&folder, source, index, snapshot, false);
                        last_sync = end;
                    }
                    if let Some(code) = failure {
                        if !warned || code == "disconnected" && !disconnected {
                            let _ = app.emit("meeting://lag", serde_json::json!({
                                "sessionId": folder.file_name().unwrap_or_default().to_string_lossy(),
                                "source": source, "code": code
                            }));
                            warned = true;
                            disconnected |= code == "disconnected";
                        }
                    }
                    position += count;
                    if padding > 0 { padding -= count; } else { actual = &actual[count..]; }
                }
                if block.is_none() { break; }
            }
            if let Some(file) = file { file.sync_all().map_err(|e| e.to_string())?; }
            Ok(())
        })();
        if record.is_err() {
            stop.store(true, Ordering::Release);
            let _ = app.emit("meeting://error", serde_json::json!({
                "sessionId": folder.file_name().unwrap_or_default().to_string_lossy(), "source": source, "code": "write"
            }));
        }
        drop(tx);
        let recognition_failed = !matches!(recognition.join(), Ok(Ok(())));
        if recognition_failed && record.is_ok() {
            let _ = app.emit("meeting://lag", serde_json::json!({
                "sessionId": folder.file_name().unwrap_or_default().to_string_lossy(),
                "source": source, "code": "disconnected"
            }));
        }
        {
            for (index, snapshot) in ledger.lock().iter() {
                if folder.join(format!("{source}-{index:06}.pending")).exists() {
                    let _ = persist(&folder, source, *index, snapshot.clone(), false);
                }
            }
        }
        if record.is_err() {
            let _ = fs::write(folder.join(format!("{source}.missing-audio")), "recording error");
        }
        record
    })
}

fn lines(folder: &Path) -> io::Result<Vec<Line>> {
    let mut lines = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("jsonl") { continue; }
        for (index, line) in BufReader::new(File::open(&path)?).split(b'\n').enumerate() {
            if let Ok(mut value) = serde_json::from_slice::<Line>(&line?) {
                if value.id.is_empty() { value.id = format!("{}-{index}", path.file_name().unwrap_or_default().to_string_lossy()); }
                lines.push(value);
            }
        }
    }
    lines.sort_by(|a,b| a.seconds.total_cmp(&b.seconds).then(a.source.cmp(&b.source)).then(a.id.cmp(&b.id)));
    Ok(lines)
}

fn read_dictionary(folder: &Path) -> io::Result<Dictionary> {
    match fs::read(folder.join("dictionary.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Dictionary::default()),
        Err(error) => Err(error),
    }
}

fn audit(folder: &Path) -> io::Result<bool> {
    let mut pending = false;
    if folder.join("sources").is_file() {
        let expected = fs::read_to_string(folder.join("sources"))?;
        for source in expected.split(',') {
            if !matches!(source, "microphone" | "system") { return Err(io::Error::other("Invalid input source")); }
            if !folder.join(format!("{source}-000000.pcm")).is_file() {
                atomic_write(&folder.join(format!("{source}.missing-audio")), b"no samples")?;
            }
        }
    }
    for item in fs::read_dir(folder)? {
        let path = item?.path();
        if !path.extension().is_some_and(|ext| ext == "pcm" || ext == "coverage") { continue; }
        let Some((source, number)) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.split_once('-')) else { continue };
        if !matches!(source, "microphone" | "system") || number.len() != 6 || !number.bytes().all(|b| b.is_ascii_digit()) { continue; }
        if path.extension().is_some_and(|ext| ext == "coverage") {
            if !path.with_extension("pcm").is_file() {
                atomic_write(&folder.join(format!("{source}.missing-audio")), b"missing segment")?;
                return Err(io::Error::other("Recorded audio segment is missing"));
            }
            continue;
        }
        let length = path.metadata()?.len();
        let track = path.with_extension("coverage");
        let journal = path.with_extension("jsonl");
        let mut invalid = false;
        if track.exists() {
            let data = serde_json::from_slice::<Coverage>(&fs::read(&track)?).ok();
            invalid = data.as_ref().is_none_or(|data| {
                data.journal_bytes != Some(journal.metadata().map(|m| m.len()).unwrap_or(0))
                    || !data.repair.is_empty()
                    || data.saved.first().is_none_or(|(a,b)| b.saturating_sub(*a) as u64 != length / 2)
            });
        }
        if journal.exists() {
            for row in BufReader::new(File::open(&journal)?).split(b'\n') {
                if serde_json::from_slice::<Line>(&row?).is_err() { invalid = true; break; }
            }
        }
        if length == 0 || length % 2 != 0 {
            atomic_write(&folder.join(format!("{source}.missing-audio")), b"partial PCM")?;
        }
        if invalid && !path.with_extension("pending").exists() {
            atomic_write(&path.with_extension("pending"), b"journal")?;
        }
        pending |= path.with_extension("pending").exists();
    }
    Ok(pending || has_pending(folder)?)
}

fn repair_pending(app: &AppHandle, folder: &Path, models: &tinyasr::Models) -> io::Result<()> {
    if !audit(folder)? { return check_audio(folder); }
    let id = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let cancel = Arc::new(AtomicBool::new(false));
    let state = app.state::<Meeting>();
    *state.1.lock() = Some((id.clone(), cancel.clone()));
    let _ = app.emit("meeting://repair", serde_json::json!({"id": id, "active": true}));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
        rebuild_segments(app, folder, models, &cancel)
    )).unwrap_or_else(|_| Err(io::Error::other("Meeting repair interrupted")));
    state.1.lock().take();
    let _ = app.emit("meeting://repair", serde_json::json!({"id": id, "active": false}));
    result
}

fn rebuild_segments(app: &AppHandle, folder: &Path, models: &tinyasr::Models, cancel: &AtomicBool) -> io::Result<()> {
    let engine = app.state::<Arc<crate::asr::AsrEngine>>();
    let check = || {
        while engine.is_recording() && !cancel.load(Ordering::Acquire) {
            thread::sleep(std::time::Duration::from_millis(40));
        }
        if cancel.load(Ordering::Acquire) {
        Err(io::Error::new(io::ErrorKind::Interrupted, "Repair paused. Recover this meeting to retry."))
    } else { Ok(()) } };
    let language = fs::read_to_string(folder.join("language"))?;
    if !matches!(language.as_str(), "fa" | "en" | "both") { return Err(io::Error::other("Invalid meeting language")); }
    let dictionary = read_dictionary(folder)?;
    let mut failure = None;
    for entry in fs::read_dir(folder)? {
        check()?;
        let marker = entry?.path();
        if marker.extension().and_then(|ext| ext.to_str()) != Some("pending") { continue; }
        let Some((source, segment)) = marker.file_stem().and_then(|stem| stem.to_str())
            .and_then(|stem| stem.rsplit_once('-')) else { continue };
        if !matches!(source, "microphone" | "system") { continue; }
        let offset = segment.parse::<usize>().ok().and_then(|n| n.checked_mul(SEGMENT))
            .ok_or_else(|| io::Error::other("Invalid segment index"))?;
        if segment.len() != 6 || !segment.bytes().all(|b| b.is_ascii_digit()) { return Err(io::Error::other("Invalid segment")); }
        let result = (|| -> io::Result<()> {
            let pcm_path = marker.with_extension("pcm");
            if !pcm_path.is_file() {
                atomic_write(&folder.join(format!("{source}.missing-audio")), b"missing PCM")?;
            }
            let mut pcm = File::open(pcm_path)?;
            let length = pcm.metadata()?.len() & !1;
            if length == 0 || length > (SEGMENT * 2) as u64 {
                return Err(io::Error::other("The saved audio segment is incomplete."));
            }
            let temp = marker.with_extension("repair");
            let mut journal = File::create(&temp)?;
            let mut session = new_session(models, &language);
            let mut buffer = vec![0u8; RATE * 2];
            // Rebuild the entire five-minute interval, with adjacent context.
            // Only words starting inside this interval belong to this journal.
            let index = offset / SEGMENT;
            let end = offset + length as usize / 2;
            let mut base = offset;
            let context = |number: usize, before: bool| -> io::Result<Vec<f32>> {
                use std::io::{Seek, SeekFrom};
                let path = folder.join(format!("{source}-{number:06}.pcm"));
                if !path.is_file() { return Ok(Vec::new()); }
                let mut adjacent = File::open(path)?;
                let size = adjacent.metadata()?.len() as usize & !1;
                if before && size != SEGMENT * 2 { return Ok(Vec::new()); }
                let mut bytes = vec![0; size.min(RATE * 4)];
                if before { adjacent.seek(SeekFrom::Start((size - bytes.len()) as u64))?; }
                adjacent.read_exact(&mut bytes)?;
                Ok(bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0],b[1]]) as f32 / 32768.0).collect())
            };
            let prefix = if index > 0 { context(index - 1, true)? } else { Vec::new() };
            base -= prefix.len();
            let mut emit = |mut events: Vec<tinyasr::Event>| -> io::Result<()> {
                for event in &mut events {
                    if let tinyasr::Event::Commit(words) = event {
                        words.retain(|w| (offset..end).contains(&(base + (f64::from(w.start) * RATE as f64).round() as usize)));
                    }
                }
                write_lines(&mut journal, source, base, &language, &dictionary, events)?;
                Ok(())
            };
            if !prefix.is_empty() { emit(session.push(&prefix))?; }
            let mut remaining = length as usize;
            while remaining != 0 {
                check()?;
                let size = buffer.len().min(remaining);
                pcm.read_exact(&mut buffer[..size])?;
                let samples: Vec<_> = buffer[..size].chunks_exact(2)
                    .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0).collect();
                emit(session.push(&samples))?;
                remaining -= size;
            }
            if end == offset + SEGMENT {
                let suffix = context(index + 1, false)?;
                if !suffix.is_empty() { emit(session.push(&suffix))?; }
            }
            emit(session.finish())?;
            drop(emit);
            journal.sync_all()?;
            drop(journal);
            let target = marker.with_extension("jsonl");
            if target.exists() {
                let previous = fs::read(&target)?;
                if previous != fs::read(&temp)? {
                    atomic_write(&marker.with_extension(format!("{}.backup", uuid::Uuid::new_v4())), &previous)?;
                }
            }
            check()?;
            fs::rename(&temp, target)?;
            let mut data: Coverage = fs::read(marker.with_extension("coverage")).ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
            if !data.rebuilt { data.live_processed = Some(data.processed.clone()); }
            data.rebuilt = true;
            data.processed = vec![(offset, end)];
            persist(folder, source, index, data, true)?;
            fs::remove_file(&marker)?;
            Ok(())
        })();
        if let Err(error) = result { failure = Some(error); }
    }
    if let Some(error) = failure { return Err(error); }
    check_audio(folder)
}

fn check_audio(folder: &Path) -> io::Result<()> {
    if folder.join("sources").exists() && !["microphone", "system"].iter().any(|source|
        folder.join(format!("{source}-000000.pcm")).metadata().is_ok_and(|m| m.len() >= 2)) {
        return Err(io::Error::other("No audio samples were recorded. Audio cannot be reconstructed."));
    }
    if has_pending(folder)? { return Err(io::Error::other("Unresolved meeting segment")); }
    Ok(())
}

fn finalize(folder: &Path) -> io::Result<()> {
    let text = lines(folder)?.into_iter().map(|line| {
        let label = if line.source == "microphone" { "من / Microphone" } else { "جلسه / Computer" };
        format!("[{:02}:{:02}] {label} — {}\n", line.seconds as u64 / 60, line.seconds as u64 % 60, line.text)
    }).collect::<String>();
    // A user-edited transcript stays the export source. Publish repaired
    // machine text separately when the previous generated copy differs.
    let existing = folder.join("transcript.txt");
    let generated = folder.join("transcript.generated");
    let manual = if existing.is_file() {
        let previous = fs::read(&existing)?;
        previous != text.as_bytes() && (!generated.is_file() || previous != fs::read(&generated)?)
    } else { false };
    if !manual { atomic_write(&existing, text.as_bytes())?; }
    atomic_write(&generated, text.as_bytes())?;
    for source in ["microphone", "system"] {
        let mut paths = fs::read_dir(folder)?.collect::<Result<Vec<_>, _>>()?;
        paths.retain(|p| p.file_name().to_string_lossy().starts_with(source) && p.path().extension().is_some_and(|e| e == "pcm"));
        if paths.is_empty() { continue; }
        paths.sort_by_key(|p| p.file_name());
        let mut length = 0u64;
        let mut parts = Vec::new();
        let indexed = folder.join("sources").is_file();
        for path in &paths {
            let bytes = path.metadata()?.len() & !1;
            let start = if indexed {
                let name = path.file_name();
                let name = name.to_str().ok_or_else(|| io::Error::other("Invalid audio part"))?;
                let index = name.strip_prefix(&format!("{source}-")).and_then(|s| s.strip_suffix(".pcm"))
                    .filter(|s| s.len() == 6).and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| io::Error::other("Invalid audio index"))?;
                index * SEGMENT as u64 * 2
            } else { length };
            if start < length || bytes > SEGMENT as u64 * 2 {
                return Err(io::Error::other("Overlapping or invalid audio part"));
            }
            if start != length {
                atomic_write(&folder.join(format!("{source}.missing-audio")), b"gap in PCM")?;
            }
            parts.push((start - length, bytes));
            length = start + bytes;
        }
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
        for (path, (gap, bytes)) in paths.into_iter().zip(parts) {
            if gap != 0 { io::copy(&mut io::repeat(0).take(gap), &mut wav)?; }
            if io::copy(&mut io::Read::take(File::open(path.path())?, bytes), &mut wav)? != bytes {
                return Err(io::Error::other("Audio changed during finalization"));
            }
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
    pub fn repairing(&self) -> bool { self.1.lock().is_some() }

    pub fn active(&self) -> bool {
        self.0.try_lock().is_none_or(|active| {
            active.as_ref().is_some_and(|running| !running.finished.load(Ordering::Acquire))
        })
    }
}

#[tauri::command]
pub async fn start_meeting(app: AppHandle, source: String, language: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let meeting = app.state::<Meeting>();
        let mut active = meeting.0.lock();
        let engine = app.state::<Arc<crate::asr::AsrEngine>>();
        let capture = app.state::<Arc<super::AudioCapture>>();
        if active.as_ref().is_some_and(|running| running.finished.load(Ordering::Acquire) || running.worker.is_finished()) {
            active.take();
        }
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
        if let Ok(available) = meeting_free_space(app.clone()) {
            if available < (RATE * 2 * (if sources.len() == 2 { 6 } else { 2 }) * 60) as u64 {
                return Err("Not enough disk space to start recording the meeting.".into());
            }
        }
        let profile = profile_lock(&app)?;
        let paused = Arc::new(super::health::MeetingClock::new());
        let gate = paused.clone();
        let id = uuid::Uuid::new_v4().to_string();
        let folder = root(&app)?.join(&id);
        fs::create_dir(&folder).map_err(|e| e.to_string())?;
        atomic_write(&folder.join("sources"), sources.join(",").as_bytes()).map_err(|e| e.to_string())?;
        atomic_write(&folder.join("language"), language.as_bytes()).map_err(|e| e.to_string())?;
        File::create(folder.join("needs-finalize")).and_then(|marker| marker.sync_all()).map_err(|e| e.to_string())?;
        let dictionary = Dictionary::snapshot(&app);
        if dictionary.meetings {
            let snapshot = serde_json::to_vec(&dictionary).map_err(|e| e.to_string())?;
            atomic_write(&folder.join("dictionary.json"), &snapshot).map_err(|e| e.to_string())?;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stop_worker = stop.clone();
        let worker_app = app.clone();
        let session_id = id.clone();
        let finished = Arc::new(AtomicBool::new(false));
        let worker_finished = finished.clone();
        let (ready_tx, ready_rx) = bounded(1);
        let worker = thread::spawn(move || {
            let _profile = profile;
            let capture_failed = Arc::new(AtomicBool::new(false));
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
                    let error_stop = stop_worker.clone();
                    let health = super::health::InputHealth::with_gate(Some(gate.clone()));
                    let failed = health.clone();
                    let single_source = sources.len() == 1;
                    let stream_failed = capture_failed.clone();
                    let stats = Arc::new(super::buffer::AudioBufferStats::new());
                    let stream = open_capture_stream(device, config, tx, stats.clone(), health.clone(), move |_| {
                        failed.fail();
                        stream_failed.store(true, Ordering::Release);
                        if single_source { error_stop.store(true, Ordering::Release); }
                    })?;
                    inputs.push((source, rate, rx, stream, stats, health));
                }
                Ok(inputs)
            };
            let inputs = match setup() {
                Ok(inputs) => inputs,
                Err(error) => { let _ = ready_tx.send(Err(error.clone())); return Err(error); }
            };
            let mut streams = Vec::new();
            let mut workers = Vec::new();
            let mut health_reports = Vec::new();
            for (source, rate, rx, stream, stats, health) in inputs {
                streams.push(stream);
                health_reports.push(super::health::HealthReporter::new(health.clone(), source));
                let (app, folder, models, language, stop) =
                    (worker_app.clone(), folder.clone(), models.clone(), language.clone(), stop_worker.clone());
                workers.push(thread::spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
                        track(app.clone(), folder.clone(), source, rate, rx, models, language, &stop)
                    )).unwrap_or_else(|_| Err("Recording worker failed".into()));
                    let report = |code: &str| {
                        let _ = app.emit("meeting://error", serde_json::json!({
                            "sessionId": folder.file_name().unwrap_or_default().to_string_lossy(), "code": code, "source": source
                        }));
                    };
                    if health.failed() {
                        let _ = fs::write(folder.join(format!("{source}.missing-audio")), "input disconnected");
                    }
                    if stats.dropped_count() > 0 {
                        let _ = fs::write(folder.join(format!("{source}.missing-audio")), stats.dropped_count().to_string());
                        report("lost");
                    }
                    if result.is_err() {
                        let _ = fs::write(folder.join(format!("{source}.missing-audio")), "worker failure");
                        report("write");
                        stop.store(true, Ordering::Release);
                    }
                    result
                }));
            }
            if !stop_worker.load(Ordering::Acquire) { gate.set_paused(false); }
            let _ = ready_tx.send(Ok(()));
            let mut last_check = std::time::Instant::now();
            let mut disk_full = false;
            while !stop_worker.load(Ordering::Acquire) {
                thread::sleep(std::time::Duration::from_millis(20));
                for reporter in &mut health_reports {
                    if gate.paused() { reporter.suspend(&worker_app, &session_id); }
                    else { reporter.poll(&worker_app, &session_id); }
                }
                if last_check.elapsed().as_secs() >= 5 {
                    if let Ok(bytes) = free_space(&folder) {
                        let reserve = wav_reserve(&folder, sources.len());
                        let _ = worker_app.emit("meeting://space", serde_json::json!({
                            "sessionId": session_id, "reserve": reserve
                        }));
                        if bytes < reserve + (RATE * 2 * (if sources.len() == 2 { 6 } else { 2 }) * 30) as u64 {
                            let _ = worker_app.emit("meeting://error", serde_json::json!({"sessionId": session_id, "code": "disk"}));
                            disk_full = true;
                            break;
                        }
                    }
                    last_check = std::time::Instant::now();
                }
            }
            stop_worker.store(true, Ordering::Release);
            gate.set_paused(true);
            drop(streams);
            let _ = worker_app.emit("meeting://finalizing", &session_id);
            let mut result = Ok(());
            for worker in workers {
                match worker.join() {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => result = Err(error),
                    Err(_) => result = Err("Meeting recording worker failed".into()),
                }
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                let repair = repair_pending(&worker_app, &folder, &models);
                if let Err(error) = finalize(&folder) {
                    let _ = worker_app.emit("meeting://error", serde_json::json!({"sessionId": session_id, "code": "finalize"}));
                    return Err(format!("Meeting finalization failed: {error}"));
                }
                if let Err(error) = repair {
                    let _ = worker_app.emit("meeting://error", serde_json::json!({"sessionId": session_id, "code": "repair"}));
                    if result.is_ok() && !disk_full && !capture_failed.load(Ordering::Acquire) { return Err(format!("Incomplete transcript: {error}")); }
                } else {
                    clear_finalize_marker(&folder).map_err(|e| e.to_string())?;
                }
                if disk_full {
                    Err("Meeting recording stopped because disk space is too low.".into())
                } else if capture_failed.load(Ordering::Acquire) {
                    Err("An audio input failed during the meeting. Audio captured so far was preserved.".into())
                } else {
                    result
                }
            })).unwrap_or_else(|_| Err("Finalization interrupted. Recover the meeting to retry.".into()));
            worker_finished.store(true, Ordering::Release);
            let _ = worker_app.emit("meeting://ended", serde_json::json!({
                "sessionId": session_id,
                "error": result.as_ref().err(),
                "folder": folder.join("transcript.txt").is_file().then(|| folder.to_string_lossy()),
            }));
            result
        });
        match ready_rx.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(())) => { *active = Some(Running { id: id.clone(), paused, stop, worker, finished }); Ok(id) }
            Ok(Err(error)) => Err(error),
            Err(_) => { stop.store(true, Ordering::Release); Err("Meeting capture timed out.".into()) }
        }
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn set_meeting_paused(app: AppHandle, id: String, paused: bool) -> Result<(), String> {
    let state = app.state::<Meeting>();
    let active = state.0.try_lock().ok_or("Meeting is busy")?;
    let running = active.as_ref().filter(|r| r.id == id && !r.stop.load(Ordering::Acquire)
        && !r.finished.load(Ordering::Acquire)).ok_or("Meeting is no longer recording")?;
    running.paused.set_paused(paused);
    Ok(())
}

#[tauri::command]
pub async fn stop_meeting(app: AppHandle, id: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Meeting>();
        let mut active = state.0.lock();
        if id.as_ref().is_some_and(|id| active.as_ref().is_none_or(|r| &r.id != id)) {
            return Err("Meeting changed".into());
        }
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
    incomplete: bool,
    audio_incomplete: bool,
}

fn has_pending(folder: &Path) -> io::Result<bool> {
    for entry in fs::read_dir(folder)? {
        if entry?.path().extension().is_some_and(|ext| ext == "pending") { return Ok(true); }
    }
    Ok(false)
}

fn clear_finalize_marker(folder: &Path) -> io::Result<()> {
    match fs::remove_file(folder.join("needs-finalize")) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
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
        let folder = root.join(&id);
        let incomplete = !folder.join("transcript.txt").is_file() || folder.join("needs-finalize").is_file() || has_pending(&folder).unwrap_or(true);
        let audio_incomplete = ["microphone", "system"].iter().any(|source| folder.join(format!("{source}.missing-audio")).is_file());
        MeetingEntry { id, title, incomplete, audio_incomplete }
    }).collect())
}

#[tauri::command]
pub fn open_meetings_folder(app: AppHandle) -> Result<(), String> {
    crate::recordings::open_folder(root(&app)?)
}

#[tauri::command]
pub async fn delete_meetings(app: AppHandle, ids: Vec<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let meeting = app.state::<Meeting>();
        let active = meeting.0.lock();
        if active.as_ref().is_some_and(|running| !running.finished.load(Ordering::Acquire)) { return Err("End the active meeting first.".to_owned()); }
        let _profile = profile_lock(&app)?;
        let root = root(&app)?.canonicalize().map_err(|error| error.to_string())?;
        let ids = ids.iter().map(|id| uuid::Uuid::parse_str(id).map_err(|error| error.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        for id in ids {
            let folder = root.join(id.to_string());
            let actual = match folder.canonicalize() {
                Ok(path) => path,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.to_string()),
            };
            if actual != folder || !folder.join("language").is_file() {
                return Err("This is not a saved VoiceClip meeting.".into());
            }
            fs::remove_dir_all(&folder).map_err(|error| error.to_string())?;
        }
        Ok(())
    }).await.map_err(|error| error.to_string())?
}

fn root_modified(app: &AppHandle, id: &str) -> Option<std::time::SystemTime> {
    fs::metadata(root(app).ok()?.join(id)).ok()?.modified().ok()
}

#[tauri::command]
pub fn read_meeting_lines(app: AppHandle, id: String) -> Result<Vec<Line>, String> {
    let id = uuid::Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    lines(&checked_folder(&app, &id.to_string())?).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn recover_meeting(app: AppHandle, id: String) -> Result<(String, Vec<Line>), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Meeting>();
        let active = state.0.lock();
        if active.as_ref().is_some_and(|running| !running.finished.load(Ordering::Acquire)) { return Err("End the active meeting before recovering another.".into()); }
        let id = uuid::Uuid::parse_str(&id).map_err(|e| e.to_string())?;
        let _profile = profile_lock(&app)?;
        let folder = checked_folder(&app, &id.to_string())?;
        let pending = audit(&folder).map_err(|e| e.to_string())?;
        if pending {
            atomic_write(&folder.join("needs-finalize"), b"repair").map_err(|e| e.to_string())?;
            let models = app.state::<Arc<crate::asr::AsrEngine>>().ensure_models_loaded()?;
            repair_pending(&app, &folder, &models).map_err(|e| format!("The transcript remains incomplete. {e}"))?;
        }
        check_audio(&folder).map_err(|e| e.to_string())?;
        if folder.join("needs-finalize").exists() || !folder.join("transcript.txt").is_file() {
            finalize(&folder).map_err(|e| e.to_string())?;
            clear_finalize_marker(&folder).map_err(|e| e.to_string())?;
        }
        let text = lines(&folder).map_err(|e| e.to_string())?;
        Ok((folder.to_string_lossy().into_owned(), text))
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn repair_interrupted_meetings(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<Meeting>();
        let Some(active) = state.0.try_lock() else { return Ok(()); };
        let engine = app.state::<Arc<crate::asr::AsrEngine>>();
        let file_job = app.state::<Arc<crate::commands::offline_audio_file::OfflineJob>>();
        if active.is_some() || engine.is_recording() || file_job.running.load(Ordering::Acquire) { return Ok(()); }
        let _profile = profile_lock(&app)?;
        let entries = list_meetings(app.clone())?;
        if !entries.iter().any(|entry| entry.incomplete) { return Ok(()); }
        let models = engine.ensure_models_loaded()?;
        let mut failed = 0;
        for entry in entries.into_iter().filter(|entry| entry.incomplete) {
            let Ok(folder) = checked_folder(&app, &entry.id) else { failed += 1; continue; };
            if repair_pending(&app, &folder, &models).and_then(|()| finalize(&folder))
                .and_then(|()| clear_finalize_marker(&folder)).is_err() { failed += 1; }
        }
        if failed > 0 { Err(format!("{failed} meeting transcript(s) remain incomplete. Use Recover to try again.")) } else { Ok(()) }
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
        if active.as_ref().is_some_and(|running| !running.finished.load(Ordering::Acquire)) { return Err("End the active meeting before saving.".into()); }
        let id = uuid::Uuid::parse_str(&id).map_err(|e| e.to_string())?;
        let _profile = profile_lock(&app)?;
        let folder = checked_folder(&app, &id.to_string())?;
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
