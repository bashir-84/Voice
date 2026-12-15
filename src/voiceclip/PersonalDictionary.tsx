import { invoke } from '@tauri-apps/api/core';
import { useEffect, useState } from 'react';

type Entry = { id: string; aliases: string[]; replacement: string; scope: 'fa' | 'en' | 'both'; enabled: boolean };
type Dictionary = { enabled: boolean; files: boolean; meetings: boolean; entries: Entry[] };

export function PersonalDictionary({ rtl, active }: { rtl: boolean; active: boolean }) {
  const [config, setConfig] = useState<Dictionary | null>(null);
  const [editing, setEditing] = useState<Entry | null>(null);
  const [aliasText, setAliasText] = useState('');
  const normalize = (value: string) => value.trim().replace(/[يى]/g, 'ی').replace(/ك/g, 'ک').replace(/‌/g, '').replace(/\s+/g, ' ').toLowerCase();
  const [search, setSearch] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    if (!active || config) return;
    let disposed = false;
    void invoke<Dictionary>('get_personal_dictionary').then(result => {
      if (!disposed) { setConfig(result); setError(''); }
    }).catch(reason => { if (!disposed) setError(String(reason)); });
    return () => { disposed = true; };
  }, [active, config]);

  async function save(next: Dictionary) {
    setBusy(true); setError('');
    try {
      await invoke('save_personal_dictionary', { dictionary: next });
      setConfig(next);
      return true;
    } catch (reason) { setError(String(reason)); return false; }
    finally { setBusy(false); }
  }

  return <details>
    <summary>{rtl ? 'فرهنگ لغات شخصی' : 'Personal dictionary'}</summary>
    {error && <p className="error" role="alert">{error}</p>}
    {config && <fieldset disabled={busy}>
      <label><input type="checkbox" checked={config.enabled} onChange={event => {
        void save({ ...config, enabled: event.target.checked });
      }} />{rtl ? 'فعال در دیکته' : 'Enable for dictation'}</label>
      <label><input type="checkbox" checked={config.files} onChange={event => {
        void save({ ...config, files: event.target.checked });
      }} />{rtl ? 'اعمال در تبدیل فایل و تبدیل دوباره' : 'Apply to file conversion and retry'}</label>
      <label><input type="checkbox" checked={config.meetings} onChange={event => {
        void save({ ...config, meetings: event.target.checked });
      }} />{rtl ? 'اعمال در جلسه‌های جدید' : 'Apply to new meetings'}</label>
      <input type="search" value={search} onChange={event => setSearch(event.target.value)}
        aria-label={rtl ? 'جست‌وجو در فرهنگ لغات' : 'Search dictionary'} />
      <button type="button" onClick={() => {
        setEditing({ id: crypto.randomUUID(), aliases: [], replacement: '', scope: 'both', enabled: false });
        setAliasText('');
      }}>{rtl ? 'افزودن عبارت' : 'Add phrase'}</button>
      <ul>{config.entries.filter(entry => [...entry.aliases, entry.replacement]
        .some(value => normalize(value).includes(normalize(search))))
        .map(entry => <li key={entry.id}>
          <label><input type="checkbox" checked={entry.enabled} onChange={event => {
            const enabled = event.target.checked;
            void save({ ...config, entries: config.entries.map(row => row.id === entry.id ? { ...row, enabled } : row) });
          }} /><bdi>{entry.aliases.join(' / ')} → {entry.replacement}</bdi></label>
          <button type="button" onClick={() => { setEditing(entry); setAliasText(''); }}>
            {rtl ? 'ویرایش' : 'Edit'}
          </button>
          <button type="button" onClick={() => {
            if (window.confirm(rtl ? 'این نگاشت حذف شود؟' : 'Delete this mapping?')) {
              void save({ ...config, entries: config.entries.filter(row => row.id !== entry.id) })
                .then(saved => { if (saved && editing?.id === entry.id) setEditing(null); });
            }
          }}>{rtl ? 'حذف' : 'Delete'}</button>
        </li>)}</ul>
      {editing && <form onSubmit={event => {
        event.preventDefault();
        const aliases = [...editing.aliases, ...aliasText.split('\n').map(line => line.trim()).filter(Boolean)];
        const keys = aliases.map(normalize);
        const occupied = config.entries.filter(row => row.id !== editing.id).flatMap(row => row.aliases.map(normalize));
        if (!keys.length || keys.some(key => !key) || !editing.replacement.trim() ||
            new Set(keys).size !== keys.length || keys.some(key => occupied.includes(key))) {
          setError(rtl ? 'عبارت و جایگزین را وارد کنید. عبارت‌ها نباید تکراری باشند.' : 'Enter a phrase and replacement. Phrases must be unique.');
          return;
        }
        const invalidAlias = keys.some(key => !/^[\p{L}\p{N}]+(?: [\p{L}\p{N}]+){0,11}$/u.test(key)) ||
          aliases.some(alias => editing.scope !== 'both' && editing.scope !==
            (/[\u0600-\u06ff\u0750-\u077f]/u.test(alias) ? 'fa' : 'en'));
        if (aliases.length > 20 || invalidAlias) {
          setError(rtl ? 'هر نگاشت حداکثر ۲۰ عبارت می‌پذیرد. زبان و مرز واژه‌ها را بررسی کنید.'
            : 'Use up to 20 phrases per mapping. Check the language and word boundaries.');
          return;
        }
        const entry = { ...editing, aliases };
        const entries = config.entries.some(row => row.id === entry.id)
          ? config.entries.map(row => row.id === entry.id ? entry : row) : [...config.entries, entry];
        void save({ ...config, entries }).then(saved => { if (saved) setEditing(null); });
      }}>
        <ul aria-label={rtl ? 'عبارت‌های شنیده‌شده' : 'Recognized phrases'}>
          {editing.aliases.map((alias, index) => <li key={index}><bdi>{alias}</bdi>{' '}
            <button type="button" aria-label={(rtl ? 'حذف عبارت ' : 'Remove phrase ') + alias}
              onClick={() => setEditing({ ...editing, aliases: editing.aliases.filter((_, position) => position !== index) })}>×</button>
          </li>)}
        </ul>
        <label>{rtl ? 'افزودن عبارت شنیده‌شده' : 'Add recognized phrase'}
          <input dir="auto" placeholder={rtl ? 'ویس کلیپ' : 'voice clip'} value={aliasText}
            onChange={event => setAliasText(event.target.value)} onKeyDown={event => {
              if (event.key !== 'Enter' || event.nativeEvent.isComposing) return;
              event.preventDefault();
              const alias = aliasText.trim();
              if (alias) { setEditing({ ...editing, aliases: [...editing.aliases, alias] }); setAliasText(''); }
            }} />
        </label>
        <button type="button" disabled={!aliasText.trim()} onClick={() => {
          setEditing({ ...editing, aliases: [...editing.aliases, aliasText.trim()] }); setAliasText('');
        }}>{rtl ? 'افزودن به برچسب‌ها' : 'Add to phrases'}</button>
        <label><input type="checkbox" checked={editing.enabled} onChange={event =>
          setEditing({ ...editing, enabled: event.target.checked })} />{rtl ? 'نگاشت فعال' : 'Mapping enabled'}</label>
        <label>{rtl ? 'جایگزین' : 'Replacement'} <input required dir="auto" placeholder="VoiceClip"
          value={editing.replacement} onChange={event => setEditing({ ...editing, replacement: event.target.value })} /></label>
        <label>{rtl ? 'زبان عبارت ورودی' : 'Phrase language'}
          <select value={editing.scope} onChange={event => setEditing({ ...editing, scope: event.target.value as Entry['scope'] })}>
            <option value="fa">فارسی</option><option value="en">English</option>
            <option value="both">{rtl ? 'هر دو' : 'Both'}</option>
          </select>
        </label>
        <button type="submit">{rtl ? 'ذخیره' : 'Save'}</button>
        <button type="button" onClick={() => setEditing(null)}>{rtl ? 'انصراف' : 'Cancel'}</button>
      </form>}
    </fieldset>}
  </details>;
}
