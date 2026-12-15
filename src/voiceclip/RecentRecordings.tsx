import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { Copy, FilePenLine, MoreVertical, Play } from 'lucide-react';
import { open } from '@tauri-apps/plugin-dialog';
import { Fragment, useEffect, useMemo, useRef, useState } from 'react';

type Recording = {
  id: string;
  title: string;
  name: string;
  language: string;
  starred: boolean;
  trash: boolean;
  text: string;
  createdAt: string;
  durationSecs: number;
  hasAudio: boolean;
  sizeBytes: number;
};

const normalize = (s: string) => s.normalize('NFKC').toLowerCase().replace(/[يى]/g,'ی').replace(/ك/g,'ک')
  .replace(/[\u064b-\u065fـ]/g,'').replace(/[\s\u200c]+/g,' ').trim();
const initial = { query: '', from: '', to: '', language: '', star: false, trash: false, group: false };
export function RecentRecordings({ rtl, disabled, onInsert, onSizes }: {
  rtl: boolean;
  onSizes: (sizes: number[]) => void;
  disabled: boolean;
  onInsert: (text: string) => void;
}) {
  const label = (fa: string, en: string) => rtl ? fa : en;
  const [rename, setRename] = useState<{id:string; value:string}>();
  const [openMenu, setOpenMenu] = useState<string | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [all, setRows] = useState<Recording[]>([]);
  const [limit, setLimit] = useState(100);
  const [filters, setFilters] = useState(initial);
  const [page, setPage] = useState(0);
  const [days, setDays] = useState('');
  const version = useRef(0);
  const matches = useMemo(() => {
    const q = normalize(filters.query);
    const until = filters.to ? new Date(filters.to + 'T00:00:00') : null;
    if (until) until.setDate(until.getDate()+1);
    const from = filters.from ? Date.parse(filters.from + 'T00:00:00') : -Infinity;
    return all.filter(row => row.trash === filters.trash && (!filters.star || row.starred)
      && (!filters.language || (row.language === 'fa,en' ? 'both' : row.language) === filters.language)
      && (!q || normalize(row.name + ' ' + row.text).includes(q))
      && (!filters.from || Date.parse(row.createdAt) >= from) && (!until || Date.parse(row.createdAt) < +until));
  }, [all, filters]);
  const size = limit;
  const pages = Math.ceil(matches.length / size);
  const index = Math.max(0, Math.min(page, pages - 1));
  const rows = matches.slice(index * size, (index + 1) * size);
  function resetSelection() { setRename(undefined); setSelected([]); setOpenMenu(null); setAudio(null); setNotice(''); }
  function change(patch: Partial<typeof initial>) {
    resetSelection(); setPage(0); setFilters(previous => ({ ...previous, ...patch }));
  }
  function group(row: Recording) {
    const now = new Date(), date = new Date(row.createdAt);
    const day = (d: Date) => Date.UTC(d.getFullYear(),d.getMonth(),d.getDate());
    const age = (day(now)-day(date))/86400000;
    return age === 0 ? label('امروز','Today') : age === 1 ? label('دیروز','Yesterday') :
      age <= 7 ? label('هفتهٔ گذشته','Past week') : label('قدیمی‌تر','Older');
  }
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [audio, setAudio] = useState<{ id: string; url: string } | null>(null);

  async function refresh() {
    const token = ++version.current;
    const [next, cap] = await Promise.all([invoke<Recording[]>('recent_recordings'), invoke<number>('get_history_limit')]);
    if (token !== version.current) return;
    setAudio(current => current && next.some(item => item.id === current.id) ? current : null);
    setLimit(cap);
    setRows(next);
    setSelected([]);
    setRename(undefined);
    setOpenMenu(null);
    onSizes(next.reduce((totals, row) => {
      totals[Number(row.trash)] += row.sizeBytes;
      return totals;
    }, [0, 0]));
  }

  useEffect(() => {
    const unlisten = listen('voiceclip://history', () => {
      void refresh().catch(error => setError(String(error)));
    });
    return () => { version.current++; void unlisten.then(cleanup => cleanup()).catch(() => {}); };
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

  function manage(action: string, ids: string[], value?: string) {
    if (!ids.length || busy || disabled) return;
    const question = action === 'purge' ? label('صوت و متن برای همیشه پاک می‌شوند و قابل بازیابی نیستند.','Permanently erase audio and text? This cannot be undone.') :
      action === 'cleanup' ? label('ضبط‌های قدیمی بدون ستاره در کل تاریخچه به سطل منتقل شوند؟','Move old unstarred recordings across all history to trash?') :
      action === 'trash' ? label('انتقال صوت و متن به سطل؟','Move audio and text to trash?') : '';
    if (question && !window.confirm(question + ' · ' + ids.length + ' ' + label('مورد','items'))) return;
    setOpenMenu(null);
    if (audio && ids.includes(audio.id)) setAudio(null);
    void run(async () => {
      await invoke('manage_recordings', { ids, action, value, days: action === 'cleanup' ? Number(days) : null, confirmed: !!question });
      if (action === 'cleanup') setDays('');
      await refresh();
    });
  }
  const cleanup = useMemo(() => Number.isInteger(+days) && +days > 0 && +days <= 36500 ?
    all.filter(row => !row.trash && !row.starred && row.id !== audio?.id &&
      Date.parse(row.createdAt) < Date.now() - Number(days)*86400000).map(row => row.id) : [], [days, all, audio]);
  const chosen = new Set(selected);
  const locked = busy || disabled;
  return <section className="recording-history" aria-labelledby="history-heading">
    <div className="history-heading">
      <h1 id="history-heading">{label('ضبط‌های اخیر', 'Recent recordings')}</h1>
      <span className="status"><i />{matches.length.toLocaleString('en-US')} {label('مورد', 'items')}</span>
    </div>
    <details className="history-tools" onToggle={e => {
      if (!e.currentTarget.open) { change(initial); setDays(''); }
    }}>
      <summary>{label('جست‌وجو، فیلتر و سطل','Search, filters and trash')}</summary>
      <fieldset disabled={busy}>
        <input type="search" dir="auto" aria-label={label('جست‌وجو','Search')} placeholder={label('کل تاریخچه، عنوان و متن','All history, title and text')}
          value={filters.query} onChange={e => change({query:e.target.value})}/>
        <label>{label('از','From')} <input type="date" value={filters.from} onChange={e => change({from:e.target.value})}/></label>
        <label>{label('تا','To')} <input type="date" value={filters.to} onChange={e => change({to:e.target.value})}/></label>
        <select aria-label={label('زبان','Language')} value={filters.language} onChange={e => change({language:e.target.value})}>
          <option value="">{label('همهٔ زبان‌ها','All languages')}</option><option value="fa">فارسی</option><option value="en">English</option><option value="both">{label('هر دو','Both')}</option>
        </select>
        {(['star','group','trash'] as const).map(key => <label key={key}><input type="checkbox" checked={filters[key]} onChange={e => change({[key]:e.target.checked})}/>
          {key==='star' ? label('ستاره‌دار','Starred') : key==='group' ? label('گروه‌بندی','Group by date') : label('سطل','Trash')}</label>)}
        <button type="button" onClick={() => change(initial)}>{label('پاک کردن فیلترها','Reset filters')}</button>
        {!filters.trash && <label>{label('پاکسازی دستی کل تاریخچه، قدیمی‌تر از','Manual cleanup across history, older than')}
          <input type="number" min="1" max="36500" value={days} onChange={e => setDays(e.target.value)}/>{label('روز','days')}</label>}
        {!filters.trash && days && <button type="button" disabled={locked || !cleanup.length} onClick={() => manage('cleanup',cleanup)}>
          {label('انتقال بدون ستاره‌ها به سطل','Trash unstarred')} ({cleanup.length})</button>}
      </fieldset>
    </details>
    {rows.length > 0 && <div className="history-selection">
      <label className="check"><input type="checkbox" checked={selected.length === rows.length}
        onChange={event => setSelected(event.target.checked ? rows.map(row => row.id) : [])} />
        {label('انتخاب همهٔ این صفحه','Select this page')} ({rows.length})</label>
      {pages > 1 && <>
        <button disabled={index===0 || busy} onClick={() => {resetSelection(); setPage(index-1);}}>{label('قبلی','Previous')}</button>
        <bdi dir="ltr">{index+1} / {pages}</bdi>
        <button disabled={index+1>=pages || busy} onClick={() => {resetSelection(); setPage(index+1);}}>{label('بعدی','Next')}</button>
      </>}
      {!!selected.length && <>
        <button disabled={locked} onClick={() => manage(filters.trash?'restore':'trash', selected)}>
          {filters.trash ? label('بازیابی','Restore') : label('انتقال به سطل','Move to trash')} ({selected.length})</button>
        {filters.trash ? <button disabled={locked} onClick={() => manage('purge',selected)}>{label('حذف دائمی','Erase permanently')} ({selected.length})</button>
          : <button disabled={locked} onClick={() => void run(async () => {
            const destination = await open({ directory: true, multiple: false });
            if (typeof destination !== 'string') return;
            const count = await invoke<number>('export_recordings',{ ids:selected, destination });
            setNotice(label('متن‌های ذخیره‌شده','Texts exported') + ' ' + count + ' / ' + selected.length);
          })}>{label('خروجی متن','Export TXT')} ({selected.length})</button>}
      </>}
    </div>}
    {rename && <form className="history-selection" onSubmit={e => { e.preventDefault(); manage('rename',[rename.id],rename.value); }}>
      <input autoFocus maxLength={100} dir="auto" aria-label={label('نام نمایشی','Display name')} value={rename.value}
        onChange={e => setRename({...rename,value:e.target.value})}/>
      <button disabled={locked}>{label('ذخیره','Save')}</button>
      <button type="button" onClick={() => setRename(undefined)}>{label('لغو','Cancel')}</button>
    </form>}
    <div className="history-list" key={index}>
      {rows.length === 0 && <p>{label('موردی یافت نشد.', 'No recordings found.')}</p>}
      {rows.map((row,i) => {
        const date = new Date(row.createdAt);
        const dateLabel = Number.isNaN(date.valueOf()) ? row.createdAt :
          date.toLocaleString(rtl ? 'fa-IR-u-nu-latn' : 'en-US', { dateStyle: 'medium', timeStyle: 'short' });
        const seconds = Math.floor(row.durationSecs);
        const duration = seconds > 0 ? ` · ${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}` : '';
        const status = row.title === 'cancelled' ? label('ضبط لغو شد', 'Recording cancelled') :
          row.hasAudio ? label('متنی برای این ضبط ذخیره نشده است', 'No transcript saved for this recording') : label('صوت و متن در دسترس نیست', 'Audio and text unavailable');
        const size = row.sizeBytes >= 1048576 ? `${(row.sizeBytes / 1048576).toFixed(1)} MB`
          : `${Math.ceil((row.sizeBytes ?? 0) / 1024)} KB`;
        return <Fragment key={row.id}>
          {filters.group && (!i || group(rows[i-1]) !== group(row)) && <strong>{group(row)}</strong>}
          <article className="recording-row">
          <input type="checkbox" checked={chosen.has(row.id)} aria-label={label('انتخاب ضبط', 'Select recording') + ' ' + dateLabel}
            onChange={event => {
              const checked = event.target.checked;
              setSelected(current => checked ? [...current, row.id] : current.filter(id => id !== row.id));
            }} />
          <div className="recording-summary">
            <p dir="auto" title={row.text || status}>{row.starred && '★ '}{row.name && <bdi>{row.name.slice(0,24)} · </bdi>}{row.text.trim() ? row.text : status}</p>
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
            {row.text && <button type="button" title={label('نمایش در ویرایشگر', 'Show in editor')}
              aria-label={label('نمایش در ویرایشگر', 'Show in editor')}
              disabled={busy || disabled} onClick={() => onInsert(row.text)}><FilePenLine size={16} /></button>}
            <div className="recording-menu">
              <button type="button" aria-label={label('گزینه‌های بیشتر', 'More options')}
                aria-expanded={openMenu === row.id} disabled={busy || disabled}
                onClick={() => setOpenMenu(current => current === row.id ? null : row.id)}>
                <MoreVertical size={16} />
              </button>
              {openMenu === row.id && <div className="recording-menu-items" dir={rtl?'rtl':'ltr'}
                onKeyDown={e => { if (e.key === 'Escape') setOpenMenu(null); }}>
                {row.trash ? <button onClick={() => manage('restore',[row.id])}>{label('بازیابی','Restore')}</button> : <>
                <button onClick={() => manage(row.starred?'unstar':'star',[row.id])}>{row.starred ? label('حذف ستاره','Unstar') : label('ستاره‌گذاری','Star')}</button>
                <button onClick={() => { setOpenMenu(null); setRename({id:row.id,value:row.name}); }}>{label('تغییر نام','Rename')}</button>
                {row.hasAudio && <button type="button" onClick={() => {
                  setOpenMenu(null);
                  void run(async () => {
                    const text = await invoke<string>('retry_recording', { id: row.id });
                    await refresh();
                    setNotice(text.trim() ? label('تبدیل انجام شد.', 'Transcription complete.') : label('گفتاری تشخیص داده نشد.', 'No speech detected.'));
                  });
                }}>{label('تبدیل دوباره', 'Transcribe again')}</button>}
                <button type="button" onClick={() => { setOpenMenu(null); manage('trash',[row.id]); }}>
                  {label('انتقال به سطل', 'Move to trash')}</button></>}
              </div>}
            </div>
          </div>
          <small className="recording-meta hint" dir="ltr">{dateLabel}{duration} · {size}</small>
          {audio?.id === row.id && <audio controls autoPlay src={audio.url} />}
        </article></Fragment>;
      })}
      {busy && <p role="status">{label('در حال انجام…', 'Working…')}</p>}
      {notice && <p role="status">{notice}</p>}
      {error && <p className="error" role="alert">{error}</p>}
    </div>
  </section>;
}

