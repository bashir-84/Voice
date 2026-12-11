import { Channel, invoke } from '@tauri-apps/api/core';
import { useCallback, useEffect, useState } from 'react';

type Update = { version: string; notes: string | null };
const preferenceKey = 'voiceclip.checkForStableUpdates';

export function AppUpdates({ rtl, version, blocked, onAvailable }: {
  rtl: boolean;
  version: string;
  blocked: boolean;
  onAvailable: (available: boolean) => void;
}) {
  const [automatic, setAutomatic] = useState(() => localStorage.getItem(preferenceKey) === 'true');
  const [update, setUpdate] = useState<Update | null>(null);
  const [busy, setBusy] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<number | null>(null);
  const [message, setMessage] = useState('');
  const [error, setError] = useState('');

  const check = useCallback(async (manual: boolean) => {
    setBusy(true);
    setError('');
    setMessage('');
    try {
      const available = await invoke<Update | null>('check_stable_update');
      setUpdate(available);
      onAvailable(Boolean(available));
      if (manual && !available) setMessage(rtl ? 'آخرین نسخهٔ رسمی را دارید.' : 'You have the latest stable version.');
    } catch (reason) {
      if (manual) setError(String(reason));
    } finally {
      setBusy(false);
    }
  }, [onAvailable, rtl]);

  useEffect(() => {
    if (automatic) void check(false);
  }, [automatic, check]);

  async function install(versionToInstall: string) {
    setBusy(true);
    setInstalling(true);
    setProgress(null);
    setError('');
    const channel = new Channel<number | null>();
    channel.onmessage = setProgress;
    try {
      await invoke('install_stable_update', { version: versionToInstall, progress: channel });
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
      setInstalling(false);
    }
  }

  return <section className="settings" aria-label={rtl ? 'به‌روزرسانی برنامه' : 'App updates'}>
    <h2>{rtl ? 'به‌روزرسانی برنامه' : 'App updates'}</h2>
    <p>{rtl ? 'نسخهٔ نصب‌شده' : 'Installed version'} <bdi>{version || '—'}</bdi></p>
    <label className="check"><input type="checkbox" checked={automatic} disabled={busy}
      onChange={event => {
        localStorage.setItem(preferenceKey, String(event.target.checked));
        setAutomatic(event.target.checked);
      }} />{rtl ? 'بررسی نسخهٔ رسمی هنگام باز کردن برنامه' : 'Check for stable updates at startup'}</label>
    <div className="actions">
      <button disabled={busy} onClick={() => void check(true)}>{rtl ? 'بررسی به‌روزرسانی' : 'Check for updates'}</button>
      <button onClick={() => void invoke('open_voiceclip_releases').catch(reason => setError(String(reason)))}>
        {rtl ? 'نسخه‌های قبلی' : 'Previous versions'}
      </button>
    </div>
    {update && <>
      <p role="status">{rtl ? 'نسخهٔ رسمی جدید' : 'New stable version'} <bdi>{update.version}</bdi></p>
      {update.notes && <p style={{whiteSpace: 'pre-wrap'}}>{update.notes}</p>}
      <button className="primary" disabled={busy || blocked} onClick={() => void install(update.version)}>
        {rtl ? 'دانلود و نصب' : 'Download and install'}
      </button>
      {blocked && <p>{rtl ? 'ابتدا کار صوتی فعال را تمام و ذخیره کنید.' : 'Finish and save the current audio work first.'}</p>}
    </>}
    {installing && <progress max={100} value={progress ?? undefined} aria-label={rtl ? 'پیشرفت دانلود' : 'Download progress'} />}
    {message && <p role="status">{message}</p>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
