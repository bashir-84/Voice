import { findReviewSuggestions } from './review';
import { useAudioTranscripts } from './useAudioTranscripts';
import { PersonalDictionary } from './PersonalDictionary';
import { VoiceActions } from './VoiceActions';
import { fingerprint, playbackRecord, readQueue, saveQueue, type TimedResult } from './audioQueueStorage';
import { TranscriptPlayer } from './TranscriptPlayer';
import { PerformanceSettings } from './PerformanceSettings';
import { Gauge, Pause, AudioLines, Clock3, Copy, FileAudio, Mic, Music2, Play, Plus, MonitorSpeaker, Pencil, Settings, Square, Trash2, Upload, X, Keyboard, Languages, Palette, FolderClock, Download, Cpu, Globe } from 'lucide-react';
import { MeetingTranscript, type MeetingLine } from './MeetingTranscript';
import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getVersion } from '@tauri-apps/api/app';
import './desktop.css';
import { listen, emit } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open } from '@tauri-apps/plugin-dialog';
import { palette, useVoiceClipTheme } from './appearance';
import { captureShortcut } from './shortcut';
import { AppUpdates } from './AppUpdates';
import { useLanguage } from '../i18n/LanguageContext';
import { wordsToPlainString } from '../utils/exportFormats';
import { normalizePersianLetters } from '../utils/persianTypography';
import { filterUncommittedWords, mergeCommittedWords } from '../utils/wordDeduplication';
import { CommitEventPayload, PartialEventPayload, WordItem, RecognitionSettings, QuickDictationSettings, ModelInfo, AudioDeviceInfo } from '../types/asr';

const fileStages = {
  opening: ['باز کردن فایل', 'Opening file'],
  reading: ['خواندن فایل', 'Reading file'],
  decoding: ['آماده‌سازی صدا', 'Preparing audio'],
  model: ['آماده‌سازی مدل', 'Preparing model'],
  speech: ['تشخیص گفتار', 'Recognizing speech'],
  waiting: ['در انتظار پایان دیکته', 'Waiting for dictation'],
  finalizing: ['نهایی‌سازی متن', 'Finalizing text'],
  linking: ['ثبت زمان‌بندی', 'Linking audio'],
} as const;
type FileStage = keyof typeof fileStages;
type AudioQueueStatus = 'pending' | 'queued' | 'processing' | 'done' | 'failed' | 'cancelled';
type FileLanguage = 'fa' | 'en' | 'fa,en';
type AudioQueueRow = { id: string; file: File; language: FileLanguage; status: AudioQueueStatus; selected: boolean; message?: string };

const audioFileTypes = '.mp3,.m4a,.aac,.wav,.flac,.ogg,.opus,.webm,.mp4';
type AudioFileLimits = { maxMib: number; maxMinutes: number };
const defaultAudioFileLimits: AudioFileLimits = { maxMib: 64, maxMinutes: 5 };
const maxWebAudioMib = 16;
const maxWebAudioMinutes = 10;

function readAudioDuration(file: File): Promise<number> {
  const url = URL.createObjectURL(file);
  return new Promise((resolve, reject) => {
    const audio = new Audio();
    const finish = (duration?: number) => {
      window.clearTimeout(timeout);
      audio.onloadedmetadata = null;
      audio.onerror = null;
      audio.removeAttribute('src');
      audio.load();
      URL.revokeObjectURL(url);
      if (duration && Number.isFinite(duration)) resolve(duration);
      else reject(new Error('Cannot determine audio duration.'));
    };
    const timeout = window.setTimeout(() => finish(), 8000);
    audio.preload = 'metadata';
    audio.onloadedmetadata = () => finish(audio.duration);
    audio.onerror = () => finish();
    audio.src = url;
  });
}

