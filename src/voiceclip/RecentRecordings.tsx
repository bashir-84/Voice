import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Copy, FilePenLine, Play, RotateCcw } from 'lucide-react';
import { useEffect, useState } from 'react';

type Recording = {
  id: string;
  title: string;
  text: string;
  createdAt: string;
  durationSecs: number;
  hasAudio: boolean;
};

export function RecentRecordings({ rtl, disabled, onInsert }: {
  rtl: boolean;
  disabled: boolean;
  onInsert: (text: string) => void;
}) {
  const label = (fa: string, en: string) => rtl ? fa : en;
  const [rows, setRows] = useState<Recording[]>([]);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [audio, setAudio] = useState<{ id: string; url: string } | null>(null);

  async function refresh() {
    setRows(await invoke<Recording[]>('recent_recordings'));
  }

  useEffect(() => {
    const unlisten = listen('voiceclip://history', () => {
      void refresh().catch(error => setError(String(error)));
    });
    return () => { void unlisten.then(cleanup => cleanup()).catch(() => {}); };
  }, []);
  useEffect(() => () => { if (audio) URL.revokeObjectURL(audio.url); }, [audio]);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError('');
    setNotice('');
    try { await action(); }
    catch (error) { setError(String(error)); }
    finally { setBusy(false); }
  }

  useEffect(() => {
    void refresh().catch(error => setError(String(error)));
  }, []);

  return <section className="recording-history" aria-labelledby="history-heading">
    <div className="history-heading">
      <h1 id="history-heading">{label('ضبط‌های اخیر', 'Recent recordings')}</h1>
      <span className="status"><i />{rows.length.toLocaleString(rtl ? 'fa-IR' : 'en')} {label('مورد', 'items')}</span>
    </div>
    <div className="history-list">
      {rows.length === 0 && <p>{label('هنوز ضبطی در تاریخچه نیست.', 'No recordings yet.')}</p>}
      {rows.map(row => {
        const date = new Date(row.createdAt);
        const dateLabel = Number.isNaN(date.valueOf()) ? row.createdAt :
          date.toLocaleString(rtl ? 'fa-IR' : undefined, { dateStyle: 'medium', timeStyle: 'short' });
        const seconds = Math.floor(row.durationSecs);
        const duration = seconds > 0 ? ` · ${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}` : '';
        const status = row.title === 'cancelled' ? label('ضبط لغو شد', 'Recording cancelled') :
          row.hasAudio ? label('صدا ذخیره شد', 'Recording saved') : label('فقط متن موجود است', 'Transcript only');
        return <article key={row.id} className="recording-row">
          <div className="recording-summary">
            <p dir="auto" title={row.text || status}>{row.text || status}</p>
            <small className="hint">{dateLabel}{duration}</small>
          </div>
          <div className="recording-actions">
            {row.hasAudio && <button title={label('پخش', 'Play')} aria-label={label('پخش', 'Play')}
              disabled={busy || disabled} onClick={() => void run(async () => {
                const bytes = await invoke<ArrayBuffer>('recording_audio', { id: row.id });
                setAudio({ id: row.id, url: URL.createObjectURL(new Blob([bytes], { type: 'audio/wav' })) });
              })}><Play size={16} /></button>}
            {row.text && <button title={label('کپی', 'Copy')} aria-label={label('کپی', 'Copy')}
              disabled={busy || disabled} onClick={() => void run(async () => {
                await invoke('copy_text', { text: row.text });
                setNotice(label('متن کپی شد.', 'Text copied.'));
              })}><Copy size={16} /></button>}
            {row.hasAudio && <button title={label('تبدیل دوباره', 'Transcribe again')} aria-label={label('تبدیل دوباره', 'Transcribe again')}
              disabled={busy || disabled} onClick={() => void run(async () => {
                const text = await invoke<string>('retry_recording', { id: row.id });
                await refresh();
                setNotice(text.trim() ? label('تبدیل انجام شد.', 'Transcription complete.') : label('گفتاری تشخیص داده نشد.', 'No speech detected.'));
              })}><RotateCcw size={16} /></button>}
            {row.text && <button title={label('افزودن به ویرایشگر', 'Add to editor')} aria-label={label('افزودن به ویرایشگر', 'Add to editor')}
              disabled={busy || disabled} onClick={() => onInsert(row.text)}><FilePenLine size={16} /></button>}
          </div>
          {audio?.id === row.id && <audio controls autoPlay src={audio.url} />}
        </article>;
      })}
      {busy && <p role="status">{label('در حال انجام…', 'Working…')}</p>}
      {notice && <p role="status">{notice}</p>}
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  </section>;
}

