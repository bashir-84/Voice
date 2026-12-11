import { findReviewSuggestions } from './review';
import { AudioLines, Clock3, Copy, FileAudio, Mic, Music2, Play, Plus, MonitorSpeaker, Pencil, Settings, Square, Trash2, Upload, X } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getVersion } from '@tauri-apps/api/app';
import './desktop.css';
import { listen, emit } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open } from '@tauri-apps/plugin-dialog';
import { OnlinePanel } from './OnlinePanel';
import { AppUpdates } from './AppUpdates';
import { useLanguage } from '../i18n/LanguageContext';
import { wordsToPlainString } from '../utils/exportFormats';
import { normalizePersianLetters } from '../utils/persianTypography';
import { filterUncommittedWords, mergeCommittedWords } from '../utils/wordDeduplication';
import { CommitEventPayload, PartialEventPayload, WordItem, RecognitionSettings, QuickDictationSettings, ModelInfo, AudioDeviceInfo } from '../types/asr';

type AudioQueueStatus = 'pending' | 'queued' | 'processing' | 'done' | 'failed' | 'cancelled';
type AudioQueueRow = { id: string; file: File; status: AudioQueueStatus; selected: boolean; message?: string };

type AudioTranscript = { id: string; name: string; text: string; updatedAt: number };
const transcriptHistoryKey = 'voiceclip.audio-transcripts.v1';

function loadAudioTranscripts(): AudioTranscript[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(transcriptHistoryKey) ?? '[]');
    return Array.isArray(saved) ? saved.filter(row =>
      row && typeof row.id === 'string' && typeof row.name === 'string' &&
      typeof row.text === 'string' && typeof row.updatedAt === 'number') : [];
  } catch {
    return [];
  }
}

const audioFileTypes = '.mp3,.m4a,.aac,.wav,.flac,.ogg,.opus,.webm,.mp4';
type AudioFileLimits = { maxMib: number; maxMinutes: number };
const defaultAudioFileLimits: AudioFileLimits = { maxMib: 64, maxMinutes: 5 };

type MeetingEntry = { id: string; title: string | null };
type MeetingLine = { source: string; seconds: number; text: string };

type Phase = 'idle' | 'recording' | 'processing' | 'result';
type Result = { sessionId: string; text: string; pasted: boolean; error: string | null };
const overlay = new URLSearchParams(location.search).get('window') === 'quick-dictation';
if (overlay) document.documentElement.classList.add('dictation-preview');