type MeetingEntry = { id: string; title: string | null; incomplete: boolean; audio_incomplete: boolean };
function insertMeetingLines(current: MeetingLine[], incoming: MeetingLine[]) {
  const next = [...current];
  const compare = (a: MeetingLine, b: MeetingLine) => a.seconds - b.seconds ||
    (a.source < b.source ? -1 : a.source > b.source ? 1 : a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  for (const line of incoming) {
    if (!next.length || compare(next[next.length - 1], line) < 0) {
      next.push(line);
      continue;
    }
    let low = 0;
    let high = next.length;
    while (low < high) {
      const middle = Math.floor((low + high) / 2);
      if (compare(next[middle], line) < 0) low = middle + 1;
      else high = middle;
    }
    if (next[low]?.id !== line.id) next.splice(low, 0, line);
  }
  return next;
}

type Phase = 'idle' | 'recording' | 'paused' | 'processing' | 'result';
type Result = { sessionId: string; text: string; pasted: boolean; error: string | null };
const windowParams = new URLSearchParams(location.search);
const overlay = windowParams.get('window') === 'quick-dictation';
const developmentPreview = windowParams.has('preview');
if (overlay) document.documentElement.classList.add('dictation-preview');

export function VoiceClip() {
  const { language, setLanguage, t, dir } = useLanguage();
  const theme = useVoiceClipTheme();
  const capsuleDefaults = { wave: 1, time: 1, caption: 1, language: 1, locked: 0, scale: 100, opacity: 100 };
  const [capsule, setCapsule] = useState(capsuleDefaults);
  const [capsuleSaving, setCapsuleSaving] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  const recordingStart = useRef(0);
  const recordedMs = useRef(0);
  const pauseState = useRef(false);
  const capsuleFrame = useRef<HTMLDivElement>(null);
  const dragStart = useRef<{ x: number; y: number } | null>(null);
  const [settingsSection, setSettingsSection] = useState('general');
  const [view, setView] = useState<'editor' | 'file' | 'settings' | 'history' | 'screen'>('editor');
  const [updateAvailable, setUpdateAvailable] = useState(false);
  const savedSelection = useRef({ start: 0, end: 0, scroll: 0 });
  const [phase, setPhase] = useState<Phase>('idle');
  type AudioHealth = { sessionId: string; source: 'microphone' | 'system'; code: string; severity: string };
  const [audioHealth, setAudioHealth] = useState<AudioHealth[]>([]);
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
  const shortcutInput = useRef<HTMLInputElement>(null);
  const [shortcut, setShortcut] = useState('');
  const [shortcutComplete, setShortcutComplete] = useState(true);
  const [historySizes, setHistorySizes] = useState<number[]>();
  const [historyLimit, setHistoryLimit] = useState(100);
  const [selectedMeetings, setSelectedMeetings] = useState<string[]>([]);
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [repairId, setRepairId] = useState('');
  const [meetingPaused, setMeetingPaused] = useState(false);
  const [meetingLag, setMeetingLag] = useState<Record<string, string>>({});
  const [meetingOpenRevision, setMeetingOpenRevision] = useState(0);
  const [meetingFaultSource, setMeetingFaultSource] = useState('');
  const [meetingFault, setMeetingFault] = useState('');
  const [meetingActive, setMeetingActive] = useState(false);
  const [meetingFinalizing, setMeetingFinalizing] = useState(false);
  const meetingLifecycle = useRef(new Map<string, { ended: boolean; error?: string; folder?: string | null }>());
  const [meetingLines, setMeetingLines] = useState<MeetingLine[]>([]);
  const activeMeetingId = useRef<string | null>(null);
  const [meetingFolder, setMeetingFolder] = useState('');
  const [meetingIds, setMeetingIds] = useState<MeetingEntry[]>([]);
  const [meetingReserve, setMeetingReserve] = useState(0);
  const [meetingSpace, setMeetingSpace] = useState<number | null>(null);
  const [repairingMeetings, setRepairingMeetings] = useState(false);
  const [recoveryError, setRecoveryError] = useState('');
  const recoveryStarted = useRef(false);
  const [meetingLanguage, setMeetingLanguage] = useState(() => {
    try {
      const saved = localStorage.getItem('voiceclip.meetingLanguage');
      return saved === 'en' || saved === 'both' ? saved : 'fa';
    } catch { return 'fa'; }
  });
  const [meetingId, setMeetingId] = useState('');
  const [meetingName, setMeetingName] = useState('');
  const [meetingDestination, setMeetingDestination] = useState('');
  const [meetingSaved, setMeetingSaved] = useState('');
  const [audioSource, setAudioSource] = useState('microphone');
  const [meetingSource, setMeetingSource] = useState(() => {
    try {
      const saved = localStorage.getItem('voiceclip.meetingSource');
      return saved === 'microphone' || saved === 'system' || saved === 'mixed' ? saved : 'mixed';
    } catch { return 'mixed'; }
  });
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
  const [queueReady, setQueueReady] = useState(false);
  const [queueStorageAvailable, setQueueStorageAvailable] = useState(true);
  const [queuePaused, setQueuePaused] = useState(true);
  const [queueStorageError, setQueueStorageError] = useState('');
  useEffect(() => {
    if (overlay) return;
    let disposed = false;
    void readQueue().then(rows => {
      if (disposed) return;
      setAudioQueue(rows.filter(row => row && row.file instanceof File &&
        typeof row.id === 'string' && ['fa', 'en', 'fa,en'].includes(row.language))
        .map(row => ({ ...row, selected: false,
          status: row.status === 'processing' || row.status === 'queued' ? 'cancelled' : row.status,
          message: row.status === 'processing' || row.status === 'queued'
            ? (dir === 'rtl' ? 'برای تبدیل از ابتدا دوباره اجرا کنید.' : 'Run again to restart conversion.') : row.message })));
      setQueueReady(true);
    }).catch(reason => {
      if (!disposed) { setQueueStorageError(String(reason)); setQueueStorageAvailable(false); setQueueReady(true); }
    });
    return () => { disposed = true; };
  }, []);
  useEffect(() => {
    if (!queueReady || !queueStorageAvailable || overlay) return;
    void saveQueue(audioQueue).then(() => setQueueStorageError(''))
      .catch(reason => setQueueStorageError(String(reason)));
  }, [queueReady, queueStorageAvailable, audioQueue]);
  const [fileLanguage, setFileLanguage] = useState<FileLanguage | null>(null);
  const [fileBusy, setFileBusy] = useState(false);
  const [fileStage, setFileStage] = useState<FileStage>('opening');
  const [fileProgress, setFileProgress] = useState<number | null>(null);
  const transcripts = useAudioTranscripts(!overlay, () => setView('file'));
  const { history: fileHistory, draft: fileDraft } = transcripts;
  const [exportFormat, setExportFormat] = useState('txt');
  const [exportFolder, setExportFolder] = useState<string | null>(null);
  const [batchExporting, setBatchExporting] = useState(false);
  const [filePaused, setFilePaused] = useState(false);
  const [nativeFileActive, setNativeFileActive] = useState(false);
  const [eta, setEta] = useState<number | null>(null);
  const timing = useRef({ start: 0, pause: 0, pausedMs: 0 });
  const [version, setVersion] = useState('');
  useEffect(() => { void getVersion().then(setVersion).catch(() => {}); }, []);
  const [fileError, setFileError] = useState('');
  useEffect(() => {
    if (overlay || view !== 'screen') return;
    let active = true;
    const refreshSpace = () => {
      void invoke<number>('meeting_free_space').then(bytes => { if (active) setMeetingSpace(bytes); })
        .catch(() => { if (active) setMeetingSpace(null); });
    };
    refreshSpace();
    const timer = window.setInterval(refreshSpace, 5000);
    return () => { active = false; window.clearInterval(timer); };
  }, [view]);
  useEffect(() => {
    if (overlay || !ready || !model?.isInstalled || recoveryStarted.current) return;
    recoveryStarted.current = true;
    setRepairingMeetings(true);
    void invoke('repair_interrupted_meetings')
      .catch(reason => setRecoveryError(String(reason)))
      .finally(() => {
        setRepairingMeetings(false);
        void invoke<MeetingEntry[]>('list_meetings').then(setMeetingIds).catch(reason => setRecoveryError(String(reason)));
      });
  }, [ready, model?.isInstalled]);
  type EditorEdit = { start: number; end: number; replacement: string };
  const [beforeCorrection, setBeforeCorrection] = useState<{ expected: string; inverse: EditorEdit[] } | null>(null);
  const translator = useRef(t);
  translator.current = t;
  const session = useRef<string | null>(null);
  const usesNativePreview = useRef(false);
  const legacyCommitted = useRef<WordItem[]>([]);
  const defaultSpeechLanguage = useRef<'fa' | 'en'>('fa');
  const [speechLanguageLocked, setSpeechLanguageLocked] = useState(false);
  const [preferredSpeechLanguage, setPreferredSpeechLanguage] = useState<'fa' | 'en'>('fa');
  const area = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const preview = useRef<HTMLElement>(null);
  const captionMeasure = useRef<HTMLSpanElement>(null);
  const [captionWidth, setCaptionWidth] = useState(248);
  const textRef = useRef(text);
  textRef.current = text;
  const insertion = useRef({ start: 0, end: 0, conflict: false });
  const [liveFragment, setLiveFragment] = useState('');
  const [pendingInsertion, setPendingInsertion] = useState('');

  function writeEditor(next: string) {
    const previous = textRef.current;
    if (session.current && previous !== next) {
      let start = 0;
      while (start < previous.length && start < next.length && previous[start] === next[start]) start++;
      let end = previous.length;
      let nextEnd = next.length;
      while (end > start && nextEnd > start && previous[end - 1] === next[nextEnd - 1]) {
        end--; nextEnd--;
      }
      trackEditorEdit(start, end, nextEnd - start);
    }
    textRef.current = next;
    setText(next);
  }

  function trackEditorEdit(start: number, end: number, replacementLength: number) {
    if (!session.current) return;
    const location = insertion.current;
    if (end <= location.start) {
      const change = replacementLength - (end - start);
      insertion.current = { ...location, start: location.start + change, end: location.end + change };
    } else if (start < location.end) {
      insertion.current = { ...location, conflict: true };
    }
  }

  useEffect(() => {
    if (overlay) return;
    const syncShortcutCapture = () => {
      if (document.activeElement === shortcutInput.current) {
        void invoke('set_shortcut_capture', { enabled: document.hasFocus() }).catch(() => {});
      }
    };
    window.addEventListener('blur', syncShortcutCapture);
    window.addEventListener('focus', syncShortcutCapture);
    return () => {
      window.removeEventListener('blur', syncShortcutCapture);
      window.removeEventListener('focus', syncShortcutCapture);
    };
  }, []);

  async function refresh() {
    const [r, q, m] = await Promise.all([
      invoke<RecognitionSettings>('get_recognition_settings'),
      invoke<QuickDictationSettings>('get_quick_dictation_settings'),
      invoke<ModelInfo>('get_model_status'),
    ]);
    defaultSpeechLanguage.current = r.languageMode === 'en' ? 'en' : 'fa';
    setRec(r); setQuick(q); setShortcut(q.shortcut); setShortcutComplete(true); setModel(m);
  }

  useEffect(() => {
    let disposed = false;
    let meetingFrame = 0;
    let incomingMeetingLines: MeetingLine[] = [];
    const cleanups: (() => void)[] = [];
    async function add<T,>(name: string, handler: (payload: T) => void) {
      const unlisten = await listen<T>(name, event => { if (!disposed) handler(event.payload); });
      if (disposed) unlisten(); else cleanups.push(unlisten);
    }
    const displayTranscript = (transcript: string) => {
      if (overlay) setText(transcript); else setLiveFragment(transcript);
    };
    const displayLegacyWords = (words: WordItem[]) => {
      const transcript = wordsToPlainString(words);
      displayTranscript(defaultSpeechLanguage.current === 'fa' ? normalizePersianLetters(transcript) : transcript);
    };
    (async () => {
      if (!overlay) {
        await add<{sessionId: string; lines: MeetingLine[]}>('meeting://lines', batch => {
          if (batch.sessionId !== activeMeetingId.current || meetingLifecycle.current.has(batch.sessionId)) return;
          incomingMeetingLines.push(...batch.lines);
          if (!meetingFrame) meetingFrame = requestAnimationFrame(() => {
            meetingFrame = 0;
            const incoming = incomingMeetingLines;
            incomingMeetingLines = [];
            if (batch.sessionId === activeMeetingId.current) setMeetingLines(current => insertMeetingLines(current, incoming));
          });
        });
        function updateMeetingLifecycle(id: string, ended: boolean, error?: string, folder?: string | null) {
          meetingLifecycle.current.set(id, { ended, error, folder });
          if (id !== activeMeetingId.current) return;
          cancelAnimationFrame(meetingFrame);
          meetingFrame = 0;
          incomingMeetingLines = [];
          setMeetingActive(false);
          setMeetingFinalizing(!ended);
          if (!ended) return;
          activeMeetingId.current = null;
          if (error) setError(error);
          if (folder) setMeetingFolder(folder);
          void invoke<MeetingEntry[]>('list_meetings').then(setMeetingIds).catch(reason => setRecoveryError(String(reason)));
          void invoke<MeetingLine[]>('read_meeting_lines', { id }).then(lines => {
            if (meetingLifecycle.current.has(id)) setMeetingLines(lines);
          }).catch(reason => setRecoveryError(String(reason)));
        }
        await add<string>('meeting://finalizing', id => updateMeetingLifecycle(id, false));
        await add<{sessionId: string; error?: string; folder?: string | null}>('meeting://ended', event =>
          updateMeetingLifecycle(event.sessionId, true, event.error, event.folder));
        await add<{ id: string; active: boolean }>('meeting://repair', event => {
          setRepairId(current => event.active ? event.id : current === event.id ? '' : current);
        });
        await add<{ sessionId: string; reserve: number }>('meeting://space', event => {
          if (event.sessionId === activeMeetingId.current) setMeetingReserve(event.reserve);
        });
        await add<{ sessionId: string; source: string; code: string }>('meeting://lag', event => {
          if (event.sessionId === activeMeetingId.current) {
            setMeetingLag(current => ({ ...current, [event.source]: event.code }));
          }
        });
        await add<{ sessionId: string; code: string; source?: string }>('meeting://error', event => {
          if (event.sessionId !== activeMeetingId.current) return;
          if (event.source) setMeetingFaultSource(event.source);
          setMeetingFault(current => current && ['repair', 'finalize'].includes(event.code) ? current : event.code);
        });
      }
      await add<string>('quick-dictation://started', id => {
        session.current = id;
        recordingStart.current = performance.now();
        recordedMs.current = 0;
        pauseState.current = false;
        setElapsed(0);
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
          insertion.current = { start, end, conflict: false };
          setLiveFragment('');
        } else setText('');
        setError(''); setNotice(''); setPhase('recording');
        void refresh().catch(e => setError(String(e)));
      });
      // Vite can refresh this UI while an older development executable is still running.
      await add<{sessionId: string; paused: boolean}>('quick-dictation://paused', event => {
        if (event.sessionId !== session.current || event.paused === pauseState.current) return;
        const now = performance.now();
        if (event.paused) {
          recordedMs.current += now - recordingStart.current;
          setElapsed(Math.floor(recordedMs.current / 1000));
          setMeter(0);
          setAudioHealth(current => current.filter(item => item.sessionId !== event.sessionId));
        } else recordingStart.current = now;
        pauseState.current = event.paused;
        setPhase(current => current === 'recording' || current === 'paused'
          ? event.paused ? 'paused' : 'recording' : current);
      });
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
        if (data.status === 'error') { setError(data.message || 'ASR error'); setPhase('idle'); session.current = null; setLiveFragment(''); }
      });
      await add<Result>('voiceclip://result', result => {
        if (result.sessionId !== session.current) return;
        session.current = null;
        if (overlay) setText(result.text);
        else {
          setLiveFragment('');
          setBeforeCorrection(null);
          const current = textRef.current;
          const { start, end, conflict } = insertion.current;
          if (result.text.trim()) {
            if (conflict || composing.current) setPendingInsertion(prior => [prior, result.text].filter(Boolean).join('\n\n'));
            else {
              const next = current.slice(0, start) + result.text + current.slice(end);
              const input = area.current;
              if (input) {
                const shift = (position: number) => position < start ? position :
                  position >= end ? position + result.text.length - (end - start) : start + result.text.length;
                const selection = [shift(input.selectionStart), shift(input.selectionEnd)] as const;
                const scroll = input.scrollTop;
                requestAnimationFrame(() => {
                  if (area.current !== input || textRef.current !== next) return;
                  input.setSelectionRange(...selection);
                  input.scrollTop = scroll;
                });
              }
              writeEditor(next);
            }
          }
        }
        setPhase('result'); setError(result.error || '');
        setNotice(result.error ? '' : result.text.trim() ? (result.pasted ? translator.current('vcPasted') : translator.current('vcResult')) : translator.current('vcEmpty'));
      });
      await add<[string, string]>('asr://warning', ([id, kind]) => {
        if (id !== session.current) return;
        const fa = document.documentElement.dir === 'rtl';
        setError(kind === 'backup'
          ? (fa ? 'ذخیره پشتیبان متن انجام نشد.' : 'Transcript backup failed.')
          : (fa ? 'زبان انتخابی در دسترس نیست.' : 'Speech language unavailable.'));
      });
      await add<string>('quick-dictation://error', message => { setError(message); setBusy(false); setPhase('idle'); session.current = null; setLiveFragment(''); });
      await add('quick-dictation://dismissed', () => { setPhase('idle'); setMeter(0); session.current = null; setLiveFragment(''); });
      await add<{rms: number}>('audio://level', level => setMeter(Math.min(1, level.rms * 20)));
      await add<AudioHealth>('audio://health', event => setAudioHealth(current => {
        const remaining = current.filter(item => item.sessionId !== event.sessionId || item.source !== event.source);
        return event.code === 'healthy' ? remaining : [...remaining.slice(-15), event];
      }));
      await add<{ id: string | null; stage?: FileStage; progress: number }>('voiceclip://audio-file-progress', event => {
        if (!fileJob.current || event.id !== fileJob.current.id || fileJob.current.cancelled) return;
        if (!fileJob.current.submitted || !Number.isFinite(event.progress)) return;
        const stage = event.stage ?? 'speech';
        setFileStage(stage);
        // Reserve the first 10% for staging and the last 5% for finalization.
        setFileProgress(previous => Math.max(previous ?? 0, 0.1 + 0.85 * Math.min(1, event.progress)));
        if (stage !== 'speech') { setEta(null); return; }
        const elapsed = (performance.now() - timing.current.start - timing.current.pausedMs) / 1000;
        if (event.progress >= 0.05 && elapsed >= 3 && !timing.current.pause) {
          setEta(Math.ceil(elapsed * (1 - event.progress) / event.progress));
        }
      });
      if (!overlay) await add<string | null>('voiceclip://audio-file-started', id => {
        const job = fileJob.current;
        if (!job || job.id !== id) return;
        if (job.cancelled) requestNativeFileCancel();
        else {
          timing.current = { start: performance.now(), pause: 0, pausedMs: 0 };
          setNativeFileActive(true);
        }
      });
      await add('voiceclip://settings', () => { void refresh().catch(e => setError(String(e))); });
      if (disposed) return;
      await invoke('ui_ready');
      await refresh();
      if (!overlay) {
        void invoke<string>('get_audio_source').then(value => { if (!disposed) setAudioSource(value); }).catch(error => { if (!disposed) setError(String(error)); });
        void invoke<number>('get_history_limit').then(limit => { if (!disposed) setHistoryLimit(limit); }).catch(() => {});
        const inputs = await invoke<AudioDeviceInfo[]>('list_input_devices');
        if (!disposed) setDevices(inputs);
        void invoke<AudioFileLimits>('get_audio_file_limits').then(saved => {
          if (!disposed) { setLimits(saved); setLimitsDraft(saved); setLimitsReady(true); }
        }).catch(error => { if (!disposed) setFileError(String(error)); });
      }
      if (!disposed) setReady(true);
    })().catch(e => { if (!disposed) setError(String(e)); });
    return () => { disposed = true; cancelAnimationFrame(meetingFrame); cleanups.forEach(fn => fn()); };
  }, []);

  function navigate(next: typeof view) {
    if (view === 'file' && next !== 'file') void transcripts.flushAll();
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
  const recording = phase === 'recording' || phase === 'paused' || phase === 'processing';
  const canPause = phase === 'recording' || phase === 'paused';
  async function run(task: () => Promise<unknown>) {
    setBusy(true); setError(''); setNotice('');
    try { await task(); } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  async function saveLanguage(value: RecognitionSettings['languageMode']) {
    if (!rec) return;
    await run(async () => {
      const updated = await invoke<RecognitionSettings>('update_recognition_settings', { settings: { ...rec, languageMode: value } });
      setRec(updated); defaultSpeechLanguage.current = value === 'en' ? 'en' : 'fa';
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
  function requestNativeFileCancel() {
    const id = fileJob.current?.id;
    if (id) void invoke('cancel_offline_audio_file', { id }).catch(error => setFileError(String(error)));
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

  async function toggleFilePause() {
    const job = fileJob.current;
    if (!job || job.cancelled || !nativeFileActive) return;
    try {
      await invoke('pause_offline_audio_file', { id: job.id, paused: !filePaused });
      if (fileJob.current !== job) return;
      const now = performance.now();
      if (filePaused) {
        timing.current.pausedMs += now - timing.current.pause;
        timing.current.pause = 0;
      } else timing.current.pause = now;
      setFilePaused(!filePaused);
    } catch (reason) { setFileError(String(reason)); }
  }

  async function exportSelected(ids: string[]) {
    setBatchExporting(true);
    try {
      const folder = await invoke<string | null>('choose_audio_export_folder');
      if (!folder) return;
      await transcripts.flushAll();
      let saved = 0;
      const failures: string[] = [];
      for (const id of ids) {
        const name = audioQueue.find(row => row.id === id)?.file.name ?? id;
        try {
          const row = fileDraft?.id === id ? fileDraft : await invoke<typeof fileDraft>('get_audio_transcript', { id });
          if (!row) throw new Error(rtl ? 'متن در دسترس نیست.' : 'Transcript unavailable.');
          await invoke('export_audio_transcript', { name: row.name, text: row.text, format: exportFormat, folder });
          saved++;
        } catch (reason) { failures.push(name + ' — ' + String(reason)); }
      }
      setFileStatus(rtl ? `ذخیره شد: ${saved} · ناموفق: ${failures.length}` : `Saved: ${saved} · Failed: ${failures.length}`);
      setFileError(failures.join('\n'));
    } catch (reason) { setFileError(String(reason)); }
    finally { setBatchExporting(false); }
  }

  function enqueueAudioFiles(files: FileList) {
    const language = fileLanguage ?? (rec?.languageMode === 'en' || rec?.languageMode === 'fa,en' ? rec.languageMode : 'fa');
    const rows = Array.from(files, (file): AudioQueueRow => ({
      id: crypto.randomUUID(), file, language, status: 'pending', selected: false,
    }));
    if (audioQueue.length + rows.length > 100) {
      setFileError(dir === 'rtl' ? 'صف حداکثر ۱۰۰ فایل می‌پذیرد.' : 'The queue accepts up to 100 files.');
      return;
    }
    setAudioQueue(current => [...current, ...rows]);
  }

  function updateAudioRow(id: string, status: AudioQueueStatus, message?: string) {
    setAudioQueue(current => current.map(row => row.id === id ? { ...row, status, message } : row));
  }

  function scheduleAudioRows(ids: string[]) {
    const targets = new Set(ids);
    setQueuePaused(false);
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
    setFileBusy(true);
    setFileStage('opening');
    setFileProgress(0);
    setEta(null);
    function advance(stage: FileStage, fraction: number) {
      if (job.cancelled || fileJob.current !== job) return;
      setFileStage(stage);
      setFileProgress(previous => Math.max(previous ?? 0, fraction));
    }
    async function convertWithWebAudio() {
      const maxMinutes = Math.min(limits.maxMinutes, maxWebAudioMinutes);
      const maxMib = Math.min(limits.maxMib, maxWebAudioMib);
      const duration = file.size > maxMib * 1024 * 1024 ? Infinity : await readAudioDuration(file).catch(() => {
        throw new Error(dir === 'rtl' ? 'مدت فایل خوانده نشد. یک فایل صوتی سالم یا WAV شانزده‌بیتی انتخاب کنید.'
          : 'Could not read the file duration. Try a valid audio file or 16-bit PCM WAV.');
      });
      if (duration > maxMinutes * 60) {
        throw new Error(dir === 'rtl'
          ? `برای این فرمت، حداکثر ${maxMib} مگابایت و ${maxMinutes} دقیقه قابل پردازش است. برای فایل بزرگ‌تر، WAV با PCM شانزده‌بیتی انتخاب کنید.`
          : `This format is limited to ${maxMib} MiB and ${maxMinutes} minutes. For larger files, use 16-bit PCM WAV.`);
      }
      if (job.cancelled) return '';
      advance('reading', 0.02);
      const bytes = await file.arrayBuffer();
      if (job.cancelled) return '';
      advance('decoding', 0.06);
      let audio: AudioBuffer;
      try {
        audio = await new OfflineAudioContext(1, 1, 16000).decodeAudioData(bytes);
      } catch {
        throw new Error(dir === 'rtl'
          ? 'خواندن فایل ممکن نشد. فایل ممکن است خراب باشد یا کدک آن پشتیبانی نشود.'
          : 'Could not decode this audio file. It may be damaged or use an unsupported codec.');
      }
      if (job.cancelled) return '';
      if (audio.length > 16000 * 60 * maxMinutes) throw new Error(dir === 'rtl' ? `حداکثر مدت این فرمت ${maxMinutes} دقیقه است.` : `This format is limited to ${maxMinutes} minutes.`);
      const channels = Array.from({length: audio.numberOfChannels}, (_, index) => audio.getChannelData(index));
      const header = new TextEncoder().encode(id);
      const headerLength = 1 + header.length + 1;
      const request = new DataView(new ArrayBuffer(headerLength + audio.length * 2));
      request.setUint8(0, 255);
      new Uint8Array(request.buffer).set(header, 1);
      request.setUint8(headerLength - 1, row.language === 'en' ? 1 : row.language === 'fa,en' ? 2 : 0);
      for (let frame = 0; frame < audio.length; frame++) {
        let sample = 0;
        for (const channel of channels) sample += channel[frame];
        request.setInt16(headerLength + frame * 2, Math.round(Math.max(-1, Math.min(1, sample / channels.length)) * 32767), true);
      }
      job.submitted = true;
      return invoke<TimedResult | string>('transcribe_offline_audio_file', request.buffer);
    }

    async function convertStagedAudio(format: 'wav' | 'mp3' | 'm4a') {
      await invoke('begin_staged_wave', { id, size: file.size });
      try {
        const jobId = new TextEncoder().encode(id);
        const chunkSize = 1024 * 1024;
        for (let offset = 0; offset < file.size; offset += chunkSize) {
          if (job.cancelled) return '';
          const bytes = new Uint8Array(await file.slice(offset, offset + chunkSize).arrayBuffer());
          if (job.cancelled) return '';
          const chunk = new Uint8Array(jobId.length + bytes.length);
          chunk.set(jobId);
          chunk.set(bytes, jobId.length);
          await invoke('append_staged_wave', chunk.buffer);
          advance('reading', 0.08 * (offset + bytes.length) / file.size);
        }
        if (job.cancelled) return '';
        job.submitted = true;
        advance('decoding', 0.09);
        return await invoke<TimedResult | string>('transcribe_staged_wave', { id, language: row.language, format });
      } finally {
        await invoke('discard_staged_wave', { id });
      }
    }

    try {
      let result: TimedResult | string;
      const extension = file.name.split('.').pop()?.toLowerCase();
      if (extension === 'mp3' || extension === 'm4a') {
        result = await convertStagedAudio(extension);
      } else if (extension === 'wav') {
        try { result = await convertStagedAudio('wav'); }
        catch (reason) {
          if (job.cancelled || String(reason) !== 'This streaming WAV reader requires 16-bit PCM.') throw reason;
          job.submitted = false;
          result = await convertWithWebAudio();
        }
      } else result = await convertWithWebAudio();
      if (job.cancelled) return;
      job.submitted = false;
      setNativeFileActive(false);
      setEta(null);
      const text = typeof result === 'string' ? result : result.text;
      if (text.trim()) {
        if (typeof result !== 'string') {
          try {
            advance('linking', 0.97);
            const sourceHash = await fingerprint(file, fraction => advance('linking', 0.97 + 0.02 * fraction));
            if (job.cancelled) return;
            await playbackRecord(id, { version: result.version, segments: result.segments, fingerprint: sourceHash, linkedFile: file });
          } catch (reason) { setFileError(String(reason)); }
        }
        if (job.cancelled) return;
        transcripts.store({ id, name: file.name, text, updatedAt: Date.now() }, false);
        updateAudioRow(id, 'done');
        if (exportFolder) void invoke('export_audio_transcript', {
          name: file.name, text, format: exportFormat, folder: exportFolder,
        }).catch(reason => setFileError(file.name + ' — ' + String(reason)));
      } else {
        updateAudioRow(id, 'failed', translator.current('vcEmpty'));
      }
    } catch (error) {
      if (!job.cancelled) updateAudioRow(id, 'failed', String(error));
    } finally {
      if (fileJob.current === job) {
        fileJob.current = null;
        setNativeFileActive(false);
        setFilePaused(false);
        setEta(null);
        setFileBusy(false);
        setFileCancelling(false);
        if (job.cancelled) updateAudioRow(id, 'cancelled');
      }
    }
  }
  const canRunAudio = !overlay && ready && limitsReady && !repairingMeetings && !meetingActive && !meetingFinalizing && !recording && !busy && !!model?.isInstalled;
  useEffect(() => {
    if (!queueReady || queuePaused || !canRunAudio || fileBusy) return;
    const next = audioQueue.find(row => row.status === 'queued');
    if (next) void transcribeAudioFile(next);
  }, [audioQueue, canRunAudio, fileBusy, queuePaused, queueReady]);

  const [numberStyle, setNumberStyle] = useState<'keep' | 'latin' | 'persian'>('keep');
  const [reviewFillers, setReviewFillers] = useState(false);
  const [dismissedCorrections, setDismissedCorrections] = useState<{ text: string; starts: number[] }>({ text: '', starts: [] });
  const corrections = review ? findReviewSuggestions(text, numberStyle, reviewFillers).filter(item =>
    dismissedCorrections.text !== text || !dismissedCorrections.starts.includes(item.start)) : [];
  const safeCorrections = corrections.filter(item => !item.confirm);
  function applyCorrections(items: EditorEdit[], undo = false) {
    if (!items.length || textRef.current !== text || composing.current) return;
    const updated = items.reduceRight((value, { start, end, replacement }) =>
      value.slice(0, start) + replacement + value.slice(end), text);
    const input = area.current;
    if (input) {
      const map = (position: number) => {
        let change = 0;
        for (const item of items) {
          if (position < item.start) break;
          if (position < item.end) return item.start + change + item.replacement.length;
          change += item.replacement.length - (item.end - item.start);
        }
        return position + change;
      };
      const selection = [map(input.selectionStart), map(input.selectionEnd)] as const;
      const direction = input.selectionDirection;
      const scroll = input.scrollTop;
      const horizontalScroll = input.scrollLeft;
      requestAnimationFrame(() => {
        if (area.current !== input || textRef.current !== updated) return;
        input.setSelectionRange(...selection, direction);
        input.scrollTop = scroll;
        input.scrollLeft = horizontalScroll;
      });
    }
    let shift = 0;
    const inverse = items.map(({ start, end, replacement }) => {
      const offset = start + shift;
      shift += replacement.length - (end - start);
      return { start: offset, end: offset + replacement.length, replacement: text.slice(start, end) };
    });
    setBeforeCorrection(undo ? null : { expected: updated, inverse });
    for (const { start, end, replacement } of [...items].reverse()) {
      trackEditorEdit(start, end, replacement.length);
    }
    textRef.current = updated;
    setText(updated);
  }
  const clearLabel = dir === 'rtl' ? '\u067e\u0627\u06a9\u200c\u06a9\u0631\u062f\u0646 \u0645\u062a\u0646' : 'Clear text';
  const action = () => run(() => invoke(canPause ? 'stop_quick_dictation_session' : 'start_quick_dictation_session'));
  const pauseLabel = phase === 'paused' ? (dir === 'rtl' ? 'ادامهٔ ضبط' : 'Resume recording')
    : (dir === 'rtl' ? 'مکث ضبط' : 'Pause recording');
  const togglePause = () => {
    const sessionId = session.current;
    if (sessionId && canPause) void run(() => invoke('set_dictation_paused', { sessionId, paused: phase !== 'paused' }));
  };
  const cancel = () => run(() => invoke(recording ? 'cancel_quick_dictation_session' : 'dismiss_quick_dictation'));
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && overlay) { event.preventDefault(); void cancel(); }
    };
    window.addEventListener('keydown', key); return () => window.removeEventListener('keydown', key);
  }, [recording]);

  useEffect(() => {
    let disposed = false;
    let generation = 0;
    let unsubscribe: (() => void) | undefined;
    const refreshCapsule = () => {
      const current = ++generation;
      void invoke<typeof capsule>('capsule_preferences').then(prefs => {
        if (!disposed && generation === current) setCapsule(prefs);
      }).catch(reason => { if (!disposed) setError(String(reason)); });
    };
    void listen('voiceclip://capsule-preferences', refreshCapsule).then(stop => {
      if (disposed) stop();
      else { unsubscribe = stop; refreshCapsule(); }
    }).catch(reason => { if (!disposed) setError(String(reason)); });
    return () => { disposed = true; unsubscribe?.(); };
  }, []);
  useEffect(() => {
    if (!overlay || phase !== 'recording' || !capsule.time) return;
    const tick = () => setElapsed(Math.floor((recordedMs.current + performance.now() - recordingStart.current) / 1000));
    tick();
    const timer = window.setInterval(tick, 250);
    return () => window.clearInterval(timer);
  }, [overlay, phase, capsule.time]);

  async function saveCapsule(keys: (keyof typeof capsule)[], value?: number) {
    setCapsuleSaving(true);
    try {
      for (const key of keys) await invoke('set_capsule_preference', { key, value: value ?? capsuleDefaults[key] });
      setCapsule(await invoke<typeof capsule>('capsule_preferences'));
    } catch (reason) { setError(String(reason)); }
    finally { setCapsuleSaving(false); }
  }

  const clock = [Math.floor(elapsed / 3600), Math.floor(elapsed / 60) % 60, elapsed % 60];
  const clockText = (clock[0] ? clock : clock.slice(1)).map((part, index) =>
    clock[0] && index === 0 ? String(part) : String(part).padStart(2, '0')).join(':');
  const caption = overlay && capsule.caption ? text.trim() || (phase === 'result' ? notice || t('vcEmpty') : '') : '';
  useEffect(() => {
    if (!overlay || !captionMeasure.current) return;
    const measure = () => {
      if (!captionMeasure.current) return;
      const minimum = canPause ? 320 : 248;
      const availableWidth = Math.max(minimum, Math.floor(screen.availWidth * 0.4 / (capsule.scale / 100)) - 42);
      setCaptionWidth(Math.min(availableWidth, Math.max(minimum,
        Math.ceil(captionMeasure.current.getBoundingClientRect().width / (capsule.scale / 100)) + 32)));
    };
    measure();
    void document.fonts.ready.then(measure);
  }, [caption, capsule.scale, canPause]);

  useEffect(() => {
    if (!overlay || !capsuleFrame.current) return;
    const frame = capsuleFrame.current;
    let lastSize = '';
    const resize = () => {
      const rect = frame.getBoundingClientRect();
      const width = Math.ceil(rect.width);
      const height = Math.ceil(rect.height);
      const size = width + 'x' + height;
      if (size === lastSize) return;
      lastSize = size;
      void invoke('resize_dictation_preview', { width, height }).catch(reason => setError(String(reason)));
    };
    const observer = new ResizeObserver(resize);
    observer.observe(frame);
    resize();
    return () => observer.disconnect();
  }, [overlay, capsule.scale]);

  function inputWarnings(id: string | null, capsuleOnly = false) {
    return audioHealth.filter(item => item.sessionId === id).map(item => {
      const fa = dir === 'rtl';
      const microphone = item.source === 'microphone';
      const device = microphone ? (fa ? 'میکروفون' : 'microphone') : (fa ? 'صدای سیستم' : 'system audio');
      let message: string;
      if (item.code === 'disconnected') {
        message = fa ? `دریافت ${device} قطع شد. اتصال و دستگاه انتخاب‌شده را بررسی کنید.`
          : `The ${device} stream failed. Check the connection and selected device.`;
      } else if (item.code === 'weak') {
        message = fa ? 'سطح صدای میکروفون بسیار پایین است.' : 'The microphone level is very low.';
      } else {
        message = fa ? `از ${device} صدایی دریافت نمی‌شود. ورودی و وضعیت بی‌صدا را بررسی کنید.`
          : `No signal is being received from ${device}. Check the input and mute settings.`;
      }
      return <div key={item.source} className={capsuleOnly ? 'capsule-warning' : 'hint'}
        role={item.severity === 'error' ? 'alert' : 'status'}>
        {message}
        {!capsuleOnly && microphone && item.code === 'disconnected' && <button type="button" onClick={() => {
          setSettingsSection('microphone');
          navigate('settings');
        }}>{fa ? 'تنظیمات میکروفون' : 'Microphone settings'}</button>}
      </div>;
    });
  }

  if (overlay) {
    return <div className="capsule-shell" ref={capsuleFrame} dir={dir}
      style={{ zoom: capsule.scale / 100 }}>
      <div className="capsule-frame">
      <main key={phase === 'idle' ? 'idle' : 'active'} ref={preview}
      className="dictation-capsule" dir={dir} style={{ width: captionWidth, background: `color-mix(in srgb, var(--cream) ${capsule.opacity}%, transparent)` }}>
      <div className="capsule-controls">
        {!capsule.locked && <span className="capsule-grip" title={dir === 'rtl' ? 'جابه‌جایی کپسول' : 'Move capsule'}
          onPointerDown={event => {
            if (event.button !== 0) return;
            dragStart.current = { x: event.screenX, y: event.screenY };
            event.currentTarget.setPointerCapture(event.pointerId);
          }}
          onPointerCancel={() => { dragStart.current = null; }}
          onPointerUp={event => {
            const start = dragStart.current;
            dragStart.current = null;
            if (start) void invoke('move_dictation_preview', { dx: event.screenX - start.x, dy: event.screenY - start.y })
              .catch(reason => setError(String(reason)));
          }}>⠿</span>}
        <button className="preview-close" title={t('vcClose')} aria-label={t('vcClose')}
          disabled={busy || phase === 'processing'} onClick={() => void cancel()}><X size={17} /></button>
        <button className="preview-wave" title={audioSource === 'mixed'
          ? (dir === 'rtl' ? 'سطح صدای ترکیبی میکروفون و سیستم' : 'Mixed microphone and system level')
          : 'VoiceClip'} onClick={() => void invoke('open_in_studio')} aria-label={dir === 'rtl' ? 'بازکردن VoiceClip' : 'Open VoiceClip'}>
          {capsule.wave ? [7, 13, 21, 29, 19, 12, 7].map((height, i) =>
            <span key={i} style={{height: 4 + height * (phase === 'recording' ? Math.max(0.12, meter) : 0)}} />) : <Mic size={16} />}
        </button>
        {!!capsule.time && (canPause || phase === 'processing') && <time className="capsule-clock" dir="ltr">{clockText}</time>}
        {phase === 'processing' && <span className="capsule-processing" role="status" aria-label={t('vcProcessing')} />}
        {phase === 'paused' && <small role="status">{dir === 'rtl' ? 'مکث' : 'Paused'}</small>}
        {canPause && <button className="preview-close" type="button" disabled={busy}
          onClick={togglePause} title={pauseLabel} aria-label={pauseLabel}>
          {phase === 'paused' ? <Play size={14} /> : <Pause size={14} />}
        </button>}
        <button className="preview-stop" title={t('vcStop')} aria-label={t('vcStop')}
          disabled={busy || !canPause} onClick={() => void action()}><Square size={14} fill="currentColor" /></button>
      </div>
      <span ref={captionMeasure} className="capsule-measure" aria-hidden="true">{caption}</span>
      {caption && <button className="capsule-caption" dir="auto" onClick={() => void invoke('open_in_studio')}
        title={dir === 'rtl' ? 'نمایش متن کامل در VoiceClip' : 'Open full text in VoiceClip'}>{caption}</button>}
      </main>
      {!!capsule.language && <button type="button" className="capsule-language" dir="ltr"
        disabled={busy || !canPause}
        title={dir === 'rtl' ? 'تغییر زبان دیکته' : 'Switch dictation language'}
        onClick={() => {
          const sessionId = session.current;
          if (sessionId) void run(() => invoke('switch_dictation_language', {
            sessionId, language: preferredSpeechLanguage === 'en' ? 'fa' : 'en',
          }));
        }} aria-label={
        dir === 'rtl'
          ? ((speechLanguageLocked ? 'زبان قطعی دیکته، ' : 'زبان ترجیحی دیکته، ') + (preferredSpeechLanguage === 'en' ? 'انگلیسی' : 'فارسی'))
          : ((speechLanguageLocked ? 'Locked speech language, ' : 'Preferred speech language, ') + (preferredSpeechLanguage === 'en' ? 'English' : 'Persian'))
      }>{preferredSpeechLanguage.toUpperCase()}</button>}
      </div>
      {phase === 'recording' && inputWarnings(session.current, true)}
      {error && <div className="capsule-warning" role="alert">{error}</div>}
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
      <div className="brand" data-tauri-drag-region><span className="brand-icon"><span>V</span></span><strong>VoiceClip</strong><small role="button" tabIndex={0}
        aria-label={rtl ? 'نمایش کپسول شناور' : 'Show floating capsule'}
        onClick={() => void run(() => invoke('show_dictation_preview'))}
        onKeyDown={event => {
          if (event.key !== 'Enter' && event.key !== ' ') return;
          event.preventDefault();
          if (!event.repeat) void run(() => invoke('show_dictation_preview'));
        }}>{developmentPreview ? 'PREVIEW' : 'OFFLINE'}</small></div>
      <div className="window-actions">
        {!overlay && <button title={t('vcMinimize')} onClick={() => void run(() => getCurrentWindow().minimize())}>−</button>}
        <button title={t('vcClose')} onClick={() => void run(async () => {
          if (overlay) await invoke(recording ? 'cancel_quick_dictation_session' : 'dismiss_quick_dictation');
          else if (await transcripts.flushAll()) await getCurrentWindow().hide();
          else navigate('file');
        })}>×</button>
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
        <span className={meetingActive ? 'status live' : 'status'} role="status"><i />{meetingActive && meetingPaused ? (rtl ? 'ضبط جلسه در مکث است' : 'Meeting paused') : meetingActive ? (dir === 'rtl' ? 'جلسه فعال است' : 'Meeting in progress') : meetingFinalizing ? (rtl ? 'در حال نهایی‌سازی جلسه' : 'Finalizing meeting') : meetingFolder ? (dir === 'rtl' ? 'جلسه آمادهٔ ذخیره است' : 'Meeting ready to save') : (dir === 'rtl' ? 'آمادهٔ شروع جلسه' : 'Ready to start')}</span>
      </div>
      <div className="meeting-layout">
      <div className="meeting-card">
      <label className="audio-source">
        {dir === 'rtl' ? 'منبع صدا' : 'Audio source'}
        <select value={meetingSource} disabled={!ready || recording || busy || meetingActive} onChange={event => {
          const source = event.target.value;
          localStorage.setItem('voiceclip.meetingSource', source);
          setMeetingSource(source);
        }}>
          <option value="microphone">{dir === 'rtl' ? 'میکروفون' : 'Microphone'}</option>
          <option value="system">{dir === 'rtl' ? 'صدای کامپیوتر' : 'Computer audio'}</option>
          <option value="mixed">{dir === 'rtl' ? 'کامپیوتر + میکروفون' : 'Computer + microphone'}</option>
        </select>
      </label>
        <div className="actions meeting-controls">
          <select aria-label={dir === 'rtl' ? 'زبان جلسه' : 'Meeting language'}
            value={meetingLanguage} disabled={busy || meetingActive} onChange={event => {
              const value = event.target.value;
              if (value !== 'fa' && value !== 'en' && value !== 'both') return;
              try {
                localStorage.setItem('voiceclip.meetingLanguage', value);
                setMeetingLanguage(value);
              } catch (reason) { setError(String(reason)); }
            }}>
            <option value="fa">فارسی</option>
            <option value="en">English</option>
            <option value="both">{dir === 'rtl' ? 'فارسی و انگلیسی' : 'Persian and English'}</option>
          </select>
          <button className="primary record-action" disabled={!ready || busy || recording || fileBusy || repairingMeetings || meetingFinalizing || !model?.isInstalled}
            onClick={() => void run(async () => {
              if (meetingActive) {
                try {
                  setMeetingFolder(await invoke<string>('stop_meeting', { id: meetingId }));
                  const lines = await invoke<MeetingLine[]>('read_meeting_lines', {id: meetingId});
                  activeMeetingId.current = null;
                  setMeetingLines(lines);
                } finally {
                  activeMeetingId.current = null;
                  setMeetingActive(false);
                  setMeetingFinalizing(false);
                  void invoke<MeetingEntry[]>('list_meetings').then(setMeetingIds).catch(reason => setRecoveryError(String(reason)));
                }
              } else {
                meetingLifecycle.current.clear();
                setMeetingPaused(false);
                setMeetingLag({});
                setMeetingFaultSource('');
                setMeetingReserve(0);
                setMeetingFault('');
                setMeetingLines([]);
                setMeetingFolder('');
                setMeetingId('');
                setMeetingName('');
                setMeetingSaved('');
                const id = await invoke<string>('start_meeting', { source: meetingSource, language: meetingLanguage });
                const lifecycle = meetingLifecycle.current.get(id);
                activeMeetingId.current = lifecycle?.ended ? null : id;
                setMeetingId(id);
                setMeetingActive(!lifecycle);
                setMeetingFinalizing(!!lifecycle && !lifecycle.ended);
                if (lifecycle?.ended) {
                  if (lifecycle.error) setError(lifecycle.error);
                  if (lifecycle.folder) setMeetingFolder(lifecycle.folder);
                  setMeetingIds(await invoke<MeetingEntry[]>('list_meetings'));
                  setMeetingLines(await invoke<MeetingLine[]>('read_meeting_lines', { id }));
                }
              }
            })}>
            {meetingActive ? <Square size={16}/> : <Mic size={16}/>}
            {meetingActive ? (dir === 'rtl' ? 'پایان جلسه' : 'End meeting') : (dir === 'rtl' ? 'شروع جلسه' : 'Start meeting')}
          </button>
          {meetingActive && <button type="button" disabled={busy || meetingFinalizing}
            onClick={() => void run(async () => {
              const paused = !meetingPaused;
              await invoke('set_meeting_paused', { id: meetingId, paused });
              if (activeMeetingId.current === meetingId) setMeetingPaused(paused);
            })}>
            {meetingPaused ? <Play size={16}/> : <Pause size={16}/>}
            {meetingPaused ? (rtl ? 'ادامهٔ جلسه' : 'Resume meeting') : (rtl ? 'مکث جلسه' : 'Pause meeting')}
          </button>}
        </div>
        {meetingId && <MeetingTranscript key={meetingId + '-' + meetingOpenRevision} id={meetingId} lines={meetingLines} rtl={rtl}
          live={meetingActive} paused={meetingPaused} finalizing={meetingFinalizing} />}
        {meetingActive && !meetingPaused && inputWarnings(meetingId)}
        {meetingActive && !meetingPaused && !meetingFault && Object.entries(meetingLag).map(([source, code]) =>
          <p className="hint" role="status" key={source}>
            {source === 'system' ? (rtl ? 'رایانه' : 'Computer') : (rtl ? 'میکروفون' : 'Microphone')} ·
            {code === 'disconnected' ? (rtl ? ' تبدیل زنده قطع شد. ' : ' Live transcription disconnected. ') : ' '}
            {rtl ? 'صدا ذخیره می‌شود؛ بخشی از متن بعداً تکمیل می‌شود.' : 'Audio is being saved. Missing text will be retried after recording.'}
          </p>)}
        {meetingFault && <p className="hint error" role="alert">
          {meetingFaultSource && <bdi>{meetingFaultSource === 'system' ? (rtl ? 'صدای سیستم' : 'System audio') : (rtl ? 'میکروفون' : 'Microphone')} · </bdi>}
          {meetingFault === 'disk' ? (rtl ? 'فضای دیسک کافی نیست. ضبط متوقف شد.' : 'Low disk space stopped the recording.')
            : meetingFault === 'lost' ? (rtl ? 'بخشی از صوت به دیسک نرسید و قابل بازیابی نیست.' : 'Some audio never reached disk and cannot be restored.')
            : meetingFault === 'finalize' ? (rtl ? 'نهایی‌سازی جلسه ناموفق بود. فضای دیسک را بررسی و بازیابی را تکرار کنید.' : 'Finalization failed. Check disk space and retry recovery.')
            : meetingFault === 'repair' ? (rtl ? 'متن ناقص است. از فهرست بازیابی دوباره تلاش کنید.' : 'Incomplete transcript. Retry from the recovery list.')
            : (rtl ? 'خطای جدی در ذخیرهٔ صدا. ضبط متوقف شد.' : 'Audio recording failed. Capture stopped.')}
        </p>}
        </div>
        <aside className="meeting-card meeting-sidebar">
        <h2>{dir === 'rtl' ? 'ذخیره و بازیابی' : 'Save and recover'}</h2>
        {meetingSpace !== null && <p className="hint">
          {rtl ? 'فضای آزاد دیسک' : 'Free disk space'} · <bdi>{(meetingSpace / 1073741824).toFixed(1)} GiB</bdi>
          {' · '}{rtl ? 'ظرفیت تقریبی با فضای نهایی‌سازی' : 'Estimated capacity including WAV files'} · <bdi>{Math.floor(Math.max(0, meetingSpace - (meetingActive ? meetingReserve : 0)) / (16000 * 2 * (meetingSource === 'mixed' ? 6 : 2) * 60))}</bdi> {rtl ? 'دقیقه' : 'min'}
        </p>}
        {repairingMeetings && <p role="status">{rtl ? 'در حال بررسی و تکمیل متن جلسات قبلی…' : 'Checking and repairing past meeting transcripts…'}</p>}
        {repairId && <button type="button" onClick={() => {
          void invoke('cancel_meeting_repair', { id: repairId }).catch(reason => setRecoveryError(String(reason)));
        }}>{rtl ? 'توقف ترمیم' : 'Stop repair'} · <bdi>{repairId.slice(0, 8)}</bdi></button>}
        {recoveryError && <p className="error" role="alert">{recoveryError}</p>}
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
          <select disabled={busy || repairingMeetings || meetingFinalizing} value="" onChange={event => {
            const id = event.target.value;
            if (!id) return;
            void run(async () => {
              let lines: MeetingLine[];
              try {
                const recovered = await invoke<[string, MeetingLine[]]>('recover_meeting', { id });
                lines = recovered[1];
                setMeetingFolder(recovered[0]);
                setRecoveryError('');
              } catch (reason) {
                // Recovery can fail even though the separate notes file is intact.
                lines = await invoke<MeetingLine[]>('read_meeting_lines', { id }).catch(() => []);
                setMeetingFolder('');
                setRecoveryError((rtl ? 'ترمیم کامل نشد. یادداشت‌ها جداگانه خوانده می‌شوند. ' :
                  'Repair incomplete. Notes are loaded independently. ') + String(reason));
              }
              setMeetingFault('');
              void invoke<MeetingEntry[]>('list_meetings').then(setMeetingIds).catch(reason => setRecoveryError(String(reason)));
              setMeetingLines(lines);
              meetingLifecycle.current.clear();
              setMeetingId(id);
              setMeetingOpenRevision(n => n + 1);
              setMeetingName(meetingIds.find(entry => entry.id === id)?.title ?? '');
              setMeetingSaved('');
            });
          }}>
            <option value="">—</option>
            {meetingIds.map(({ id, title, incomplete, audio_incomplete }, index) => <option key={id} value={id}>
              {title || (index + 1) + " · " + id.slice(0, 8)}{incomplete ? (repairingMeetings ? (rtl ? ' · در انتظار ترمیم' : ' · Pending repair') : (rtl ? ' · ناقص، تلاش مجدد' : ' · Incomplete, retry')) : (rtl ? ' · متن نهایی' : ' · Final transcript')}
              {audio_incomplete ? (rtl ? ' · صدای ناقص' : ' · Audio incomplete') : ''}
            </option>)}
          </select>
        </label>}
        {!meetingActive && meetingIds.length > 0 && <details className="meeting-history-delete">
          <summary>{rtl ? 'حذف جلسات ذخیره‌شده' : 'Delete saved meetings'}</summary>
          {meetingIds.map(({ id, title }) => <label key={id} className="check">
            <input type="checkbox" checked={selectedMeetings.includes(id)} onChange={event => {
              const checked = event.target.checked;
              setSelectedMeetings(current => checked ? [...current, id] : current.filter(value => value !== id));
            }} /><bdi>{title || id.slice(0, 8)}</bdi>
          </label>)}
          <button type="button" disabled={busy || !selectedMeetings.length} onClick={() => {
            if (!window.confirm(rtl ? 'نسخه‌های ذخیره‌شدهٔ جلسات انتخاب‌شده حذف شوند؟' : 'Delete the selected saved meetings?')) return;
            void run(async () => {
              try {
                await invoke('delete_meetings', { ids: selectedMeetings });
              } finally {
                const remaining = await invoke<MeetingEntry[]>('list_meetings');
                setMeetingIds(remaining);
                setSelectedMeetings([]);
                if (!remaining.some(entry => entry.id === meetingId)) {
                  setMeetingId(''); setMeetingFolder(''); setMeetingLines([]); setMeetingName(''); setMeetingSaved('');
                }
              }
            });
          }}><Trash2 size={14} /> {rtl ? 'حذف انتخاب‌شده‌ها' : 'Delete selected'}</button>
        </details>}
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
      <span className={recording ? 'status live' : 'status'}><i />{phase === 'paused' ? (rtl ? 'ضبط در مکث است' : 'Recording paused') : phase === 'recording' ? t('vcRecording') : phase === 'processing' ? t('vcProcessing') : t('vcReady')}</span>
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
        <button disabled={!text.trim()} aria-expanded={review} onClick={() => setReview(value => !value)}>
          {dir === 'rtl' ? 'اصلاح نگارشی' : 'Writing corrections'}
        </button>
        </div>
      </div>
      <textarea ref={area} aria-label={t('vcTagline')} dir={rec?.languageMode === 'en' ? 'ltr' : 'rtl'} value={text}
        onCompositionStart={() => { composing.current = true; }} onCompositionEnd={() => { composing.current = false; }}
        onChange={event => { writeEditor(event.target.value); setBeforeCorrection(null); }}
        placeholder={dir === 'rtl' ? 'متن ضبط اینجا نمایش داده می‌شود' : 'Your transcript appears here'} />
      {recording && liveFragment && <div className="review-preview">
        <small>{rtl ? 'پیش‌نمایش موقت گفتار' : 'Live speech preview'}</small>
        <p dir="auto">{liveFragment}</p>
      </div>}
      {pendingInsertion && <div className="review-panel">
        <p dir="auto">{pendingInsertion}</p>
        <button type="button" disabled={recording} onClick={() => {
          const current = textRef.current;
          const start = area.current?.selectionStart ?? current.length;
          writeEditor(current.slice(0, start) + pendingInsertion + current.slice(start));
          setPendingInsertion(''); setBeforeCorrection(null);
        }}>{dir === 'rtl' ? 'درج متن ضبط‌شده' : 'Insert recorded text'}</button>
      </div>}
      {review && <div className="review-panel">
        <label>{rtl ? 'ارقام' : 'Digits'} <select value={numberStyle} onChange={event =>
          setNumberStyle(event.target.value as typeof numberStyle)}>
          <option value="keep">{rtl ? 'بدون تغییر' : 'Keep unchanged'}</option>
          <option value="latin">{rtl ? 'لاتین' : 'Latin'}</option>
          <option value="persian">{rtl ? 'فارسی' : 'Persian'}</option>
        </select></label>
        <label><input type="checkbox" checked={reviewFillers} onChange={event => setReviewFillers(event.target.checked)} />
          {rtl ? 'پیشنهاد حذف تکیه‌کلام‌ها' : 'Suggest removing fillers'}</label>
        {corrections.length === 0 && <p>{dir === 'rtl' ? 'موردی برای اصلاح پیدا نشد.' : 'No corrections found.'}</p>}
        {corrections.length > 0 && <div className="review-preview" dir="auto">
          {corrections.map(({ start, end, replacement, confirm }, index) => <span key={start}>
            {text.slice(index ? corrections[index - 1].end : 0, start)}
            <button className="review-suggestion" title={dir === 'rtl' ? `جایگزینی با «${replacement}»` : `Replace with “${replacement}”`}
              onClick={() => {
                if (confirm && !window.confirm(rtl ? 'این تکیه‌کلام حذف شود؟' : 'Remove this filler?')) return;
                applyCorrections([{ start, end, replacement }]);
              }}><u>{text.slice(start, end)}</u><small> → {replacement || (rtl ? 'حذف' : 'Remove')}</small></button>
            <button type="button" className="review-suggestion" aria-label={rtl ? 'رد این پیشنهاد' : 'Dismiss this suggestion'}
              onClick={() => {
                if (textRef.current !== text || composing.current) return;
                setDismissedCorrections(current => ({
                  text, starts: [...(current.text === text ? current.starts : []), start],
                }));
              }}>×</button>
          </span>)}
          {text.slice(corrections[corrections.length - 1].end)}
        </div>}
        {safeCorrections.length > 0 && <button type="button" onClick={() => applyCorrections(safeCorrections)}>
          {rtl ? 'اعمال همهٔ اصلاحات مطمئن' : 'Apply all safe corrections'}
        </button>}
        {beforeCorrection?.expected === text && <button type="button" onClick={() => {
          if (beforeCorrection?.expected === textRef.current) applyCorrections(beforeCorrection.inverse, true);
        }}>{dir === 'rtl' ? 'بازگرداندن آخرین اصلاح' : 'Undo last correction'}</button>}
      </div>}
      <div className="actions">
        <button className={canPause ? 'primary stop record-action' : 'primary record-action'} disabled={meetingActive || !ready || busy || phase === 'processing' || (!recording && !model?.isInstalled)} onClick={() => void action()}
          aria-label={canPause ? t('vcStop') : t('vcStart')} title={canPause ? t('vcStop') : t('vcStart')}>
          {canPause ? <Square size={18} fill="currentColor" /> : <Mic size={19} />}<span>{canPause ? t('vcStop') : t('vcStart')}</span>
        </button>
        {canPause && <button className="icon-action" type="button" disabled={busy} onClick={togglePause}
          title={pauseLabel} aria-label={pauseLabel}>{phase === 'paused' ? <Play size={18} /> : <Pause size={18} />}</button>}
        <button className="icon-action" disabled={recording || busy || !text.trim()} title={t('vcCopy')} aria-label={t('vcCopy')} onClick={() => void run(async () => { await invoke('copy_text', {text}); setNotice(t('vcCopied')); })}><Copy size={18} /></button>
        <button className="icon-action" disabled={!recording || busy || phase === 'processing'} title={t('vcCancel')} aria-label={t('vcCancel')} onClick={() => void cancel()}><X size={19} /></button>
        <button className="clear-text" title={clearLabel} aria-label={clearLabel}
          disabled={recording || busy || !text}
          onClick={() => { session.current = null; writeEditor(''); setBeforeCorrection(null); setNotice(''); setError(''); setPhase('idle'); }}>
          <Trash2 size={17} aria-hidden="true" />
        </button>
        <div className="meter" aria-hidden="true"><span style={{width: `${meter * 100}%`}} /></div>
      </div>
      {phase === 'recording' && inputWarnings(session.current)}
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
                setSettingsSection('audio');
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
            if (queueReady) enqueueAudioFiles(event.dataTransfer.files);
          }}>
            <div className="audio-queue-toolbar">
              <label>{rtl ? 'زبان پیش‌فرض فایل‌ها' : 'Default file language'} <select
                value={fileLanguage ?? (rec?.languageMode === 'en' || rec?.languageMode === 'fa,en' ? rec.languageMode : 'fa')}
                onChange={event => setFileLanguage(event.target.value as FileLanguage)}>
                <option value="fa">فارسی</option><option value="en">English</option>
                <option value="fa,en">{rtl ? 'هر دو' : 'Both'}</option>
              </select></label>
              <button className="primary" type="button" disabled={!queueReady} onClick={() => filePicker.current?.click()}>
                <Plus size={16} aria-hidden="true" />{rtl ? 'افزودن فایل' : 'Add files'}
              </button>
              <button type="button" disabled={!canRunAudio || runnableRows.length === 0}
                onClick={() => scheduleAudioRows(runnableRows.map(row => row.id))}>
                <Play size={14} aria-hidden="true" />{rtl ? 'تبدیل همه' : 'Convert all'}
              </button>
              <button type="button" disabled={!queueReady} onClick={() => setQueuePaused(current => !current)}>
                {queuePaused ? (rtl ? 'ادامهٔ صف' : 'Resume queue') : (rtl ? 'مکث صف' : 'Pause queue')}
              </button>
              <button type="button" onClick={() => {
                if (exportFolder) setExportFolder(null);
                else void invoke<string | null>('choose_audio_export_folder').then(setExportFolder)
                  .catch(reason => setFileError(String(reason)));
              }}>{exportFolder ? (rtl ? 'خاموش‌کردن خروجی خودکار' : 'Disable automatic export')
                : (rtl ? 'پوشهٔ خروجی خودکار' : 'Automatic export folder')}</button>
              {selectedRows.some(row => row.status === 'done') && <button type="button" disabled={batchExporting}
                onClick={() => void exportSelected(selectedRows.filter(row => row.status === 'done').map(row => row.id))}>
                {rtl ? 'خروجی متن‌های انتخاب‌شده' : 'Export selected transcripts'}
              </button>}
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
            <p className="hint">{rtl
              ? 'برای بازیابی صف، یک کپی محلی از فایل‌ها نگهداری می‌شود. مکث صف پس از پایان فایل جاری اعمال می‌شود. حداکثر ۱۰۰ فایل.'
              : 'Local copies keep the queue available after restart. Pausing takes effect after the current file. Up to 100 files.'}</p>
            {queueStorageError && <p className="error" role="alert">{rtl ? 'ذخیرهٔ صف ممکن نشد' : 'Could not save queue'}: {queueStorageError}</p>}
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
                  <th scope="col">{rtl ? 'زبان' : 'Language'}</th>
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
                      <td><select value={row.language} disabled={active || row.status === 'queued' || row.status === 'done'}
                        aria-label={rtl ? `زبان ${row.file.name}` : `Language for ${row.file.name}`}
                        onChange={event => {
                          const language = event.target.value as FileLanguage;
                          setAudioQueue(rows => rows.map(item => item.id === row.id ? { ...item, language } : item));
                        }}>
                        <option value="fa">فارسی</option><option value="en">English</option>
                        <option value="fa,en">{rtl ? 'هر دو' : 'Both'}</option>
                      </select></td>
                      <td>
                        <span className="audio-queue-status" data-status={row.status} role={active ? 'status' : undefined}>
                          {cancelling ? (rtl ? 'در حال لغو…' : 'Cancelling…') : active
                            ? (filePaused ? (rtl ? 'مکث' : 'Paused') : fileStages[fileStage][rtl ? 0 : 1])
                            : audioStatuses[row.status]}
                        </span>
                        {(active || row.status === 'done') && <bdi className="file-percent" dir="ltr">
                          {active ? Math.min(99, Math.round((fileProgress ?? 0) * 100)) : 100}%
                        </bdi>}
                        {active && !filePaused && !cancelling && fileStage === 'speech' && eta !== null && <small>{rtl ? `حدود ${eta} ثانیه` : `About ${eta}s`}</small>}
                        {active && <progress aria-label={rtl ? 'پیشرفت تبدیل' : 'Transcription progress'} max={1} value={fileProgress ?? undefined} />}
                        {row.message && <small className="audio-queue-error" role="alert">{row.message}</small>}
                      </td>
                      <td><div className="audio-queue-actions">
                        {active && nativeFileActive && <button type="button" disabled={cancelling}
                          onClick={() => void toggleFilePause()}>{filePaused ? (rtl ? 'ادامه' : 'Resume') : (rtl ? 'مکث' : 'Pause')}</button>}
                        {(active || row.status === 'queued') && <button type="button" disabled={cancelling}
                          onClick={() => active ? cancelAudioFile() : updateAudioRow(row.id, 'cancelled')}>{t('vcCancel')}</button>}
                        {row.status === 'done' && fileHistory.some(draft => draft.id === row.id) && <button type="button" onClick={() => {
                          setFileStatus(''); void transcripts.open(row.id);
                        }}>{rtl ? 'باز کردن متن' : 'Open transcript'}</button>}
                        {(row.status === 'pending' || row.status === 'failed' || row.status === 'cancelled') &&
                          <button type="button" disabled={!canRunAudio} onClick={() => scheduleAudioRows([row.id])}>
                            {row.status === 'pending' ? (rtl ? 'تبدیل' : 'Convert') : (rtl ? 'تلاش دوباره' : 'Retry')}
                          </button>}
                        {!active && <button type="button" disabled={audioQueue[0]?.id === row.id}
                          onClick={() => setAudioQueue(current => {
                            const index = current.findIndex(item => item.id === row.id);
                            if (index <= 0 || current[index - 1].status === 'processing') return current;
                            const next = [...current];
                            [next[index - 1], next[index]] = [next[index], next[index - 1]];
                            return next;
                          })} aria-label={rtl ? 'افزایش اولویت' : 'Move up'}>↑</button>}
                        <button type="button" onClick={() => removeAudioRows([row.id])}
                          aria-label={rtl ? `حذف ${row.file.name}` : `Remove ${row.file.name}`}><Trash2 size={14} aria-hidden="true" /></button>
                      </div></td>
                      <td><bdi>{extension?.toUpperCase() ?? '—'}</bdi></td>
                      <td><bdi>{(row.file.size / 1048576).toFixed(2)} MiB</bdi></td>
                    </tr>;
                  })}
                  {audioQueue.length === 0 && <tr><td colSpan={7}>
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
            <p className="audio-queue-limit">{rtl
              ? `MP3، M4A با کدک AAC یا ALAC و WAV شانزده‌بیتی تا ${limits.maxMib} مگابایت و ${limits.maxMinutes} دقیقه. سایر فرمت‌ها تا ${Math.min(limits.maxMib, maxWebAudioMib)} مگابایت و ${Math.min(limits.maxMinutes, maxWebAudioMinutes)} دقیقه.`
              : `MP3, AAC or ALAC in M4A, and 16-bit PCM WAV up to ${limits.maxMib} MiB and ${limits.maxMinutes} minutes. Other formats up to ${Math.min(limits.maxMib, maxWebAudioMib)} MiB and ${Math.min(limits.maxMinutes, maxWebAudioMinutes)} minutes.`}</p>
          </div>
          <div className="audio-file-feedback">
            {fileCancelling && !audioQueue.some(row => row.status === 'processing') &&
              <p role="status">{rtl ? 'در حال لغو…' : 'Cancelling…'}</p>}
            {fileError && <p className="error" role="alert">{fileError}</p>}
            {fileStatus && <p role="status">{fileStatus}</p>}
          </div>
          {fileDraft && <div className="audio-transcript">
            {view === 'file' && <TranscriptPlayer key={fileDraft.id} id={fileDraft.id} rtl={rtl}
              file={audioQueue.find(row => row.id === fileDraft.id)?.file} />}
            <label htmlFor="audio-transcript-text">{dir === 'rtl' ? 'متن فایل صوتی' : 'Audio transcript'}</label>
            <bdi className="audio-transcript-name">{fileDraft.name}</bdi>
            <textarea id="audio-transcript-text" dir="auto" value={fileDraft.text} onChange={event => {
              transcripts.store({ ...fileDraft, text: event.target.value, updatedAt: Date.now() }, true);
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
                const current = textRef.current;
                writeEditor(current.trim() ? current + '\n\n' + fileDraft.text : fileDraft.text);
                setBeforeCorrection(null);
                setBeforeCorrection(null); navigate('editor');
              }}>{dir === 'rtl' ? 'افزودن متن به ویرایشگر' : 'Add transcript to editor'}</button>
            </div>
          </div>}
          {transcripts.warning && <p role="status">{rtl ? 'بخشی از تاریخچهٔ قدیمی خوانده نشد. نسخهٔ قبلی حفظ شده است.' : 'Some legacy history could not be read. The original copy was retained.'}</p>}
          {transcripts.error && <p className="error" role="alert">{transcripts.error}</p>}
          {transcripts.unsaved > 0 && <p role="status">
            {transcripts.failed ? (rtl ? 'متن ذخیره نشده است. می‌توانید خروجی بگیرید یا دوباره تلاش کنید.' : 'The draft is unsaved. You can export it or retry.') : (rtl ? 'در حال ذخیره…' : 'Saving…')}
            {transcripts.failed && <button type="button" onClick={() => void transcripts.flushAll()}>{rtl ? 'تلاش دوباره' : 'Retry'}</button>}
          </p>}
          {fileHistory.length > 0 && <div className="audio-transcript-history">
            <h2>{dir === 'rtl' ? 'تاریخچهٔ فایل‌های صوتی' : 'Audio file history'}</h2>
            <ul>{fileHistory.map(row => <li key={row.id}><button type="button" aria-pressed={fileDraft?.id === row.id}
              onClick={() => { setFileStatus(''); void transcripts.open(row.id); }}>
              <bdi>{row.name}</bdi><time dateTime={new Date(row.updatedAt).toISOString()}>
                {new Date(row.updatedAt).toLocaleString(dir === 'rtl' ? 'fa-IR' : 'en', { dateStyle: 'medium', timeStyle: 'short' })}
              </time>
            </button><button className="audio-transcript-delete" type="button" aria-label={rtl ? `حذف متن ${row.name}` : `Delete transcript ${row.name}`}
              onClick={() => {
                if (window.confirm(rtl ? 'این متن از تاریخچه حذف شود؟' : 'Delete this transcript from history?')) void transcripts.remove(row.id);
              }}><Trash2 size={14} aria-hidden="true" /></button></li>)}</ul>
          </div>}
        </section>
        <section className="desktop-settings" hidden={view !== 'settings'}><h1>{t('vcSettings')}</h1>
          {view === 'settings' && error && <p className="error" role="alert">{error}</p>}
          {view === 'settings' && notice && <p className="notice" role="status">{notice}</p>}
          {view === 'settings' && quick && !quick.enabled && <p className="error" role="alert">{t('vcShortcutDisabled')}</p>}
          <div className="settings-layout">
          <nav className="settings-rail" aria-label={rtl ? 'بخش‌های تنظیمات' : 'Settings sections'} dir="ltr">
            {([
              ['general', Globe, rtl ? 'عمومی' : 'General'],
              ['audio', FileAudio, rtl ? 'فایل صوتی' : 'Audio files'],
              ['dictation', Keyboard, rtl ? 'دیکتهٔ سریع' : 'Quick dictation'],
              ['capsule', AudioLines, rtl ? 'کپسول شناور' : 'Floating capsule'],
              ['language', Languages, rtl ? 'زبان' : 'Language'],
              ['microphone', Mic, rtl ? 'میکروفون' : 'Microphone'],
              ['models', Cpu, rtl ? 'مدل‌های گفتاری' : 'Speech models'],
              ['performance', Gauge, rtl ? 'عملکرد و پردازش' : 'Performance and processing'],
              ['appearance', Palette, rtl ? 'ظاهر' : 'Appearance'],
              ['history', FolderClock, rtl ? 'تاریخچه و پوشه‌ها' : 'History and folders'],
              ...(!developmentPreview ? [['updates', Download, rtl ? 'به‌روزرسانی' : 'Updates'] as const] : []),
            ] as const).map(([id, Icon, title]) => <button key={id} type="button" title={title}
              aria-label={title} aria-current={settingsSection === id ? 'page' : undefined}
              onClick={event => {
                setSettingsSection(id);
                event.currentTarget.closest('.desktop-settings')?.scrollTo({ top: 0 });
              }}><Icon size={19} /></button>)}
          </nav>
          <div className="settings-content" dir={dir}>
          <div className="settings-card" hidden={settingsSection !== 'general'}>
            <h2>{rtl ? 'عمومی' : 'General'}</h2>
            <div className="settings">
              <label htmlFor="interface-language">{rtl ? 'زبان برنامه' : 'App language'}</label>
              <select id="interface-language" value={language}
                onChange={event => setLanguage(event.target.value as 'fa' | 'en')}>
                <option value="fa">فارسی</option>
                <option value="en">English</option>
              </select>
            </div>
          </div>
          <div className="settings-card" hidden={settingsSection !== 'audio'}><h2>{rtl ? 'محدودیت‌های فایل صوتی' : 'Audio file limits'}</h2>
          <form className="settings" onSubmit={event => {
            event.preventDefault();
            void run(async () => {
              const saved = await invoke<AudioFileLimits>('save_audio_file_limits', { limits: limitsDraft });
              setLimits(saved); setLimitsDraft(saved); setLimitsReady(true); setNotice(t('vcSettingsSaved'));
            });
          }}>
            <label>{dir === 'rtl' ? 'حداکثر حجم فایل صوتی (مگابایت)' : 'Maximum audio file size (MiB)'}
              <input ref={sizeInput} type="number" min={1} max={512} step={1} required disabled={fileBusy || busy}
                value={limitsDraft.maxMib || ''} onChange={e => setLimitsDraft(draft => ({ ...draft, maxMib: Number(e.target.value) }))} />
            </label>
            <label>{dir === 'rtl' ? 'حداکثر مدت فایل صوتی (دقیقه)' : 'Maximum audio duration (minutes)'}
              <input type="number" min={1} max={60} step={1} required disabled={fileBusy || busy}
                value={limitsDraft.maxMinutes || ''} onChange={e => setLimitsDraft(draft => ({ ...draft, maxMinutes: Number(e.target.value) }))} />
            </label>
            <button disabled={fileBusy || busy}>{dir === 'rtl' ? 'ذخیره سقف فایل صوتی' : 'Save audio limits'}</button>
          </form></div>
          <div className="settings-card" hidden={settingsSection !== 'dictation'}><h2>{rtl ? 'دیکتهٔ سریع' : 'Quick dictation'}</h2>
          <div className="settings">
            <label>{t('vcShortcut')}<input ref={shortcutInput} dir="ltr" value={shortcut} readOnly aria-describedby="shortcut-note"
              disabled={recording || busy}
              onFocus={() => void invoke('set_shortcut_capture', { enabled: true }).catch(reason => setError(String(reason)))}
              onBlur={() => void invoke('set_shortcut_capture', { enabled: false }).catch(reason => setError(String(reason)))}
              onKeyDown={event => {
                if (event.code === 'Tab' && !event.ctrlKey && !event.altKey && !event.metaKey) return;
                event.preventDefault();
                event.stopPropagation();
                const captured = captureShortcut(event);
                setShortcut(captured.value);
                setShortcutComplete(captured.complete);
              }} /></label>
            <label className="check"><input type="checkbox" checked={quick?.enabled || false}
              disabled={!quick || busy || recording} onChange={event => setQuick(current => current && ({ ...current, enabled: event.target.checked }))} />
              {rtl ? 'فعال‌کردن میان‌بر سراسری' : 'Enable global shortcut'}</label>
            <p className="hint" id="shortcut-note">{rtl
              ? 'روی کادر کلیک کنید و کلیدها را بزنید. برای کاهش تداخل با میان‌برهای ویندوز، Ctrl + Shift و یک حرف را امتحان کنید. ترکیب را با دکمهٔ ذخیره ثبت کنید.'
              : 'Focus the field and press your keys. Try Ctrl + Shift and a letter to reduce conflicts with Windows shortcuts. Select Save to register it.'}</p>
            <label className="check"><input type="checkbox" checked={quick?.autoPaste || false} disabled={recording || busy || !quick} onChange={event => setQuick(q => q && ({...q, autoPaste: event.target.checked}))} />{rtl ? 'چسباندن خودکار در حالت فشردن دوباره' : 'Automatically paste in press-to-toggle mode'}</label>
            <button disabled={recording || busy || !quick || (quick.enabled && !shortcutComplete)} onClick={() => void run(async () => {
              if (!quick) return;
              const updated = await invoke<QuickDictationSettings>('update_quick_dictation_settings', {settings: {...quick, shortcut: shortcutComplete ? shortcut : quick.shortcut}});
              setQuick(updated); await emit('voiceclip://settings'); setNotice(t('vcSettingsSaved'));
            })}>{t('vcSave')}</button>
          </div></div>
          <div className="settings-card" hidden={settingsSection !== 'dictation'}>
            <PersonalDictionary rtl={rtl} active={view === 'settings' && settingsSection === 'dictation'} />
            <VoiceActions rtl={rtl} active={view === 'settings' && settingsSection === 'dictation'} />
          </div>
          <div className="settings-card" hidden={settingsSection !== 'capsule'}>
            <h2>{rtl ? 'کپسول شناور' : 'Floating capsule'}</h2>
            <div className="settings">
              <h3>{rtl ? 'روش استفاده از کپسول' : 'Capsule controls'}</h3>
            <label>{rtl ? 'روش شروع و توقف' : 'Recording control'}
              <select value={quick?.mode ?? 'toggle'} disabled={!quick || busy || recording}
                onChange={event => {
                  const mode = event.target.value as QuickDictationSettings['mode'];
                  setQuick(current => current && ({ ...current, mode }));
                }}>
                <option value="toggle">{rtl ? 'یک‌بار برای شروع، دوباره برای توقف' : 'Press to start, press again to stop'}</option>
                <option value="pushToTalk">{rtl ? 'نگه‌داشتن میان‌بر برای ضبط' : 'Hold shortcut to record'}</option>
              </select>
            </label>
              <p className="hint">{rtl
                ? 'در حالت واکی‌تاکی، با رها کردن میان‌بر متن در محل نشانگر برنامهٔ مقصد چسبانده می‌شود.'
                : 'In hold-to-talk mode, releasing the shortcut pastes the text at the cursor in the target app.'}</p>
              <button type="button" disabled={!quick || busy || recording} onClick={() => void run(async () => {
                if (!quick) return;
                const saved = await invoke<QuickDictationSettings>('get_quick_dictation_settings');
                const updated = await invoke<QuickDictationSettings>('update_quick_dictation_settings', {
                  settings: { ...saved, mode: quick.mode },
                });
                setQuick(updated);
                await emit('voiceclip://settings');
                setNotice(t('vcSettingsSaved'));
              })}>{t('vcSave')}</button>
            </div>
            <div className="capsule-settings-preview" style={{ zoom: capsule.scale / 100 }}>
              <span className="capsule-sample" style={{ background: `color-mix(in srgb, var(--cream) ${capsule.opacity}%, transparent)` }}>
                <X size={15} />{capsule.wave ? <AudioLines size={17} /> : <Mic size={16} />}
                {!!capsule.time && <time dir="ltr">00:42</time>}
                <Square size={13} />
                {!!capsule.caption && <span>{rtl ? 'پیش‌نمایش متن' : 'Transcript preview'}</span>}
              </span>
              {!!capsule.language && <span className="capsule-language" dir="ltr">FA</span>}
            </div>
            <div className="capsule-options">
            {([
              ['wave', 'موج صدا', 'Audio waveform'], ['time', 'زمان ضبط', 'Recording time'],
              ['caption', 'متن زنده', 'Live caption'], ['language', 'نشانگر زبان', 'Language indicator'],
              ['locked', 'قفل موقعیت', 'Lock position'],
            ] as const).map(([key, fa, en]) => <label key={key}>
              <input type="checkbox" checked={!!capsule[key]} disabled={capsuleSaving}
                onChange={event => void saveCapsule([key], Number(event.target.checked))} />{rtl ? fa : en}
            </label>)}
            </div>
            <div className="capsule-fields">
            <label>{rtl ? 'اندازه' : 'Size'}
              <select value={capsule.scale} disabled={capsuleSaving} onChange={event => void saveCapsule(['scale'], Number(event.target.value))}>
                {[85, 100, 115].map(value => <option key={value} value={value}>{value}%</option>)}
              </select>
            </label>
            <label>{rtl ? 'شفافیت زمینه' : 'Background opacity'}
              <select value={capsule.opacity} disabled={capsuleSaving} onChange={event => void saveCapsule(['opacity'], Number(event.target.value))}>
                {[60, 65, 70, 75, 80, 85, 90, 95, 100].map(value => <option key={value} value={value}>{value}%</option>)}
              </select>
            </label>
            </div>
            <div className="capsule-resets">
            <button type="button" disabled={capsuleSaving} onClick={() => void run(() => invoke('reset_dictation_position'))}>
              {rtl ? 'بازنشانی محل' : 'Reset position'}
            </button>
            <button type="button" disabled={capsuleSaving} onClick={() => void saveCapsule(['wave', 'time', 'caption', 'language', 'scale', 'opacity'])}>
              {rtl ? 'بازنشانی ظاهر' : 'Reset appearance'}
            </button>
            </div>
          </div>
          <div className="settings-card" hidden={settingsSection !== 'language'}><h2>{rtl ? 'زبان پیش‌فرض و فرمان‌ها' : 'Language and voice commands'}</h2>
          <div className="settings">
            <select aria-label={dir === 'rtl' ? 'زبان پیش‌فرض' : 'Default language'} value={rec?.languageMode ?? 'fa'}
              disabled={!rec || busy || recording} onChange={event => void saveLanguage(event.target.value as RecognitionSettings['languageMode'])}>
              <option value="fa">فارسی</option><option value="en">English</option>
              <option value="fa,en">{dir === 'rtl' ? 'فارسی و انگلیسی' : 'Persian and English'}</option>
            </select>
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
          </div></div>
          <div className="settings-card" hidden={settingsSection !== 'microphone'}><h2>{t('vcMicrophone')}</h2>
          <div className="settings">
            <label>{t('vcMicrophone')}<select value={device} disabled={recording || busy} onChange={event => {
              const id = event.target.value; void run(async () => { await invoke('select_input_device', {deviceName: id || null}); setDevice(id); });
            }}><option value="">{t('vcDefaultMic')}</option>{devices.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}</select></label>
          </div></div>
          {settingsSection === 'performance' && <PerformanceSettings rtl={rtl}/>}
          <div className="settings-card" hidden={settingsSection !== 'models'}><h2>{rtl ? 'مدل‌های گفتاری' : 'Speech models'}</h2>
          <div className="settings">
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
          </div></div>
          <div className="settings-card" hidden={settingsSection !== 'appearance'}><h2>{rtl ? 'ظاهر' : 'Appearance'}</h2>
            <div className="settings theme-settings">
              {palette.map(({ key, value, fa, en }) => <label key={key}>
                <span>{rtl ? fa : en}</span>
                <input type="color" value={theme.values[key] ?? value}
                  onChange={event => theme.save({ ...theme.values, [key]: event.target.value })} />
              </label>)}
              <button type="button" onClick={() => theme.save({})}>{rtl ? 'بازنشانی رنگ‌ها' : 'Reset colors'}</button>
            </div>
          </div>
          <div className="settings-card" hidden={settingsSection !== 'history'}><h2>{rtl ? 'تاریخچه و پوشه‌ها' : 'History and folders'}</h2>
            <form className="settings" onSubmit={event => {
              event.preventDefault();
              void run(async () => {
                try { await invoke('set_history_limit', { limit: historyLimit }); }
                catch (reason) { setHistoryLimit(await invoke<number>('get_history_limit')); throw reason; }
                setNotice(t('vcSettingsSaved'));
              });
            }}>
              {historySizes && <small>{rtl ? 'حجم صداهای تاریخچه' : 'History audio'} <bdi>{(historySizes[0]/1048576).toFixed(2)} MiB</bdi>
                {' · '}{rtl ? 'سطل' : 'Trash'} <bdi>{(historySizes[1]/1048576).toFixed(2)} MiB</bdi></small>}
              <label>{rtl ? 'تعداد ضبط‌ها در هر صفحه' : 'Recordings per page'}
                <input type="number" min={1} max={10000} required value={historyLimit || ''}
                  onChange={event => setHistoryLimit(Number(event.target.value))} />
              </label>
              <button type="submit" disabled={busy}>{t('vcSave')}</button>
              <div className="actions">
                <button type="button" onClick={() => void run(() => invoke('open_recordings_folder'))}>
                  {rtl ? 'باز کردن پوشهٔ ضبط‌ها' : 'Open recordings folder'}</button>
                <button type="button" onClick={() => void run(() => invoke('open_meetings_folder'))}>
                  {rtl ? 'باز کردن پوشهٔ جلسات' : 'Open meetings folder'}</button>
              </div>
            </form>
          </div>
          {!developmentPreview && <div className="settings-card update-settings" hidden={settingsSection !== 'updates'}>
            <h2>{rtl ? 'به‌روزرسانی برنامه' : 'App updates'}</h2>
            <AppUpdates rtl={rtl} version={version} blocked={recording || busy || meetingActive || fileBusy} onAvailable={setUpdateAvailable} />
          </div>}
          </div>
          </div>
        </section><div className="history-view" hidden={view !== 'history'}><RecentRecordings onSizes={setHistorySizes} rtl={dir === 'rtl'} disabled={recording || fileBusy || busy}
            onInsert={value => {
              const current = textRef.current;
              writeEditor(current.trim() ? current + '\n\n' + value : value);
              setBeforeCorrection(null);
              navigate('editor');
            }} />
        </div>
      </>}
    </section>
    <footer>{version && <bdi>VoiceClip {version}</bdi>}</footer>
  </main>;
}
import { RecentRecordings } from './RecentRecordings';
