import { useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';

type Options = {
  mode: string; manual: number; threshold: number; seconds: number;
  stop: boolean; priority: boolean; warm: boolean;
};
type Snapshot = { settings: Options; max: number; threads: number; loaded: number; loadFailed: boolean };

function Slider({ min, max, step, value, save }: {
  min: number; max: number; step: number; value: number; save: (n: number) => void;
}) {
  const [draft, setDraft] = useState<number>();
  const dragging = useRef(false);
  return <input type="range" dir="ltr" min={min} max={max} step={step} value={draft ?? value}
    onPointerDown={e => { dragging.current = true; e.currentTarget.setPointerCapture(e.pointerId); }}
    onLostPointerCapture={e => {
      if (!dragging.current) return;
      dragging.current = false;
      const next = Number(e.currentTarget.value);
      setDraft(undefined);
      if (next !== value) save(next);
    }}
    onChange={e => {
      const next = Number(e.target.value);
      if (dragging.current) setDraft(next);
      else save(next);
    }} />;
}

export function PerformanceSettings({ rtl }: { rtl: boolean }) {
  const t = (fa: string, en: string) => rtl ? fa : en;
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const version = useRef(0);
  async function update(patch?: Partial<Options>, reset = false) {
    const request = ++version.current;
    setBusy(true);
    setError('');
    try {
      const result = await invoke<Snapshot>('performance_settings', { patch: patch ?? null, reset });
      if (request === version.current) setSnapshot(result);
    } catch (reason) {
      if (request === version.current) setError(String(reason));
    } finally {
      if (request === version.current) setBusy(false);
    }
  }
  useEffect(() => {
    void update();
    return () => { version.current++; };
  }, []);
  const p = snapshot?.settings;
  return <div className="settings-card">
    <h2>{t('عملکرد و پردازش','Performance and processing')}</h2>
    {error && <p role="alert" className="error">{t('اعمال تنظیمات ممکن نشد. ','Could not apply settings. ')}{error}
      <button onClick={() => void update()}>{t('خواندن دوباره','Reload')}</button></p>}
    {snapshot && p && <fieldset className="settings" disabled={busy} style={{border:0,padding:0,minWidth:0}}>
      {snapshot.loadFailed && <p role="alert" className="error">
        {t('بارگذاری مدل ناموفق بود. مدل انتخابی را در بخش مدل‌های گفتاری بررسی کنید.', 'Model loading failed. Check the selection under Speech models.')}
        {p.warm && <button type="button" onClick={() => void update({warm:true})}>{t('تلاش مجدد','Retry')}</button>}
      </p>}
      <label>{t('حالت پردازش','Processing mode')}
        <select value={p.mode} onChange={e => void update({mode:e.target.value})}>
          <option value="eco">{t('اقتصادی','Economy')}</option>
          <option value="balanced">{t('متعادل (خودکار)','Balanced (automatic)')}</option>
          <option value="fast">{t('سریع','Fast')}</option>
          <option value="manual">{t('دستی','Manual')}</option>
        </select>
      </label>
      {p.mode === 'manual' && <label>{t('رشته‌های پردازش','Processing threads')}
        <select dir="ltr" value={p.manual} onChange={e => void update({manual:Number(e.target.value)})}>
          {Array.from({length:snapshot.max}, (_,i) => <option key={i} value={i+1}>{i+1}</option>)}
        </select>
      </label>}
      <p className="hint" role="status">{t('سقف رشته‌های مدل','Model thread budget')} · <bdi>{snapshot.threads} / {snapshot.max}</bdi>
        {snapshot.loaded > 0 && snapshot.loaded !== snapshot.threads && <span> · {t('مدل بارگذاری‌شده هنگام خواندن تنظیمات','Loaded pool at last refresh')} {snapshot.loaded}</span>}
        {' · '}{t('برای تشخیص گفتار در دیکته، فایل و جلسه، از کار بعدی پس از آزاد شدن مدل مشترک.','Applies to speech recognition in dictation, files and meetings once the shared model is free.')}</p>
      <label className="check"><input type="checkbox" checked={p.warm} onChange={e => void update({warm:e.target.checked})}/>
        {t('آماده نگه داشتن مدل','Keep model ready')}</label>
      <small>{t('مدل در RAM می‌ماند تا تأخیر شروع کمتر شود. با خاموش کردن، پس از پایان همهٔ کارها آزاد می‌شود.',
        'Uses RAM to reduce startup delay. When off, the model is released after all jobs finish.')}</small>
      <label className="check"><input type="checkbox" checked={p.priority} onChange={e => void update({priority:e.target.checked})}/>
        {t('اولویت دیکته بر تبدیل فایل و ترمیم متن جلسه','Prioritize dictation over files and meeting repair')}</label>
      <small>{t('هنگام دیکته، پردازش پس‌زمینه در مرز بلوک صبر می‌کند. در حالت خاموش، ابتدا کار جاری را تمام کنید.',
        'Background processing waits at a block boundary during dictation. When off, finish the current job first.')}</small>
      <label>{t('حساسیت تشخیص گفتار','Speech sensitivity')} · {t('آستانه','Threshold')} <bdi>{p.threshold.toFixed(2)}</bdi>
        <Slider min={20} max={80} step={1} value={Math.round(100-p.threshold*100)}
          save={n => void update({threshold:(100-n)/100})}/>
      </label>
      <small>{t('به سمت راست حساس‌تر می‌شود. فقط تشخیص سکوت دیکتهٔ سریع و ضبط ویرایشگر را تنظیم می‌کند. بلندی صدا، جلسه و هشدار قطع ورودی مستقل‌اند.',
        'Right increases sensitivity for silence detection in quick dictation and editor recording only. Gain, meetings and input warnings are independent.')}</small>
      <label className="check"><input type="checkbox" checked={p.stop} onChange={e => void update({stop:e.target.checked})}/>
        {t('توقف خودکار دیکته پس از شنیدن گفتار و سپس سکوت','Stop dictation after speech followed by silence')}</label>
      <label>{t('زمان سکوت (ثانیه)','Silence (seconds)')} · <bdi>{p.seconds}</bdi>
        <Slider min={1} max={10} step={0.5} value={p.seconds} save={seconds => void update({seconds})}/>
      </label>
      <button type="button" onClick={() => void update(undefined,true)}>{t('بازنشانی فقط عملکرد و پردازش','Reset performance settings only')}</button>
    </fieldset>}
  </div>;
}