export function VoiceClip() {
  const { setLanguage, t, dir } = useLanguage();
  const [view, setView] = useState<'editor' | 'file' | 'settings' | 'history' | 'screen'>('editor');
  const [updateAvailable, setUpdateAvailable] = useState(false);
  const savedSelection = useRef({ start: 0, end: 0, scroll: 0 });
  const [phase, setPhase] = useState<Phase>('idle');
  const [text, setText] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const [model, setModel] = useState<ModelInfo | null>(null);
  const [installedModels, setInstalledModels] = useState<string[]>([]);
  useEffect(() => {
    if (view === 'settings') {
      void invoke<string[]>('installed_asr_models').then(setInstalledModels).catch(e => setError(String(e)));
    }
  }, [view]);
  const [rec, setRec] = useState<RecognitionSettings | null>(null);
  const [quick, setQuick] = useState<QuickDictationSettings | null>(null);
  const [shortcut, setShortcut] = useState('');
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [meetingActive, setMeetingActive] = useState(false);
  const [meetingLines, setMeetingLines] = useState<MeetingLine[]>([]);
  const [meetingFolder, setMeetingFolder] = useState('');
  const [meetingIds, setMeetingIds] = useState<MeetingEntry[]>([]);
  const [meetingLanguage, setMeetingLanguage] = useState('fa');
  const [meetingId, setMeetingId] = useState('');
  const [meetingName, setMeetingName] = useState('');
  const [meetingDestination, setMeetingDestination] = useState('');
  const [meetingSaved, setMeetingSaved] = useState('');
  const [audioSource, setAudioSource] = useState('microphone');
  const [meetingSource, setMeetingSource] = useState('microphone');
  const [device, setDevice] = useState('');
  const [meter, setMeter] = useState(0);
  const [review, setReview] = useState(false);
  const sizeInput = useRef<HTMLInputElement>(null);
  const [limits, setLimits] = useState(defaultAudioFileLimits);
  const [limitsDraft, setLimitsDraft] = useState(defaultAudioFileLimits);
  const [limitsReady, setLimitsReady] = useState(false);
  const filePicker = useRef<HTMLInputElement>(null);
  const fileJob = useRef<{ id: string; submitted: boolean; cancelled: boolean } | null>(null);
  const [fileCancelling, setFileCancelling] = useState(false);
  const [fileStatus, setFileStatus] = useState('');
  const [audioQueue, setAudioQueue] = useState<AudioQueueRow[]>([]);
  const [fileBusy, setFileBusy] = useState(false);
  const [fileProgress, setFileProgress] = useState<number | null>(null);
  const [fileHistory, setFileHistory] = useState(() => overlay ? [] : loadAudioTranscripts());
  const fileHistoryRef = useRef(fileHistory);
  const [fileDraft, setFileDraft] = useState<AudioTranscript | null>(null);
  const [exportFormat, setExportFormat] = useState('txt');
  const [version, setVersion] = useState('');
  useEffect(() => { void getVersion().then(setVersion).catch(() => {}); }, []);
  const [fileError, setFileError] = useState('');
  const [beforeCorrection, setBeforeCorrection] = useState<string | null>(null);
  const translator = useRef(t);
  translator.current = t;
  const session = useRef<string | null>(null);
  const usesNativePreview = useRef(false);
  const legacyCommitted = useRef<WordItem[]>([]);
  const defaultSpeechLanguage = useRef<'fa' | 'en'>('fa');
  const [speechLanguageLocked, setSpeechLanguageLocked] = useState(false);
  const [preferredSpeechLanguage, setPreferredSpeechLanguage] = useState<'fa' | 'en'>('fa');
  const area = useRef<HTMLTextAreaElement>(null);
  const preview = useRef<HTMLElement>(null);
  const captionMeasure = useRef<HTMLSpanElement>(null);
  const [captionWidth, setCaptionWidth] = useState(248);
  const textRef = useRef(text);
  textRef.current = text;
  const insertion = useRef({ before: '', after: '' });
  const combine = (fragment: string) => insertion.current.before + fragment + insertion.current.after;

  async function refresh() {
    const [r, q, m] = await Promise.all([
      invoke<RecognitionSettings>('get_recognition_settings'),
      invoke<QuickDictationSettings>('get_quick_dictation_settings'),
      invoke<ModelInfo>('get_model_status'),
    ]);
    defaultSpeechLanguage.current = r.languageMode === 'en' ? 'en' : 'fa';
    setRec(r); setQuick(q); setShortcut(q.shortcut); setModel(m);
    setLanguage(r.languageMode === 'en' ? 'en' : 'fa');
  }

  useEffect(() => {
    let disposed = false;
    const cleanups: (() => void)[] = [];
    async function add<T,>(name: string, handler: (payload: T) => void) {
      const unlisten = await listen<T>(name, event => { if (!disposed) handler(event.payload); });
      if (disposed) unlisten(); else cleanups.push(unlisten);
    }
    const displayTranscript = (transcript: string) => setText(overlay ? transcript : combine(transcript));
    const displayLegacyWords = (words: WordItem[]) => {
      const transcript = wordsToPlainString(words);
      displayTranscript(defaultSpeechLanguage.current === 'fa' ? normalizePersianLetters(transcript) : transcript);
    };
    (async () => {
      if (!overlay) {
        await add<MeetingLine>('meeting://line', line => {
          setMeetingLines(current => [...current, line].sort((a, b) => a.seconds - b.seconds));
        });
        await add<string>('meeting://error', setError);
      }
      await add<string>('quick-dictation://started', id => {
        session.current = id;
        usesNativePreview.current = false;
        legacyCommitted.current = [];
        setBeforeCorrection(null);
        setSpeechLanguageLocked(false);
        setPreferredSpeechLanguage(defaultSpeechLanguage.current);
        if (!overlay) {
          const input = area.current;
          const current = textRef.current;
          const start = input?.selectionStart ?? current.length;
          const end = input?.selectionEnd ?? current.length;
          insertion.current = { before: current.slice(0, start), after: current.slice(end) };
        } else setText('');
        setError(''); setNotice(''); setPhase('recording');
        void refresh().catch(e => setError(String(e)));
      });
      // Vite can refresh this UI while an older development executable is still running.
      await add<PartialEventPayload>('asr://partial', data => {
        if (data.sessionId !== session.current || usesNativePreview.current) return;
        const open = filterUncommittedWords(data.open, legacyCommitted.current);
        const tail = filterUncommittedWords(data.tail, legacyCommitted.current, open);
        displayLegacyWords([...legacyCommitted.current, ...open, ...tail]);
      });
      await add<CommitEventPayload>('asr://commit', data => {
        if (data.sessionId !== session.current || usesNativePreview.current) return;
        legacyCommitted.current = mergeCommittedWords(legacyCommitted.current, data.words);
        displayLegacyWords(legacyCommitted.current);
      });
      await add<{ sessionId: string; text: string; preferredLanguage: 'fa' | 'en'; languageLocked?: boolean }>('voiceclip://dictation-preview', data => {
        if (data.sessionId !== session.current) return;
        usesNativePreview.current = true;
        setPreferredSpeechLanguage(data.preferredLanguage);
        setSpeechLanguageLocked(data.languageLocked === true);
        displayTranscript(data.text);
      });
      await add<{sessionId?: string; status: string; message?: string}>('asr://status', data => {
        if (data.sessionId !== session.current) return;
        if (data.status === 'processing') setPhase('processing');
        if (data.status === 'error') { setError(data.message || 'ASR error'); setPhase('idle'); }
      });
      await add<Result>('voiceclip://result', result => {
        if (result.sessionId !== session.current) return;
        setText(overlay ? result.text : combine(result.text)); setPhase('result'); setError(result.error || '');
        setNotice(result.error ? '' : result.text.trim() ? (result.pasted ? translator.current('vcPasted') : translator.current('vcResult')) : translator.current('vcEmpty'));
      });
      await add<string>('quick-dictation://error', message => { setError(message); setBusy(false); setPhase('idle'); });
      await add('quick-dictation://dismissed', () => { setPhase('idle'); setMeter(0); session.current = null; });
      await add<{rms: number}>('audio://level', level => setMeter(Math.min(1, level.rms * 20)));
      await add<number>('voiceclip://audio-file-progress', progress => {
        if (fileJob.current?.submitted && !fileJob.current.cancelled) setFileProgress(progress);
      });
      if (!overlay) await add('voiceclip://audio-file-started', () => {
        if (fileJob.current?.cancelled) requestNativeFileCancel();
      });
      await add('voiceclip://settings', () => { void refresh().catch(e => setError(String(e))); });
      if (disposed) return;
      await invoke('ui_ready');
      await refresh();
      if (!overlay) {
        void invoke<string>('get_audio_source').then(value => { if (!disposed) setAudioSource(value); }).catch(error => { if (!disposed) setError(String(error)); });
        const inputs = await invoke<AudioDeviceInfo[]>('list_input_devices');
        if (!disposed) setDevices(inputs);
        void invoke<AudioFileLimits>('get_audio_file_limits').then(saved => {
          if (!disposed) { setLimits(saved); setLimitsDraft(saved); setLimitsReady(true); }
        }).catch(error => { if (!disposed) setFileError(String(error)); });
      }
      if (!disposed) setReady(true);
    })().catch(e => { if (!disposed) setError(String(e)); });
    return () => { disposed = true; cleanups.forEach(fn => fn()); };
  }, []);

  function navigate(next: typeof view) {
    if (next === 'screen') {
      void invoke<MeetingEntry[]>('list_meetings').then(setMeetingIds).catch(error => setError(String(error)));
    }
    if (view === 'editor' && area.current) {
      savedSelection.current = { start: area.current.selectionStart, end: area.current.selectionEnd, scroll: area.current.scrollTop };
    }
    setView(next);
    if (next === 'editor') requestAnimationFrame(() => {
      const input = area.current;
      if (input) {
        input.focus();
        input.setSelectionRange(savedSelection.current.start, savedSelection.current.end);
        input.scrollTop = savedSelection.current.scroll;
      }
    });
  }
  useEffect(() => {
    if (view === 'editor' || overlay) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        if (view === 'file' && fileJob.current) cancelAudioFile();
        else navigate('editor');
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [view, dir]);
  const recording = phase === 'recording' || phase === 'processing';
  async function run(task: () => Promise<unknown>) {
    setBusy(true); setError(''); setNotice('');
    try { await task(); } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  async function saveLanguage(value: RecognitionSettings['languageMode']) {
    if (!rec) return;
    await run(async () => {
      const updated = await invoke<RecognitionSettings>('update_recognition_settings', { settings: { ...rec, languageMode: value } });
      setRec(updated); defaultSpeechLanguage.current = value === 'en' ? 'en' : 'fa'; setLanguage(value === 'en' ? 'en' : 'fa');
      await emit('voiceclip://settings');
    });
  }
  async function importModels() {
    const asr = await open({ title: t('vcModelPick'), multiple: false, filters: [{name: 'TinyASR', extensions: ['tzf', 'gz']}] });
    if (typeof asr !== 'string') return;
    const vad = await open({ title: t('vcVadPick'), multiple: false, filters: [{name: 'Silero VAD', extensions: ['onnx', 'gz']}] });
    if (typeof vad !== 'string') return;
    await invoke('import_model_files', { asrPath: asr, vadPath: vad });
    await invoke('load_asr_models', { threads: rec?.threads || 4 });
    await emit('voiceclip://settings');
  }
  function storeFileDraft(draft: AudioTranscript, activate = true) {
    setFileDraft(current => activate ? draft : current ?? draft);
    const next = [draft, ...fileHistoryRef.current.filter(row => row.id !== draft.id)];
    fileHistoryRef.current = next;
    setFileHistory(next);
    try {
      localStorage.setItem(transcriptHistoryKey, JSON.stringify(next));
      setFileError('');
    } catch {
      setFileError(dir === 'rtl' ? 'ذخیره در تاریخچه ممکن نشد. متن را در فایل ذخیره کنید.' : 'Could not save to history. Export the text to keep a copy.');
    }
  }

  function requestNativeFileCancel() {
    void invoke('cancel_offline_audio_file').catch(error => setFileError(String(error)));
  }

  function cancelAudioFile() {
    const job = fileJob.current;
    if (!job || job.cancelled) return;
    job.cancelled = true;
    if (job.submitted) {
      setFileCancelling(true);
      requestNativeFileCancel();
    } else {
      fileJob.current = null;
      setFileBusy(false);
      updateAudioRow(job.id, 'cancelled');
    }
  }

  async function exportFileTranscript() {
    if (!fileDraft) return;
    try {
      const saved = await invoke<boolean>('export_audio_transcript', {
        name: fileDraft.name, text: fileDraft.text, format: exportFormat,
      });
      if (saved) setFileStatus(dir === 'rtl' ? 'فایل ذخیره شد.' : 'File saved.');
    } catch (error) {
      setFileError(String(error));
    }
  }

  function enqueueAudioFiles(files: FileList) {
    const rows = Array.from(files, (file): AudioQueueRow => ({
      id: crypto.randomUUID(), file, status: 'pending', selected: false,
    }));
    setAudioQueue(current => [...current, ...rows]);
  }

  function updateAudioRow(id: string, status: AudioQueueStatus, message?: string) {
    setAudioQueue(current => current.map(row => row.id === id ? { ...row, status, message } : row));
  }

  function scheduleAudioRows(ids: string[]) {
    const targets = new Set(ids);
    setAudioQueue(current => current.map(row => targets.has(row.id) &&
      (row.status === 'pending' || row.status === 'failed' || row.status === 'cancelled')
      ? { ...row, status: 'queued', message: undefined } : row));
  }

  function removeAudioRows(ids: string[]) {
    const targets = new Set(ids);
    if (fileJob.current && targets.has(fileJob.current.id)) cancelAudioFile();
    setAudioQueue(current => current.filter(row => !targets.has(row.id)));
  }

  async function transcribeAudioFile(row: AudioQueueRow) {
    if (fileJob.current) return;
    const { file, id } = row;
    if (file.size > limits.maxMib * 1024 * 1024) {
      updateAudioRow(id, 'failed', dir === 'rtl' ? `حجم فایل باید حداکثر ${limits.maxMib} مگابایت باشد.` : `Choose an audio file up to ${limits.maxMib} MiB.`);
      return;
    }
    const job = { id, submitted: false, cancelled: false };
    fileJob.current = job;
    updateAudioRow(id, 'processing');
    setFileBusy(true); setFileProgress(null);
    try {
      const bytes = await file.arrayBuffer();
      if (job.cancelled) return;
      let audio: AudioBuffer;
      try {
        audio = await new OfflineAudioContext(1, 1, 16000).decodeAudioData(bytes);
      } catch {
        throw new Error(dir === 'rtl'
          ? 'خواندن فایل ممکن نشد. فایل ممکن است خراب باشد یا کدک آن پشتیبانی نشود.'
          : 'Could not decode this audio file. It may be damaged or use an unsupported codec.');
      }
      if (job.cancelled) return;
      if (audio.length > 16000 * 60 * limits.maxMinutes) throw new Error(dir === 'rtl' ? `حداکثر مدت فایل ${limits.maxMinutes} دقیقه است.` : `The audio limit is ${limits.maxMinutes} minutes.`);
      const channels = Array.from({length: audio.numberOfChannels}, (_, index) => audio.getChannelData(index));
      const request = new DataView(new ArrayBuffer(1 + audio.length * 2));
      request.setUint8(0, rec?.languageMode === 'en' ? 1 : 0);
      for (let frame = 0; frame < audio.length; frame++) {
        let sample = 0;
        for (const channel of channels) sample += channel[frame];
        request.setInt16(1 + frame * 2, Math.round(Math.max(-1, Math.min(1, sample / channels.length)) * 32767), true);
      }
      job.submitted = true;
      const result = await invoke<string>('transcribe_offline_audio_file', request.buffer);
      if (job.cancelled) return;
      if (result.trim()) {
        storeFileDraft({ id, name: file.name, text: result, updatedAt: Date.now() }, false);
        updateAudioRow(id, 'done');
      } else {
        updateAudioRow(id, 'failed', translator.current('vcEmpty'));
      }
    } catch (error) {
      if (!job.cancelled) updateAudioRow(id, 'failed', String(error));
    } finally {
      if (fileJob.current === job) {
        fileJob.current = null;
        setFileBusy(false);
        setFileCancelling(false);
        if (job.cancelled) updateAudioRow(id, 'cancelled');
      }
    }
  }
  const canRunAudio = !overlay && ready && limitsReady && !meetingActive && !recording && !busy && !!model?.isInstalled;
  useEffect(() => {
    if (!canRunAudio || fileBusy) return;
    const next = audioQueue.find(row => row.status === 'queued');
    if (next) void transcribeAudioFile(next);
  }, [audioQueue, canRunAudio, fileBusy]);

  const corrections = review && !recording ? findReviewSuggestions(text) : [];
  const clearLabel = dir === 'rtl' ? '\u067e\u0627\u06a9\u200c\u06a9\u0631\u062f\u0646 \u0645\u062a\u0646' : 'Clear text';
  const action = () => run(() => invoke(phase === 'recording' ? 'stop_quick_dictation_session' : 'start_quick_dictation_session'));
  const cancel = () => run(() => invoke(recording ? 'cancel_quick_dictation_session' : 'dismiss_quick_dictation'));
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && overlay) { event.preventDefault(); void cancel(); }
    };
    window.addEventListener('keydown', key); return () => window.removeEventListener('keydown', key);
  }, [recording]);

  const caption = overlay ? text.trim() || error || (phase === 'result' ? notice || t('vcEmpty') : '') : '';
  useEffect(() => {
    if (!overlay || !captionMeasure.current) return;
    const measure = () => {
      if (!captionMeasure.current) return;
      const availableWidth = Math.floor(screen.availWidth * 0.4) - 42;
      setCaptionWidth(Math.min(availableWidth, Math.max(248, Math.ceil(captionMeasure.current.getBoundingClientRect().width) + 32)));
    };
    measure();
    void document.fonts.ready.then(measure);
  }, [caption]);

  useEffect(() => {
    if (!overlay || !preview.current) return;
    const panel = preview.current;
    const resize = () => {
      void invoke('resize_dictation_preview', { width: captionWidth + 42, height: panel.offsetHeight + 10 })
        .catch(error => console.error(error));
    };
    const observer = new ResizeObserver(resize);
    observer.observe(panel);
    resize();
    return () => observer.disconnect();
  }, [captionWidth, phase]);

  if (overlay) {
    return <div className="capsule-frame" dir={dir}>
      <main key={phase === 'idle' ? 'idle' : 'active'} ref={preview}
      className="dictation-capsule" dir={dir} style={{ width: captionWidth }}>
      <div className="capsule-controls">
        <button className="preview-close" title={t('vcClose')} aria-label={t('vcClose')}
          disabled={busy || phase === 'processing'} onClick={() => void cancel()}><X size={17} /></button>
        <button className="preview-wave" title="VoiceClip" onClick={() => void invoke('open_in_studio')} aria-label="VoiceClip">
          {[7, 13, 21, 29, 19, 12, 7].map((height, i) =>
            <span key={i} style={{height: 4 + height * (phase === 'recording' ? Math.max(0.12, meter) : 0)}} />)}
        </button>
        <button className="preview-stop" title={t('vcStop')} aria-label={t('vcStop')}
          disabled={busy || phase !== 'recording'} onClick={() => void action()}><Square size={14} fill="currentColor" /></button>
      </div>
      <span ref={captionMeasure} className="capsule-measure" aria-hidden="true">{caption}</span>
      {caption && <button className="capsule-caption" dir="auto" onClick={() => void invoke('open_in_studio')}
        title={dir === 'rtl' ? 'نمایش متن کامل در VoiceClip' : 'Open full text in VoiceClip'}>{caption}</button>}
      </main>
      <span className="capsule-language" dir="ltr" role="status" aria-label={
        dir === 'rtl'
          ? ((speechLanguageLocked ? 'زبان قطعی دیکته، ' : 'زبان ترجیحی دیکته، ') + (preferredSpeechLanguage === 'en' ? 'انگلیسی' : 'فارسی'))
          : ((speechLanguageLocked ? 'Locked speech language, ' : 'Preferred speech language, ') + (preferredSpeechLanguage === 'en' ? 'English' : 'Persian'))
      }>{preferredSpeechLanguage.toUpperCase()}</span>
    </div>;
  }

  const rtl = dir === 'rtl';
  const runnableRows = audioQueue.filter(row => ['pending', 'failed', 'cancelled'].includes(row.status));
  const selectedRows = audioQueue.filter(row => row.selected);
  const allSelected = audioQueue.length > 0 && selectedRows.length === audioQueue.length;
  const audioStatuses: Record<AudioQueueStatus, string> = rtl
    ? { pending: 'آمادهٔ تبدیل', queued: 'در صف', processing: 'در حال تبدیل…', done: 'تبدیل شد', failed: 'ناموفق', cancelled: 'لغو شد' }
    : { pending: 'Ready to convert', queued: 'Queued', processing: 'Transcribing…', done: 'Completed', failed: 'Failed', cancelled: 'Cancelled' };
  return <main className="shell voiceclip-desktop" dir={dir} data-view={view}>
    <header data-tauri-drag-region>
      <div className="brand" data-tauri-drag-region><span className="brand-icon"><span>V</span></span><strong>VoiceClip</strong><small>OFFLINE</small></div>
      <div className="window-actions">
        {!overlay && <button title={t('vcMinimize')} onClick={() => void run(() => getCurrentWindow().minimize())}>−</button>}
        <button title={t('vcClose')} onClick={() => void run(() => overlay ? invoke(recording ? 'cancel_quick_dictation_session' : 'dismiss_quick_dictation') : getCurrentWindow().hide())}>×</button>
      </div>
    </header>
    <section className="content main-content">
      <div className="main-navigation">
      <nav className="main-nav" aria-label="VoiceClip">
        <button onClick={() => navigate('editor')} aria-current={view === 'editor' ? 'page' : undefined}><Pencil size={16}/>{dir === 'rtl' ? 'متن' : 'Text'}</button>
        <button onClick={() => navigate('file')} aria-current={view === 'file' ? 'page' : undefined}><AudioLines size={16}/>{dir === 'rtl' ? 'فایل صوتی' : 'Audio file'}</button>
        <button onClick={() => navigate('screen')} aria-current={view === 'screen' ? 'page' : undefined}>
          <MonitorSpeaker size={16} aria-hidden="true"/>{dir === 'rtl' ? 'جلسه' : 'Meeting'}
        </button>
        <button onClick={() => navigate('history')} aria-current={view === 'history' ? 'page' : undefined}><Clock3 size={16}/>{dir === 'rtl' ? 'تاریخچه' : 'History'}</button>
      </nav>
      <button className="main-settings" onClick={() => navigate('settings')} title={t('vcSettings')}
        aria-label={t('vcSettings')} aria-current={view === 'settings' ? 'page' : undefined}>
        <Settings size={18} aria-hidden="true"/>
        {updateAvailable && <span className="settings-update-dot" title={dir === 'rtl' ? 'به‌روزرسانی موجود است' : 'Update available'}>●</span>}
      </button>
      </div>
      {view === 'screen' && <section className="settings meeting-view" aria-label={dir === 'rtl' ? 'صدای صفحه' : 'Screen audio'}>
      <div className="meeting-heading">
        <h1>{dir === 'rtl' ? 'جلسه و صدای صفحه' : 'Meeting and screen audio'}</h1>
        <span className={meetingActive ? 'status live' : 'status'} role="status"><i />{meetingActive ? (dir === 'rtl' ? 'جلسه فعال است' : 'Meeting in progress') : meetingFolder ? (dir === 'rtl' ? 'جلسه آمادهٔ ذخیره است' : 'Meeting ready to save') : (dir === 'rtl' ? 'آمادهٔ شروع جلسه' : 'Ready to start')}</span>
      </div>
      <div className="meeting-layout">
      <div className="meeting-card">
      <label className="audio-source">
        {dir === 'rtl' ? 'منبع صدا' : 'Audio source'}
        <select value={meetingSource} disabled={!ready || recording || busy || meetingActive} onChange={event => setMeetingSource(event.target.value)}>
          <option value="microphone">{dir === 'rtl' ? 'میکروفون' : 'Microphone'}</option>
          <option value="system">{dir === 'rtl' ? 'صدای کامپیوتر' : 'Computer audio'}</option>
          <option value="mixed">{dir === 'rtl' ? 'کامپیوتر + میکروفون' : 'Computer + microphone'}</option>
        </select>
      </label>
        <div className="actions meeting-controls">
          <select aria-label={dir === 'rtl' ? 'زبان جلسه' : 'Meeting language'}
            value={meetingLanguage} disabled={busy || meetingActive} onChange={event => setMeetingLanguage(event.target.value)}>
            <option value="fa">فارسی</option>
            <option value="en">English</option>
            <option value="both">{dir === 'rtl' ? 'فارسی و انگلیسی' : 'Persian and English'}</option>
          </select>
          <button className="primary record-action" disabled={!ready || busy || recording || fileBusy || !model?.isInstalled}
            onClick={() => void run(async () => {
              if (meetingActive) {
                try { setMeetingFolder(await invoke<string>('stop_meeting')); }
                finally { setMeetingActive(false); }
                setMeetingIds(await invoke<MeetingEntry[]>('list_meetings'));
              } else {
                setMeetingLines([]);
                setMeetingFolder('');
                setMeetingId('');
                setMeetingName('');
                setMeetingSaved('');
                setMeetingId(await invoke<string>('start_meeting', { source: meetingSource, language: meetingLanguage }));
                setMeetingActive(true);
              }
            })}>
            {meetingActive ? <Square size={16}/> : <Mic size={16}/>}
            {meetingActive ? (dir === 'rtl' ? 'پایان جلسه' : 'End meeting') : (dir === 'rtl' ? 'شروع جلسه' : 'Start meeting')}
          </button>
        </div>
        <div className="meeting-transcript" aria-label={dir === 'rtl' ? 'متن جلسه' : 'Meeting transcript'}>
          {meetingLines.map((line, index) => <p key={index}>
            <small dir="ltr">{Math.floor(line.seconds / 60)}:{String(Math.floor(line.seconds % 60)).padStart(2, '0')}</small>{' '}
            <strong>{line.source === 'microphone' ? (dir === 'rtl' ? 'من' : 'Me') : (dir === 'rtl' ? 'صدای جلسه' : 'Computer audio')}</strong>{' '}
            <span dir="auto">{line.text}</span>
          </p>)}
        </div>
        </div>
        <aside className="meeting-card meeting-sidebar">
        <h2>{dir === 'rtl' ? 'ذخیره و بازیابی' : 'Save and recover'}</h2>
        {!meetingActive && meetingId && meetingFolder && <form className="meeting-save" onSubmit={event => {
          event.preventDefault();
          void run(async () => {
            const output = await invoke<string>('save_meeting', {
              id: meetingId, name: meetingName.trim(), destination: meetingDestination,
            });
            setMeetingSaved(output);
            setMeetingIds(await invoke<MeetingEntry[]>('list_meetings'));
          });
        }}>
          <label>{dir === 'rtl' ? 'نام جلسه' : 'Meeting name'}
            <input value={meetingName} onChange={event => setMeetingName(event.target.value)} dir="auto" maxLength={100} required />
          </label>
          <label>{dir === 'rtl' ? 'محل ذخیره' : 'Save location'}
            <div className="meeting-location">
              <input value={meetingDestination} dir="ltr" readOnly placeholder={dir === 'rtl' ? 'انتخاب پوشه' : 'Choose a folder'} />
              <button type="button" disabled={busy} onClick={() => void run(async () => {
                const folder = await open({ directory: true, multiple: false });
                if (typeof folder === 'string') setMeetingDestination(folder);
              })}>Browse…</button>
            </div>
          </label>
          <button type="submit" disabled={busy || !meetingName.trim() || !meetingDestination}>
            {dir === 'rtl' ? 'ذخیرهٔ متن و صدا' : 'Save transcript and audio'}
          </button>
          {meetingSaved && <p role="status" className="hint" dir="auto">{dir === 'rtl' ? 'ذخیره شد' : 'Saved'} · <bdi>{meetingSaved}</bdi></p>}
        </form>}
        {!meetingActive && meetingIds.length > 0 && <label>
          {dir === 'rtl' ? 'باز کردن یا بازیابی جلسه' : 'Open or recover meeting'}
          <select disabled={busy} value="" onChange={event => {
            const id = event.target.value;
            if (!id) return;
            void run(async () => {
              const [folder, lines] = await invoke<[string, MeetingLine[]]>('recover_meeting', { id });
              setMeetingFolder(folder);
              setMeetingLines(lines);
              setMeetingId(id);
              setMeetingName(meetingIds.find(entry => entry.id === id)?.title ?? '');
              setMeetingSaved('');
            });
          }}>
            <option value="">—</option>
            {meetingIds.map(({ id, title }, index) => <option key={id} value={id}>{title || (index + 1) + " · " + id.slice(0, 8)}</option>)}
          </select>
        </label>}
        {!meetingActive && !meetingIds.length && !meetingFolder && <p className="hint">{dir === 'rtl' ? 'جلسه‌ای برای بازیابی وجود ندارد.' : 'No meetings to recover.'}</p>}
        </aside>
        </div>
        {error && <p className="error" role="alert">{error}</p>}
      </section>}
      <div className="editor-view" hidden={view !== 'editor'}>
      <div className="editor-heading">
        <h1>{dir === 'rtl' ? 'ویرایشگر متن' : 'Text editor'}</h1>
        <div className="languages" aria-label={t('vcLanguage')}>
          <button disabled={recording || busy || !ready} aria-pressed={rec?.languageMode === 'fa'} onClick={() => void saveLanguage('fa')}>فارسی</button>
          <button disabled={recording || busy || !ready} aria-pressed={rec?.languageMode === 'en'} onClick={() => void saveLanguage('en')}>English</button>
          <button disabled={recording || busy || !ready} aria-pressed={rec?.languageMode === 'fa,en'} onClick={() => void saveLanguage('fa,en')}>{dir === 'rtl' ? 'هر دو' : 'Both'}</button>
        </div>
      </div>
      <span className={recording ? 'status live' : 'status'}><i />{phase === 'recording' ? t('vcRecording') : phase === 'processing' ? t('vcProcessing') : t('vcReady')}</span>
      <div className="editor-toolbar">
        <span>{dir === 'rtl' ? 'ویرایش متن' : 'Text editor'}</span>
        <div className="editor-tools">
          <label className="editor-source" title={dir === 'rtl' ? 'منبع صدای متن' : 'Dictation audio source'}>
            <Mic size={16} aria-hidden="true" />
            <select aria-label={dir === 'rtl' ? 'منبع صدای متن' : 'Dictation audio source'} value={audioSource}
              disabled={!ready || recording || busy || meetingActive} onChange={event => {
                const source = event.target.value;
                void run(async () => {
                  await invoke('set_audio_source', { source });
                  setAudioSource(source);
                });
              }}>
              <option value="microphone">{dir === 'rtl' ? 'میکروفون' : 'Microphone'}</option>
              <option value="system">{dir === 'rtl' ? 'صدای کامپیوتر' : 'Computer audio'}</option>
              <option value="mixed">{dir === 'rtl' ? 'میکروفون و کامپیوتر' : 'Microphone and computer'}</option>
            </select>
          </label>
        <button disabled={recording || !text.trim()} onClick={() => setReview(value => !value)}>
          {dir === 'rtl' ? 'بررسی متن' : 'Review text'}
        </button>
        </div>
      </div>
      <textarea ref={area} aria-label={t('vcTagline')} dir={rec?.languageMode === 'en' ? 'ltr' : 'rtl'} value={text} readOnly={recording} onChange={event => { setText(event.target.value); setBeforeCorrection(null); }} placeholder={dir === 'rtl' ? '\u0645\u062a\u0646 \u0636\u0628\u0637 \u0627\u06cc\u0646\u062c\u0627 \u0646\u0645\u0627\u06cc\u0634 \u062f\u0627\u062f\u0647 \u0645\u06cc\u200c\u0634\u0648\u062f' : 'Your transcript appears here'} />
      {review && !recording && <div className="review-panel">
        {corrections.length === 0 && <p>{dir === 'rtl' ? 'قواعد فعلی پیشنهادی ندارند.' : 'No suggestions from the current rules.'}</p>}
        {corrections.length > 0 && <div className="review-preview" dir="auto">
          {corrections.map(({ start, end, replacement }, index) => <span key={start}>
            {text.slice(index ? corrections[index - 1].end : 0, start)}
            <button className="review-suggestion" title={dir === 'rtl' ? `جایگزینی با «${replacement}»` : `Replace with “${replacement}”`}
              onClick={() => {
                setBeforeCorrection(text);
                setText(text.slice(0, start) + replacement + text.slice(end));
              }}><u>{text.slice(start, end)}</u><small> → {replacement}</small></button>
          </span>)}
          {text.slice(corrections[corrections.length - 1].end)}
        </div>}
        {beforeCorrection !== null && <button onClick={() => {
          setText(beforeCorrection); setBeforeCorrection(null);
        }}>{dir === 'rtl' ? 'بازگرداندن آخرین اصلاح' : 'Undo last correction'}</button>}
      </div>}
      <div className="actions">
        <button className={phase === 'recording' ? 'primary stop record-action' : 'primary record-action'} disabled={meetingActive || fileBusy || !ready || busy || phase === 'processing' || (!recording && !model?.isInstalled)} onClick={() => void action()}
          aria-label={phase === 'recording' ? t('vcStop') : t('vcStart')} title={phase === 'recording' ? t('vcStop') : t('vcStart')}>
          {phase === 'recording' ? <Square size={18} fill="currentColor" /> : <Mic size={19} />}<span>{phase === 'recording' ? t('vcStop') : t('vcStart')}</span>
        </button>
        <button className="icon-action" disabled={recording || busy || !text.trim()} title={t('vcCopy')} aria-label={t('vcCopy')} onClick={() => void run(async () => { await invoke('copy_text', {text}); setNotice(t('vcCopied')); })}><Copy size={18} /></button>
        <button className="icon-action" disabled={!recording || busy || phase === 'processing'} title={t('vcCancel')} aria-label={t('vcCancel')} onClick={() => void cancel()}><X size={19} /></button>
        <button className="clear-text" title={clearLabel} aria-label={clearLabel}
          disabled={recording || busy || !text}
          onClick={() => { session.current = null; setText(''); setNotice(''); setError(''); setPhase('idle'); }}>
          <Trash2 size={17} aria-hidden="true" />
        </button>
        <div className="meter" aria-hidden="true"><span style={{width: `${meter * 100}%`}} /></div>
      </div>
      {error && <p className="error" role="alert">{error}</p>}
      {notice && <p className="notice" role="status">{notice}</p>}
      </div>
      {!overlay && <>
        <section className="audio-file-view" hidden={view !== 'file'} aria-labelledby="audio-file-title">
          <div className="audio-file-heading">
            <div>
              <h1 id="audio-file-title">{dir === 'rtl' ? 'تبدیل فایل صوتی' : 'Transcribe audio file'}</h1>
              <p>{dir === 'rtl' ? 'فرمت‌های پشتیبانی‌شده' : 'Supported formats'} · <bdi>{audioFileTypes.toUpperCase().replace(/\./g, '').split(',').join(' · ')}</bdi></p>
            </div>
              <button type="button" onClick={() => {
                navigate('settings');
                requestAnimationFrame(() => sizeInput.current?.focus());
              }}><Settings size={15} aria-hidden="true" />{dir === 'rtl' ? 'ویرایش محدودیت‌ها' : 'Edit limits'}</button>
          </div>
          <input hidden ref={filePicker} type="file" accept={audioFileTypes} multiple onChange={event => {
            if (event.target.files) enqueueAudioFiles(event.target.files);
            event.target.value = '';
          }} />
          <div className="audio-queue" onDragOver={event => {
            event.preventDefault();
            event.dataTransfer.dropEffect = 'copy';
          }} onDrop={event => {
            event.preventDefault();
            enqueueAudioFiles(event.dataTransfer.files);
          }}>
            <div className="audio-queue-toolbar">
              <button className="primary" type="button" onClick={() => filePicker.current?.click()}>
                <Plus size={16} aria-hidden="true" />{rtl ? 'افزودن فایل' : 'Add files'}
              </button>
              <button type="button" disabled={!canRunAudio || runnableRows.length === 0}
                onClick={() => scheduleAudioRows(runnableRows.map(row => row.id))}>
                <Play size={14} aria-hidden="true" />{rtl ? 'تبدیل همه' : 'Convert all'}
              </button>
              {selectedRows.length > 0 && <>
                <button type="button" disabled={!canRunAudio || !runnableRows.some(row => row.selected)}
                  onClick={() => scheduleAudioRows(selectedRows.map(row => row.id))}>
                  {rtl ? 'تبدیل انتخاب‌شده‌ها' : 'Convert selected'}
                </button>
                <button type="button" onClick={() => removeAudioRows(selectedRows.map(row => row.id))}>
                  <Trash2 size={14} aria-hidden="true" />{rtl ? 'حذف انتخاب‌شده‌ها' : 'Remove selected'} ({selectedRows.length})
                </button>
              </>}
            </div>
            <div className="audio-queue-scroll">
              <table aria-label={rtl ? 'صف تبدیل فایل صوتی' : 'Audio conversion queue'}>
                <thead><tr>
                  <th scope="col"><input type="checkbox" checked={allSelected} disabled={!audioQueue.length}
                    aria-label={rtl ? 'انتخاب همهٔ فایل‌ها' : 'Select all files'}
                    ref={input => { if (input) input.indeterminate = !allSelected && selectedRows.length > 0; }}
                    onChange={event => {
                      const selected = event.target.checked;
                      setAudioQueue(current => current.map(row => ({ ...row, selected })));
                    }} /></th>
                  <th scope="col">{rtl ? 'نام فایل' : 'File name'}</th>
                  <th scope="col">{rtl ? 'وضعیت' : 'Status'}</th>
                  <th scope="col">{rtl ? 'عملیات' : 'Actions'}</th>
                  <th scope="col">{rtl ? 'فرمت' : 'Format'}</th>
                  <th scope="col">{rtl ? 'حجم' : 'Size'}</th>
                </tr></thead>
                <tbody>
                  {audioQueue.map(row => {
                    const active = row.status === 'processing';
                    const cancelling = active && fileCancelling;
                    const extension = /\.([^.]+)$/.exec(row.file.name)?.[1];
                    return <tr key={row.id} data-selected={row.selected}>
                      <td><input type="checkbox" checked={row.selected}
                        aria-label={rtl ? `انتخاب ${row.file.name}` : `Select ${row.file.name}`}
                        onChange={event => {
                          const selected = event.target.checked;
                          setAudioQueue(current => current.map(item => item.id === row.id ? { ...item, selected } : item));
                        }} /></td>
                      <td><div className="audio-queue-name"><Music2 size={17} aria-hidden="true" /><bdi>{row.file.name}</bdi></div></td>
                      <td>
                        <span className="audio-queue-status" data-status={row.status} role={active ? 'status' : undefined}>
                          {cancelling ? (rtl ? 'در حال لغو…' : 'Cancelling…') : audioStatuses[row.status]}
                        </span>
                        {active && <progress aria-label={rtl ? 'پیشرفت تبدیل' : 'Transcription progress'} max={1} value={fileProgress ?? undefined} />}
                        {row.message && <small className="audio-queue-error" role="alert">{row.message}</small>}
                      </td>
                      <td><div className="audio-queue-actions">
                        {(active || row.status === 'queued') && <button type="button" disabled={cancelling}
                          onClick={() => active ? cancelAudioFile() : updateAudioRow(row.id, 'cancelled')}>{t('vcCancel')}</button>}
                        {row.status === 'done' && <button type="button" onClick={() => {
                          const saved = fileHistoryRef.current.find(draft => draft.id === row.id);
                          if (saved) { setFileDraft(saved); setFileStatus(''); }
                        }}>{rtl ? 'باز کردن متن' : 'Open transcript'}</button>}
                        {(row.status === 'pending' || row.status === 'failed' || row.status === 'cancelled') &&
                          <button type="button" disabled={!canRunAudio} onClick={() => scheduleAudioRows([row.id])}>
                            {row.status === 'pending' ? (rtl ? 'تبدیل' : 'Convert') : (rtl ? 'تلاش دوباره' : 'Retry')}
                          </button>}
                        <button type="button" onClick={() => removeAudioRows([row.id])}
                          aria-label={rtl ? `حذف ${row.file.name}` : `Remove ${row.file.name}`}><Trash2 size={14} aria-hidden="true" /></button>
                      </div></td>
                      <td><bdi>{extension?.toUpperCase() ?? '—'}</bdi></td>
                      <td><bdi>{(row.file.size / 1048576).toFixed(2)} MiB</bdi></td>
                    </tr>;
                  })}
                  {audioQueue.length === 0 && <tr><td colSpan={6}>
                    <div className="audio-queue-empty">
                      <Upload size={19} aria-hidden="true" />
                      <span>{rtl ? 'فایل‌ها را اینجا رها کنید' : 'Drop audio files here'}</span>
                      <button type="button" onClick={() => filePicker.current?.click()}><FileAudio size={15} aria-hidden="true" />
                        {rtl ? 'انتخاب فایل صوتی' : 'Choose audio files'}
                      </button>
                    </div>
                  </td></tr>}
                </tbody>
              </table>
            </div>
            <p className="audio-queue-limit">{rtl ? `هر فایل تا ${limits.maxMib} مگابایت و ${limits.maxMinutes} دقیقه · پردازش آفلاین` : `Up to ${limits.maxMib} MiB and ${limits.maxMinutes} minutes per file · Offline processing`}</p>
          </div>
          <div className="audio-file-feedback">
            {fileCancelling && !audioQueue.some(row => row.status === 'processing') &&
              <p role="status">{rtl ? 'در حال لغو…' : 'Cancelling…'}</p>}
            {fileError && <p className="error" role="alert">{fileError}</p>}
            {fileStatus && <p role="status">{fileStatus}</p>}
          </div>
          {fileDraft && <div className="audio-transcript">
            <label htmlFor="audio-transcript-text">{dir === 'rtl' ? 'متن فایل صوتی' : 'Audio transcript'}</label>
            <bdi className="audio-transcript-name">{fileDraft.name}</bdi>
            <textarea id="audio-transcript-text" dir="auto" value={fileDraft.text} onChange={event => {
              storeFileDraft({ ...fileDraft, text: event.target.value, updatedAt: Date.now() });
            }} />
            <div className="audio-transcript-actions">
              <select aria-label={dir === 'rtl' ? 'فرمت خروجی' : 'Export format'} value={exportFormat} onChange={event => setExportFormat(event.target.value)}>
                <option value="txt">TXT</option><option value="md">Markdown</option><option value="html">HTML</option>
              </select>
              <button className="primary" type="button" disabled={!fileDraft.text.trim()} onClick={() => void exportFileTranscript()}>
                {dir === 'rtl' ? 'ذخیره در فایل' : 'Save as file'}
              </button>
              <button type="button" disabled={!fileDraft.text.trim()} onClick={() => {
                void invoke('copy_text', { text: fileDraft.text }).catch(error => setFileError(String(error)));
              }}>{dir === 'rtl' ? 'کپی متن' : 'Copy text'}</button>
              <button type="button" disabled={recording || !fileDraft.text.trim()} onClick={() => {
                setText(current => current.trim() ? current + '\n\n' + fileDraft.text : fileDraft.text);
                setBeforeCorrection(null); navigate('editor');
              }}>{dir === 'rtl' ? 'افزودن متن به ویرایشگر' : 'Add transcript to editor'}</button>
            </div>
          </div>}
          {fileHistory.length > 0 && <div className="audio-transcript-history">
            <h2>{dir === 'rtl' ? 'تاریخچهٔ فایل‌های صوتی' : 'Audio file history'}</h2>
            <ul>{fileHistory.map(row => <li key={row.id}><button type="button" aria-pressed={fileDraft?.id === row.id}
              onClick={() => { setFileDraft(row); setFileStatus(''); }}>
              <bdi>{row.name}</bdi><time dateTime={new Date(row.updatedAt).toISOString()}>
                {new Date(row.updatedAt).toLocaleString(dir === 'rtl' ? 'fa-IR' : 'en', { dateStyle: 'medium', timeStyle: 'short' })}
              </time>
            </button></li>)}</ul>
          </div>}
        </section>
        <section className="desktop-settings" hidden={view !== 'settings'}><h1>{t('vcSettings')}</h1>
          {view === 'settings' && error && <p className="error" role="alert">{error}</p>}
          {view === 'settings' && notice && <p className="notice" role="status">{notice}</p>}
          {view === 'settings' && quick && !quick.enabled && <p className="error" role="alert">{t('vcShortcutDisabled')}</p>}
          <form className="settings" onSubmit={event => {
            event.preventDefault();
            void run(async () => {
              const saved = await invoke<AudioFileLimits>('save_audio_file_limits', { limits: limitsDraft });
              setLimits(saved); setLimitsDraft(saved); setLimitsReady(true); setNotice(t('vcSettingsSaved'));
            });
          }}>
            <h2>{dir === 'rtl' ? 'محدودیت فایل صوتی' : 'Audio file limits'}</h2>
            <label>{dir === 'rtl' ? 'حداکثر حجم فایل صوتی (مگابایت)' : 'Maximum audio file size (MiB)'}
              <input ref={sizeInput} type="number" min={1} max={512} step={1} required disabled={fileBusy || busy}
                value={limitsDraft.maxMib || ''} onChange={e => setLimitsDraft(draft => ({ ...draft, maxMib: Number(e.target.value) }))} />
            </label>
            <label>{dir === 'rtl' ? 'حداکثر مدت فایل صوتی (دقیقه)' : 'Maximum audio duration (minutes)'}
              <input type="number" min={1} max={60} step={1} required disabled={fileBusy || busy}
                value={limitsDraft.maxMinutes || ''} onChange={e => setLimitsDraft(draft => ({ ...draft, maxMinutes: Number(e.target.value) }))} />
            </label>
            <button disabled={fileBusy || busy}>{dir === 'rtl' ? 'ذخیره سقف فایل صوتی' : 'Save audio limits'}</button>
          </form>
          <div className="settings">
            <h2>{dir === 'rtl' ? 'دیکتهٔ سریع' : 'Quick dictation'}</h2>
            <label>{t('vcShortcut')}<input dir="ltr" value={shortcut} disabled={recording || busy} onChange={event => setShortcut(event.target.value)} /></label>
            <label className="check"><input type="checkbox" checked={quick?.autoPaste || false} disabled={recording || busy || !quick} onChange={event => setQuick(q => q && ({...q, autoPaste: event.target.checked}))} />{t('vcAutoPaste')}</label>
            <button disabled={recording || busy || !quick} onClick={() => void run(async () => {
              const updated = await invoke<QuickDictationSettings>('update_quick_dictation_settings', {settings: {...quick, shortcut, enabled: true, mode: 'toggle'}});
              setQuick(updated); await emit('voiceclip://settings'); setNotice(t('vcSettingsSaved'));
            })}>{t('vcSave')}</button>
          </div>
          <div className="settings">
            <h2>{dir === 'rtl' ? 'زبان پیش‌فرض' : 'Default language'}</h2>
            <select aria-label={dir === 'rtl' ? 'زبان پیش‌فرض' : 'Default language'} value={rec?.languageMode ?? 'fa'}
              disabled={!rec || busy || recording} onChange={event => void saveLanguage(event.target.value as RecognitionSettings['languageMode'])}>
              <option value="fa">فارسی</option><option value="en">English</option>
              <option value="fa,en">{dir === 'rtl' ? 'فارسی و انگلیسی' : 'Persian and English'}</option>
            </select>
          </div>
          <div className="settings">
            <label htmlFor="voice-switch-mode">{rtl ? 'رفتار فرمان تغییر زبان' : 'Spoken language switch'}</label>
            <select id="voice-switch-mode" aria-describedby="voice-switch-note"
              value={rec?.strictVoiceSwitch === false ? 'preferred' : 'strict'} disabled={!rec || busy || recording}
              onChange={event => {
                if (!rec) return;
                const strictVoiceSwitch = event.target.value === 'strict';
                void run(async () => {
                  setRec(await invoke<RecognitionSettings>('update_recognition_settings', { settings: { ...rec, strictVoiceSwitch } }));
                  await emit('voiceclip://settings');
                  setNotice(t('vcSettingsSaved'));
                });
              }}>
              <option value="strict">{rtl ? 'زبان قطعی' : 'Lock language'}</option>
              <option value="preferred">{rtl ? 'زبان ترجیحی' : 'Prefer language'}</option>
            </select>
            <p id="voice-switch-note" className="hint">{rtl
              ? 'قطعی: پس از گفتن «فارسی» یا «انگلیش»، متن تا فرمان بعدی با همان زبان نوشته می‌شود. ترجیحی: مدل زبان فرمان را در اولویت می‌گذارد و همچنان هر دو زبان را بررسی می‌کند.'
              : 'Lock: After you say “Persian” or “English”, dictation uses that language until your next command. Prefer: The model favors that language and still considers both.'}</p>
          </div>
          <div className="settings">
            <label>{t('vcMicrophone')}<select value={device} disabled={recording || busy} onChange={event => {
              const id = event.target.value; void run(async () => { await invoke('select_input_device', {deviceName: id || null}); setDevice(id); });
            }}><option value="">{t('vcDefaultMic')}</option>{devices.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}</select></label>
          </div>
          <div className="settings">
            <h2>{rtl ? 'مدل‌های گفتار' : 'Speech models'}</h2>
            <label>{rtl ? 'مدل فعال' : 'Active model'}
              <select value={model?.asrFilename ?? ''} disabled={recording || busy || meetingActive || fileBusy || !installedModels.length}
                onChange={event => {
                  const filename = event.target.value;
                  void run(async () => {
                    setModel(await invoke<ModelInfo>('choose_asr_model', {filename, threads: rec?.threads || 4}));
                    await emit('voiceclip://settings');
                  });
                }}>
                {!model?.asrFilename && <option value="" disabled>—</option>}
                {installedModels.map(name => <option key={name} value={name}>
                  {name === 'en-fa.tzf' ? 'TinyASR · en-fa' : name === 'shenava-rizeh-v1.5.tzf' ? 'Shenava Rizeh v1.5' : name}
                </option>)}
              </select>
            </label>
            <p className={model?.isInstalled ? 'notice' : 'hint'}>{model?.isInstalled ? t('vcModelReady') : t('vcModelMissing')}</p>
            <button disabled={recording || busy || meetingActive || fileBusy || !model?.isInstalled}
              onClick={() => void run(async () => {
                const path = await open({multiple: false, filters: [{name: 'TinyASR', extensions: ['tzf', 'gz']}]});
                if (typeof path !== 'string') return;
                await invoke('add_asr_model', {path});
                setInstalledModels(await invoke<string[]>('installed_asr_models'));
              })}>{rtl ? 'افزودن مدل از فایل' : 'Add model from file'}</button>
            {!model?.isInstalled && <button disabled={recording || busy || meetingActive || fileBusy}
              onClick={() => void run(async () => {
                await importModels();
                setInstalledModels(await invoke<string[]>('installed_asr_models'));
              })}>{t('vcImport')}</button>}
          </div>
          <details className="online-settings">
            <summary>{dir === 'rtl' ? 'امکانات آنلاین' : 'Online tools'}</summary>
            <AppUpdates rtl={rtl} version={version} blocked={recording || busy || meetingActive || fileBusy} onAvailable={setUpdateAvailable} />
            <OnlinePanel text={text} recording={recording} speechLanguage={rec?.languageMode==='en'?'en':'fa'} onApply={setText}/>
          </details>
        </section><div className="history-view" hidden={view !== 'history'}><RecentRecordings rtl={dir === 'rtl'} disabled={recording || fileBusy || busy}
            onInsert={value => { setText(current => current.trim() ? current + '\n\n' + value : value); navigate('editor'); }} />
        </div>
      </>}
    </section>
    <footer>{version && <bdi>VoiceClip {version}</bdi>}</footer>
  </main>;
}
import { RecentRecordings } from './RecentRecordings';
