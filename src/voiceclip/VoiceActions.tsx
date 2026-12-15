import { invoke } from '@tauri-apps/api/core';
import { useEffect, useState } from 'react';

type Action = { id: string; enabled: boolean; fa: string; en: string };
type Settings = { enabled: boolean; actions: Action[] };

export function VoiceActions({ rtl, active }: { rtl: boolean; active: boolean }) {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [editing, setEditing] = useState<Action | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    if (!active) return;
    let disposed = false;
    void invoke<Settings>('get_voice_actions').then(value => {
      if (!disposed) setSettings(value);
    }).catch(reason => { if (!disposed) setError(String(reason)); });
    return () => { disposed = true; };
  }, [active]);

  async function save(change: { enabled?: boolean; action?: Action; reset?: boolean }) {
    setBusy(true);
    setError('');
    try {
      setSettings(await invoke<Settings>('update_voice_actions', change));
      setEditing(null);
    } catch (reason) { setError(String(reason)); }
    finally { setBusy(false); }
  }

  return <details>
    <summary>{rtl ? 'فرمان‌های صوتی' : 'Voice commands'}</summary>
    <p className="hint">{rtl
      ? 'فرمان را جداگانه با مکث کوتاه بگویید. در مکث خصوصی برای ادامه از دکمهٔ ادامه استفاده کنید.'
      : 'Say each command on its own with a short pause. During private pause, use the Resume button.'}</p>
    {error && <p className="error" role="alert">{error}</p>}
    {settings && <fieldset disabled={busy}>
      <label><input type="checkbox" checked={settings.enabled}
        onChange={event => void save({ enabled: event.target.checked })} />
        {rtl ? 'فعال‌کردن فرمان‌ها' : 'Enable commands'}
      </label>
      <ul>{settings.actions.map(action => <li key={action.id}>
        <label><input type="checkbox" checked={action.enabled}
          onChange={event => void save({ action: { ...action, enabled: event.target.checked } })} />
          <span><bdi>{action.fa}</bdi> / <bdi>{action.en}</bdi></span>
        </label>
        <button type="button" onClick={() => setEditing(action)}>{rtl ? 'ویرایش' : 'Edit'}</button>
      </li>)}</ul>
      {editing && <form onSubmit={event => { event.preventDefault(); void save({ action: editing }); }}>
        <label>فارسی <input required dir="rtl" value={editing.fa} onChange={event => setEditing({ ...editing, fa: event.target.value })} /></label>
        <label>English <input required dir="ltr" value={editing.en} onChange={event => setEditing({ ...editing, en: event.target.value })} /></label>
        <button type="submit">{rtl ? 'ذخیره' : 'Save'}</button>
        <button type="button" onClick={() => setEditing(null)}>{rtl ? 'انصراف' : 'Cancel'}</button>
      </form>}
      <button type="button" onClick={() => void save({ reset: true })}>{rtl ? 'بازنشانی فرمان‌ها' : 'Reset commands'}</button>
    </fieldset>}
  </details>;
}

