import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen, emit } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open } from '@tauri-apps/plugin-dialog';
import { OnlinePanel } from './OnlinePanel';
import { useLanguage } from '../i18n/LanguageContext';
import { WordItem, PartialEventPayload, CommitEventPayload, RecognitionSettings, QuickDictationSettings, ModelInfo, AudioDeviceInfo } from '../types/asr';
import { wordsToPlainString } from '../utils/exportFormats';
import { normalizePersianLetters } from '../utils/persianTypography';
import { mergeCommittedWords, filterUncommittedWords } from '../utils/wordDeduplication';

type Phase = 'idle' | 'recording' | 'processing' | 'result';
type Result = { sessionId: string; text: string; pasted: boolean; error: string | null };
const overlay = new URLSearchParams(location.search).get('window') === 'quick-dictation';

export function VoiceClip() {
  const { setLanguage, t, dir } = useLanguage();
  const [phase, setPhase] = useState<Phase>('idle');
  const [text, setText] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const [model, setModel] = useState<ModelInfo | null>(null);
  const [rec, setRec] = useState<RecognitionSettings | null>(null);
  const [quick, setQuick] = useState<QuickDictationSettings | null>(null);
  const [shortcut, setShortcut] = useState('');
  const [devices, setDevices] = useState<AudioDeviceInfo[]>([]);
  const [device, setDevice] = useState('');
  const [meter, setMeter] = useState(0);
  const translator = useRef(t);
  translator.current = t;
  const session = useRef<string | null>(null);
  const committed = useRef<WordItem[]>([]);
  const speechLang = useRef('fa');
  const area = useRef<HTMLTextAreaElement>(null);

  async function refresh() {
    const [r, q, m] = await Promise.all([
      invoke<RecognitionSettings>('get_recognition_settings'),
      invoke<QuickDictationSettings>('get_quick_dictation_settings'),
      invoke<ModelInfo>('get_model_status'),
    ]);
    speechLang.current = r.languageMode;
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
    const display = (words: WordItem[]) => {
      const value = wordsToPlainString(words);
      setText(speechLang.current === 'fa' ? normalizePersianLetters(value) : value);
    };
    (async () => {
      await add<string>('quick-dictation://started', id => {
        session.current = id; committed.current = [];
        setText(''); setError(''); setNotice(''); setPhase('recording');
        void refresh().catch(e => setError(String(e)));
      });
      await add<PartialEventPayload>('asr://partial', data => {
        if (data.sessionId !== session.current) return;
        const openWords = filterUncommittedWords(data.open, committed.current);
        const tail = filterUncommittedWords(data.tail, committed.current, openWords);
        display([...committed.current, ...openWords, ...tail]);
      });
      await add<CommitEventPayload>('asr://commit', data => {
        if (data.sessionId !== session.current) return;
        committed.current = mergeCommittedWords(committed.current, data.words);
        display(committed.current);
      });
      await add<{sessionId?: string; status: string; message?: string}>('asr://status', data => {
        if (data.sessionId !== session.current) return;
        if (data.status === 'processing') setPhase('processing');
        if (data.status === 'error') { setError(data.message || 'ASR error'); setPhase('idle'); }
      });
      await add<Result>('voiceclip://result', result => {
        if (result.sessionId !== session.current) return;
        setText(result.text); setPhase('result'); setError(result.error || '');
        setNotice(result.error ? '' : result.text.trim() ? (result.pasted ? translator.current('vcPasted') : translator.current('vcResult')) : translator.current('vcEmpty'));
      });
      await add<string>('quick-dictation://error', message => { setError(message); setBusy(false); setPhase('idle'); });
      await add('quick-dictation://dismissed', () => { setPhase('idle'); setMeter(0); session.current = null; });
      await add<{rms: number}>('audio://level', level => setMeter(Math.min(1, level.rms * 20)));
      await add('voiceclip://settings', () => { void refresh().catch(e => setError(String(e))); });
      await refresh();
      if (!overlay) {
        const inputs = await invoke<AudioDeviceInfo[]>('list_input_devices');
        if (!disposed) setDevices(inputs);
      }
      if (!disposed) { await invoke('ui_ready'); setReady(true); }
    })().catch(e => { if (!disposed) setError(String(e)); });
    return () => { disposed = true; cleanups.forEach(fn => fn()); };
  }, []);

  useEffect(() => { if (area.current) area.current.scrollTop = area.current.scrollHeight; }, [text]);
  const recording = phase === 'recording' || phase === 'processing';
  async function run(task: () => Promise<unknown>) {
    setBusy(true); setError(''); setNotice('');
    try { await task(); } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  async function saveLanguage(value: 'fa' | 'en') {
    if (!rec) return;
    await run(async () => {
      const updated = await invoke<RecognitionSettings>('update_recognition_settings', { settings: { ...rec, languageMode: value } });
      setRec(updated); speechLang.current = value; setLanguage(value);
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
  const action = () => run(() => invoke(phase === 'recording' ? 'stop_quick_dictation_session' : 'start_quick_dictation_session'));
  const cancel = () => run(() => invoke(recording ? 'cancel_quick_dictation_session' : 'dismiss_quick_dictation'));
  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && overlay) { event.preventDefault(); void cancel(); }
    };
    window.addEventListener('keydown', key); return () => window.removeEventListener('keydown', key);
  }, [recording]);

  return <main className={overlay ? 'shell floating' : 'shell'} dir={dir}>
    <header data-tauri-drag-region>
      <div className="brand" data-tauri-drag-region><span className="brand-icon">V</span><strong>VoiceClip</strong><small>OFFLINE</small></div>
      <div className="window-actions">
        {!overlay && <button title={t('vcMinimize')} onClick={() => void run(() => getCurrentWindow().minimize())}>−</button>}
        <button title={t('vcClose')} onClick={() => void run(() => overlay ? invoke(recording ? 'cancel_quick_dictation_session' : 'dismiss_quick_dictation') : getCurrentWindow().hide())}>×</button>
      </div>
    </header>
    <section className="content">
      {!overlay && <div className="intro"><h1>{t('vcTagline')}</h1><p>{t('vcOffline')}</p></div>}
      <div className="row">
        <span className={recording ? 'status live' : 'status'}><i />{phase === 'recording' ? t('vcRecording') : phase === 'processing' ? t('vcProcessing') : t('vcReady')}</span>
        <div className="languages" aria-label={t('vcLanguage')}>
          <button disabled={recording || busy || !ready} aria-pressed={rec?.languageMode === 'fa'} onClick={() => void saveLanguage('fa')}>فارسی</button>
          <button disabled={recording || busy || !ready} aria-pressed={rec?.languageMode === 'en'} onClick={() => void saveLanguage('en')}>English</button>
        </div>
      </div>
      <textarea ref={area} aria-label={t('vcTagline')} dir={rec?.languageMode === 'en' ? 'ltr' : 'rtl'} value={text} readOnly={recording} onChange={event => setText(event.target.value)} placeholder={t('vcPlaceholder')} />
      <div className="meter" aria-hidden="true"><span style={{width: `${meter * 100}%`}} /></div>
      <div className="actions">
        <button className={phase === 'recording' ? 'primary stop' : 'primary'} disabled={!ready || busy || phase === 'processing' || (!recording && !model?.isInstalled)} onClick={() => void action()}>{busy ? t('vcBusy') : phase === 'recording' ? t('vcStop') : t('vcStart')}</button>
        <button disabled={recording || busy || !text.trim()} onClick={() => void run(async () => { await invoke('copy_text', {text}); setNotice(t('vcCopied')); })}>{t('vcCopy')}</button>
        {overlay && <button disabled={recording || busy || !text.trim()} onClick={() => void run(() => invoke('trigger_quick_dictation_paste', {text}))}>{t('vcPaste')}</button>}
        {recording && <button disabled={busy} onClick={() => void cancel()}>{t('vcCancel')}</button>}
      </div>
      {error && <p className="error" role="alert">{error}</p>}
      {notice && <p className="notice" role="status">{notice}</p>}
      {!overlay && <>
        {quick && !quick.enabled && <p className="error" role="alert">{t('vcShortcutDisabled')}</p>}
        <p className="hint">{t('vcHint')} <kbd dir="ltr">{quick?.shortcut || 'Ctrl+Shift+Space'}</kbd></p>
        <details open={!model?.isInstalled}><summary>{t('vcSettings')}</summary>
          <div className="settings">
            <label>{t('vcShortcut')}<input dir="ltr" value={shortcut} disabled={recording || busy} onChange={event => setShortcut(event.target.value)} /></label>
            <label className="check"><input type="checkbox" checked={quick?.autoPaste || false} disabled={recording || busy || !quick} onChange={event => setQuick(q => q && ({...q, autoPaste: event.target.checked}))} />{t('vcAutoPaste')}</label>
            <button disabled={recording || busy || !quick} onClick={() => void run(async () => {
              const updated = await invoke<QuickDictationSettings>('update_quick_dictation_settings', {settings: {...quick, shortcut, enabled: true, mode: 'toggle'}});
              setQuick(updated); await emit('voiceclip://settings'); setNotice(t('vcSettingsSaved'));
            })}>{t('vcSave')}</button>
            <label>{t('vcMicrophone')}<select value={device} disabled={recording || busy} onChange={event => {
              const id = event.target.value; void run(async () => { await invoke('select_input_device', {deviceName: id || null}); setDevice(id); });
            }}><option value="">{t('vcDefaultMic')}</option>{devices.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}</select></label>
            <p className={model?.isInstalled ? 'notice' : 'hint'}>{model?.isInstalled ? t('vcModelReady') : t('vcModelMissing')}</p>
            <button disabled={recording || busy} onClick={() => void run(importModels)}>{t('vcImport')}</button>
          </div>
        </details><OnlinePanel text={text} recording={recording} speechLanguage={rec?.languageMode==='en'?'en':'fa'} onApply={setText}/><footer>{t('vcSource')}</footer>
      </>}
    </section>
  </main>;
}
