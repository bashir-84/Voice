import React, { useState, useEffect, useRef } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import {
  Mic,
  Square,
  X,
  Copy,
  Check,
  Sparkles,
  Undo2,
  Loader2,
  AlertCircle,
  Save,
  RotateCcw,
} from 'lucide-react';
import {
  AudioLevelPayload,
  CommitEventPayload,
  ExecutionMode,
  ExecutionModePayload,
  PartialEventPayload,
  StatusEventPayload,
  WordItem,
} from '../../types/asr';
import { wordsToPlainString } from '../../utils/exportFormats';
import { formatPersianTranscript } from '../../utils/persianTypography';
import {
  mergeCommittedWords,
  filterUncommittedWords,
  deduplicateConsecutiveSentences,
} from '../../utils/wordDeduplication';
import { useLanguage } from '../../i18n/LanguageContext';

interface MobileDictationSheetProps {
  isOpen: boolean;
  onClose: () => void;
  audioLevel: AudioLevelPayload;
  onSaved?: () => void;
}

export const MobileDictationSheet: React.FC<MobileDictationSheetProps> = ({
  isOpen,
  onClose,
  audioLevel,
  onSaved,
}) => {
  const { language, t } = useLanguage();
  const [isRecording, setIsRecording] = useState(false);
  const [isTranscribingOnline, setIsTranscribingOnline] = useState(false);
  const [isRefiningGemini, setIsRefiningGemini] = useState(false);
  const [transcriptText, setTranscriptText] = useState('');
  const [rawTextBeforeAi, setRawTextBeforeAi] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [saved, setSaved] = useState(false);
  const [recordingSeconds, setRecordingSeconds] = useState(0);
  const [execMode, setExecMode] = useState<ExecutionMode>('offline');
  const [hasGeminiKey, setHasGeminiKey] = useState(false);

  const committedRef = useRef<WordItem[]>([]);
  const openRef = useRef<WordItem[]>([]);
  const tailRef = useRef<WordItem[]>([]);
  const isUserEditingRef = useRef(false);
  const startTimeRef = useRef<number | null>(null);

  const rebuildTranscript = () => {
    if (isUserEditingRef.current) return;
    const cleanOpen = filterUncommittedWords(openRef.current, committedRef.current);
    const cleanTail = filterUncommittedWords(tailRef.current, committedRef.current, cleanOpen);
    const all = [...committedRef.current, ...cleanOpen, ...cleanTail];
    const formatted = formatPersianTranscript(wordsToPlainString(all));
    setTranscriptText(deduplicateConsecutiveSentences(formatted));
  };

  useEffect(() => {
    if (!isOpen) return;

    invoke<ExecutionModePayload>('get_execution_mode')
      .then((res) => {
        setExecMode(res.mode);
        setHasGeminiKey(res.hasApiKey);
      })
      .catch(() => {});

    const unlistens: Array<() => void> = [];
    let cancelled = false;

    async function setup() {
      const uPartial = await listen<PartialEventPayload>('asr://partial', (ev) => {
        if (cancelled) return;
        const cleanOpen = filterUncommittedWords(ev.payload.open || [], committedRef.current);
        const cleanTail = filterUncommittedWords(
          ev.payload.tail || [],
          committedRef.current,
          cleanOpen
        );
        openRef.current = cleanOpen;
        tailRef.current = cleanTail;
        rebuildTranscript();
      });
      unlistens.push(uPartial);

      const uCommit = await listen<CommitEventPayload>('asr://commit', (ev) => {
        if (cancelled) return;
        if (ev.payload.words && ev.payload.words.length > 0) {
          committedRef.current = mergeCommittedWords(committedRef.current, ev.payload.words);
          openRef.current = [];
          tailRef.current = [];
          rebuildTranscript();
        }
      });
      unlistens.push(uCommit);

      const uStatus = await listen<StatusEventPayload>('asr://status', (ev) => {
        if (cancelled) return;
        if (ev.payload.status === 'recording') {
          setIsRecording(true);
          setIsTranscribingOnline(false);
        } else if (
          ev.payload.status === 'processing' &&
          ev.payload.message === 'transcribing_online'
        ) {
          setIsRecording(false);
          setIsTranscribingOnline(true);
        } else if (ev.payload.status === 'idle') {
          setIsRecording(false);
          setIsTranscribingOnline(false);
        } else if (ev.payload.status === 'error') {
          setIsRecording(false);
          setIsTranscribingOnline(false);
          if (ev.payload.message) setErrorMsg(ev.payload.message);
        }
      });
      unlistens.push(uStatus);
    }

    setup();
    startSession();

    return () => {
      cancelled = true;
      unlistens.forEach((fn) => fn());
    };
  }, [isOpen]);

  useEffect(() => {
    if (!isRecording) return;
    if (!startTimeRef.current) startTimeRef.current = Date.now();
    const timer = window.setInterval(() => {
      if (startTimeRef.current) {
        setRecordingSeconds(Math.floor((Date.now() - startTimeRef.current) / 1000));
      }
    }, 500);
    return () => clearInterval(timer);
  }, [isRecording]);

  const startSession = async () => {
    committedRef.current = [];
    openRef.current = [];
    tailRef.current = [];
    isUserEditingRef.current = false;
    startTimeRef.current = Date.now();
    setRecordingSeconds(0);
    setTranscriptText('');
    setRawTextBeforeAi(null);
    setErrorMsg(null);
    setSaved(false);
    setIsTranscribingOnline(false);

    try {
      await invoke<string>('start_recording', { clientSessionId: null });
      setIsRecording(true);
    } catch (err) {
      setIsRecording(false);
      setErrorMsg(String(err));
    }
  };

  const stopSession = async () => {
    setIsRecording(false);
    try {
      await invoke('stop_recording');
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const handleClose = async () => {
    if (isRecording) {
      try {
        await invoke('cancel_recording');
      } catch {
        // Ignore cleanup errors
      }
    }
    setIsRecording(false);
    setIsTranscribingOnline(false);
    onClose();
  };

  const handleCopy = async () => {
    if (!transcriptText.trim()) return;
    await navigator.clipboard.writeText(transcriptText);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  const handleSave = async () => {
    if (!transcriptText.trim()) return;
    try {
      const duration = startTimeRef.current ? (Date.now() - startTimeRef.current) / 1000 : 1.0;
      const locale = language === 'fa' ? 'fa-IR' : 'en-US';
      await invoke('save_transcript', {
        record: {
          id: crypto.randomUUID(),
          title: `Mobile Dictation - ${new Date().toLocaleTimeString(locale)}`,
          text: transcriptText.trim(),
          srtContent: null,
          language: language === 'fa' ? 'fa' : 'en',
          durationSecs: duration,
          wordCount: transcriptText.trim().split(/\s+/).length,
          createdAt: new Date().toLocaleDateString(locale, {
            year: 'numeric',
            month: 'short',
            day: 'numeric',
            hour: '2-digit',
            minute: '2-digit',
          }),
        },
      });
      setSaved(true);
      onSaved?.();
      setTimeout(() => setSaved(false), 2200);
    } catch (err) {
      setErrorMsg(String(err));
    }
  };

  const handleRefine = async () => {
    const clean = transcriptText.trim();
    if (!clean || isRefiningGemini) return;
    setIsRefiningGemini(true);
    setRawTextBeforeAi((prev) => prev ?? clean);
    try {
      const refined = await invoke<string>('enhance_transcript_with_gemini', {
        text: clean,
        preset: null,
      });
      if (refined && refined.trim()) {
        setTranscriptText(refined.trim());
      }
    } catch (err) {
      setErrorMsg(String(err));
    } finally {
      setIsRefiningGemini(false);
    }
  };

  if (!isOpen) return null;

  const levelNorm = Math.max(
    0.08,
    Math.min(1, Math.max((audioLevel.db + 55) / 40, audioLevel.rms * 28))
  );
  const mins = String(Math.floor(recordingSeconds / 60)).padStart(2, '0');
  const secs = String(recordingSeconds % 60).padStart(2, '0');

  return (
    <div
      className="fixed inset-0 z-50 bg-black/80 backdrop-blur-md flex items-end sm:items-center justify-center p-0 sm:p-4"
      dir={language === 'fa' ? 'rtl' : 'ltr'}
    >
      <div className="w-full max-w-lg bg-[#12141a] border-t sm:border border-white/15 rounded-t-3xl sm:rounded-3xl shadow-2xl flex flex-col max-h-[90vh] overflow-hidden">
        {/* Header */}
        <div className="px-4 py-3.5 border-b border-white/[0.08] flex items-center justify-between">
          <div className="flex items-center gap-2">
            <span
              className={`w-2.5 h-2.5 rounded-full ${
                isRecording
                  ? 'bg-cyan-400 animate-ping'
                  : isTranscribingOnline
                    ? 'bg-amber-400 animate-pulse'
                    : 'bg-emerald-400'
              }`}
            />
            <span className="text-sm font-bold text-slate-100">
              {isRecording
                ? language === 'fa'
                  ? 'در حال شنیدن...'
                  : 'Listening...'
                : isTranscribingOnline
                  ? language === 'fa'
                    ? 'تبدیل صدا با Gemini...'
                    : 'Transcribing via Gemini...'
                  : language === 'fa'
                    ? 'دیکته صوتی آماده است'
                    : 'Dictation Ready'}
            </span>
            <span
              className={`px-2 py-0.5 rounded-full text-[10px] font-semibold border ${
                execMode === 'online'
                  ? 'bg-cyan-500/15 border-cyan-400/35 text-cyan-300'
                  : 'bg-emerald-500/15 border-emerald-400/35 text-emerald-300'
              }`}
            >
              {execMode === 'online' ? 'Gemini' : 'Offline'}
            </span>
          </div>

          <div className="flex items-center gap-2">
            <span className="font-mono text-xs text-slate-400 bg-white/[0.05] px-2 py-0.5 rounded-lg">
              {mins}:{secs}
            </span>
            <button
              onClick={handleClose}
              className="p-1.5 rounded-xl text-slate-400 hover:text-white hover:bg-white/[0.08]"
              aria-label="Close"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {/* Audio Visualizer Bars */}
        <div className="px-5 py-3 flex items-center justify-center gap-1.5 h-16 bg-navy-950/60 border-b border-white/[0.05]">
          {Array.from({ length: 18 }).map((_, idx) => {
            const centerDist = Math.abs(idx - 8.5) / 8.5;
            const barScale = isRecording
              ? Math.max(0.18, levelNorm * (1 - centerDist * 0.55) * (0.75 + ((idx * 7) % 5) * 0.07))
              : 0.14;
            return (
              <div
                key={idx}
                className={`w-1.5 rounded-full transition-all duration-100 ${
                  isRecording ? 'bg-cyan-400 shadow-[0_0_8px_#22d3ee]' : 'bg-slate-700'
                }`}
                style={{ height: `${Math.round(barScale * 40)}px` }}
              />
            );
          })}
        </div>

        {/* Error Box */}
        {errorMsg && (
          <div className="mx-4 mt-3 p-3 rounded-xl bg-rose-500/10 border border-rose-500/30 text-rose-300 text-xs flex items-start gap-2">
            <AlertCircle className="w-4 h-4 text-rose-400 shrink-0 mt-0.5" />
            <span className="break-words">{errorMsg}</span>
          </div>
        )}

        {/* Editable Transcript */}
        <div className="p-4 flex-1 min-h-[160px] flex flex-col">
          {(isTranscribingOnline || isRefiningGemini) && (
            <div className="mb-2 flex items-center justify-center gap-2 text-xs text-cyan-300 bg-cyan-500/10 border border-cyan-500/25 rounded-xl py-1.5 px-3">
              <Loader2 className="w-3.5 h-3.5 animate-spin" />
              <span>
                {isTranscribingOnline
                  ? language === 'fa'
                    ? 'در حال تبدیل صدا با Gemini...'
                    : 'Transcribing audio with Gemini...'
                  : t('geminiRefining')}
              </span>
            </div>
          )}
          <textarea
            value={transcriptText}
            onChange={(e) => {
              isUserEditingRef.current = true;
              setTranscriptText(e.target.value);
            }}
            dir="auto"
            rows={6}
            className="w-full flex-1 p-3 rounded-2xl bg-[#0b0d12] border border-white/[0.08] focus:border-cyan-400/50 text-slate-100 text-sm leading-relaxed resize-none focus:outline-none"
            placeholder={
              execMode === 'online'
                ? language === 'fa'
                  ? 'صحبت کنید؛ پس از توقف، صدا با Gemini به متن تبدیل می‌شود...'
                  : 'Speak now; Gemini transcribes when you tap Stop...'
                : language === 'fa'
                  ? 'صحبت کنید؛ کلمات به صورت زنده اینجا ظاهر می‌شوند...'
                  : 'Speak now; words appear live here...'
            }
          />
        </div>

        {/* Touch Action Bar */}
        <div className="px-4 pb-5 pt-2 flex flex-wrap items-center justify-between gap-2 border-t border-white/[0.06]">
          <div className="flex items-center gap-2">
            {isRecording ? (
              <button
                onClick={stopSession}
                className="flex items-center gap-2 px-4 py-2.5 rounded-2xl bg-rose-500 hover:bg-rose-400 text-white text-xs font-bold shadow-lg shadow-rose-500/25"
              >
                <Square className="w-3.5 h-3.5 fill-current" />
                <span>{language === 'fa' ? 'توقف ضبط' : 'Stop'}</span>
              </button>
            ) : (
              <button
                onClick={startSession}
                disabled={isTranscribingOnline}
                className="flex items-center gap-2 px-4 py-2.5 rounded-2xl bg-cyan-500 hover:bg-cyan-400 text-slate-950 text-xs font-bold shadow-lg shadow-cyan-500/25 disabled:opacity-50"
              >
                {transcriptText ? <RotateCcw className="w-3.5 h-3.5" /> : <Mic className="w-3.5 h-3.5" />}
                <span>{language === 'fa' ? 'ضبط مجدد' : 'Record Again'}</span>
              </button>
            )}
          </div>

          <div className="flex items-center gap-1.5">
            {!isRecording && hasGeminiKey && (
              rawTextBeforeAi !== null && !isRefiningGemini ? (
                <button
                  onClick={() => {
                    setTranscriptText(rawTextBeforeAi);
                    setRawTextBeforeAi(null);
                  }}
                  className="p-2.5 rounded-2xl bg-amber-500/15 border border-amber-400/30 text-amber-200 text-xs font-semibold"
                  title={t('geminiUndoRaw')}
                >
                  <Undo2 className="w-4 h-4" />
                </button>
              ) : (
                <button
                  onClick={handleRefine}
                  disabled={!transcriptText.trim() || isRefiningGemini || isTranscribingOnline}
                  className="p-2.5 rounded-2xl bg-emerald-500/15 border border-emerald-400/30 text-emerald-200 text-xs font-semibold disabled:opacity-40"
                  title={t('geminiRefineAction')}
                >
                  {isRefiningGemini ? (
                    <Loader2 className="w-4 h-4 animate-spin" />
                  ) : (
                    <Sparkles className="w-4 h-4" />
                  )}
                </button>
              )
            )}

            <button
              onClick={handleCopy}
              disabled={!transcriptText.trim()}
              className="flex items-center gap-1.5 px-3 py-2.5 rounded-2xl bg-white/[0.08] text-slate-100 text-xs font-semibold disabled:opacity-40"
            >
              {copied ? <Check className="w-3.5 h-3.5 text-emerald-400" /> : <Copy className="w-3.5 h-3.5" />}
              <span>{copied ? (language === 'fa' ? 'کپی شد' : 'Copied') : language === 'fa' ? 'کپی' : 'Copy'}</span>
            </button>

            <button
              onClick={handleSave}
              disabled={!transcriptText.trim()}
              className="flex items-center gap-1.5 px-3 py-2.5 rounded-2xl bg-cyan-500/20 border border-cyan-400/30 text-cyan-200 text-xs font-semibold disabled:opacity-40"
            >
              {saved ? <Check className="w-3.5 h-3.5 text-emerald-400" /> : <Save className="w-3.5 h-3.5" />}
              <span>{saved ? (language === 'fa' ? 'ذخیره شد' : 'Saved') : language === 'fa' ? 'ذخیره' : 'Save'}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};

