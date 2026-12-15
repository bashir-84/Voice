import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { convertFileSrc, invoke } from '@tauri-apps/api/core';
import { seekAudio } from './TranscriptPlayer';

export type MeetingLine = { id: string; source: string; seconds: number; end?: number | null; text: string };
type Annotations = {
  notes: string;
  names: Record<string, string>;
  labels: Record<string, string>;
  marks: Record<string, { ms: number; title: string }>;
};
type Change = { kind: 'notes'; value: string }
  | { kind: 'name' | 'label' | 'title'; key: string; value: string }
  | { kind: 'bookmark'; key: string; ms: number };

function apply(data: Annotations, change: Change): Annotations {
  if (change.kind === 'notes') return { ...data, notes: change.value };
  const key = change.key;
  if (change.kind === 'bookmark') return { ...data, marks: { ...data.marks, [key]: data.marks[key] ?? { ms: change.ms, title: '' } } };
  if (change.kind === 'title') return { ...data, marks: { ...data.marks, [key]: { ...data.marks[key], title: change.value } } };
  const field = change.kind === 'name' ? 'names' : 'labels';
  return { ...data, [field]: { ...data[field], [key]: change.value } };
}

// Keep pending field changes across tab switches. A failed write stays retryable.
type Queue = { pending: Map<string, Change>; running?: Promise<void>; notify?: () => void; failed: boolean };
const queues = new Map<string, Queue>();
function drain(id: string, queue: Queue) {
  if (queue.running) return queue.running;
  queue.failed = false;
  queue.running = (async () => {
    while (queue.pending.size) {
      const [key, change] = queue.pending.entries().next().value!;
      await invoke('meeting_annotations', { id, change });
      if (queue.pending.get(key) === change) queue.pending.delete(key);
    }
  })().catch(() => { queue.failed = true; }).finally(() => {
    queue.running = undefined;
    queue.notify?.();
    if (!queue.notify && !queue.pending.size) queues.delete(id);
  });
  queue.notify?.();
  return queue.running;
}

function useAnnotations(id: string) {
  const [data, setData] = useState<Annotations>();
  const [loadError, setLoadError] = useState(false);
  const [attempt, retry] = useState(0);
  const [, refresh] = useState(0);
  const [queue] = useState<Queue>(() => queues.get(id) ?? { pending: new Map(), failed: false });
  useEffect(() => {
    queues.set(id, queue);
    let active = true;
    queue.notify = () => refresh(n => n + 1);
    setLoadError(false);
    void (async () => {
      await queue.running;
      if (!active) return;
      const saved = await invoke<Annotations>('meeting_annotations', { id, change: null });
      if (active) setData([...queue.pending.values()].reduce(apply, saved));
    })().catch(() => { if (active) setLoadError(true); });
    return () => {
      active = false;
      queue.notify = undefined;
      if (!queue.pending.size && !queue.running) queues.delete(id);
    };
  }, [id, attempt, queue]);
  function edit(change: Change) {
    queues.set(id, queue);
    setData(previous => previous && apply(previous, change));
    queue.pending.set(change.kind + ('key' in change ? change.key : ''), change);
    void drain(id, queue);
  }
  return { data, edit, loadError, failed: queue.failed, saving: !!queue.running,
    retry: () => loadError ? retry(n => n + 1) : void drain(id, queue) };
}

function clock(seconds: number) {
  const n = Math.max(0, Math.floor(seconds));
  const pad = (v: number) => String(v).padStart(2, '0');
  return (n >= 3600 ? Math.floor(n / 3600) + ':' : '') + pad(Math.floor(n / 60) % 60) + ':' + pad(n % 60);
}
const normalize = (text: string) => text.normalize('NFKC').toLowerCase()
  .replace(/[يى]/g, 'ی').replace(/ك/g, 'ک').replace(/[\u064b-\u065f]/g, '').replace(/[\s\u200c]+/g, ' ').trim();

type Props = { id: string; lines: MeetingLine[]; rtl: boolean; live: boolean; finalizing: boolean; paused: boolean };
export function MeetingTranscript({ id, lines, rtl, live, finalizing, paused }: Props) {
  const { data, edit, loadError, failed, saving, retry } = useAnnotations(id);
  const [query, setQuery] = useState('');
  const [hit, setHit] = useState('');
  const [position, setPosition] = useState(-1);
  const [playable, setPlayable] = useState(false);
  const [audioError, setAudioError] = useState(false);
  const [markError, setMarkError] = useState(false);
  const [away, setAway] = useState(false);
  const audio = useRef<HTMLAudioElement>(null);
  const saved = !live && !finalizing;
  const url = useMemo(() => saved ? convertFileSrc(id, 'meetingwav') : '', [saved, id]);
  useEffect(() => {
    const player = audio.current;
    if (player && url) player.src = url;
    return () => { if (player) { player.pause(); player.removeAttribute('src'); player.load(); } };
  }, [url]);
  const sourceTitle = (source: string) => source === 'microphone'
    ? (rtl ? 'من / میکروفون' : 'Me / Microphone') : (rtl ? 'صدای سیستم' : 'System audio');
  const name = (source: string) => data?.names[source]?.trim() || sourceTitle(source);
  const matches = useMemo(() => {
    const needle = normalize(query);
    const found: number[] = [];
    if (needle) lines.forEach((line, i) => { if (normalize(line.text).includes(needle)) found.push(i); });
    return found;
  }, [query, lines]);
  const result = matches.findIndex(i => lines[i].id === hit);
  const tracks = useMemo(() => {
    const grouped = new Map<string, MeetingLine[]>();
    if (!saved) return grouped;
    for (const line of lines) {
      const track = grouped.get(line.source) ?? [];
      track.push(line);
      grouped.set(line.source, track);
    }
    return grouped;
  }, [lines, saved]);
  const current = useMemo(() => {
    const ids = new Set<string>();
    if (position < 0) return ids;
    const candidates: MeetingLine[] = [];
    for (const track of tracks.values()) {
      let low = 0, high = track.length;
      while (low < high) {
        const mid = (low + high) >>> 1;
        if (track[mid].seconds <= position) low = mid + 1;
        else high = mid;
      }
      if (low) candidates.push(track[low - 1]);
    }
    const latest = Math.max(...candidates.map(line => line.seconds));
    for (const line of candidates) {
      if (line.end != null ? line.end > position : line.seconds === latest) ids.add(line.id);
    }
    return ids;
  }, [tracks, position]);
  function seek(seconds: number, reveal = false) {
    if (!audio.current || !playable) return;
    seekAudio(audio.current, seconds * 1000);
    setPosition(audio.current.currentTime);
    if (reveal && lines.length) {
      const after = lines.findIndex(line => line.seconds > seconds);
      go(after < 0 ? lines.length - 1 : Math.max(0, after - 1));
    }
  }
  function mark() {
    setMarkError(false);
    const key = crypto.randomUUID();
    void invoke<number>('meeting_position', { id }).then(ms => edit({ kind: 'bookmark', key, ms }))
      .catch(() => setMarkError(true));
  }
  const scroller = useRef<HTMLDivElement>(null);
  const heights = useRef(new Map<string, number>());
  const [revision, measureAgain] = useState(0);
  const [viewport, setViewport] = useState({ top: 0, height: 300 });
  const follow = useRef(live);
  const anchor = useRef<{ id: string; offset: number } | null>(null);
  const offsets = useMemo(() => {
    const positions = [0];
    for (const line of lines) positions.push(positions[positions.length - 1] + (heights.current.get(line.id) ?? 44));
    return positions;
  }, [lines, revision]);
  function rowAt(position: number) {
    let low = 0;
    let high = lines.length;
    while (low < high) {
      const middle = Math.floor((low + high) / 2);
      if (offsets[middle + 1] <= position) low = middle + 1;
      else high = middle;
    }
    return low;
  }
  const start = rowAt(Math.max(0, viewport.top - 480));
  const end = Math.min(lines.length, rowAt(viewport.top + viewport.height + 480) + 1);

  useLayoutEffect(() => {
    const node = scroller.current;
    if (!node) return;
    if (live && follow.current) node.scrollTop = node.scrollHeight;
    else if (anchor.current) {
      const index = lines.findIndex(line => line.id === anchor.current?.id);
      if (index >= 0) node.scrollTop = offsets[index] + anchor.current.offset;
    }
    setViewport(previous => previous.top === node.scrollTop && previous.height === node.clientHeight
      ? previous : { top: node.scrollTop, height: node.clientHeight });
  }, [offsets, live]);

  useLayoutEffect(() => {
    const node = scroller.current;
    if (!node) return;
    let width = node.clientWidth;
    const observer = new ResizeObserver(entries => {
      let changed = false;
      if (node.clientWidth !== width) {
        width = node.clientWidth;
        heights.current.clear();
        changed = true;
      }
      for (const { target } of entries) {
        const id = (target as HTMLElement).dataset.meetingLine;
        if (!id) continue;
        const height = target.getBoundingClientRect().height;
        if (height > 0 && heights.current.get(id) !== height) {
          heights.current.set(id, height);
          changed = true;
        }
      }
      if (changed) measureAgain(value => value + 1);
      setViewport(previous => previous.height === node.clientHeight ? previous
        : { top: node.scrollTop, height: node.clientHeight });
    });
    observer.observe(node);
    node.querySelectorAll('[data-meeting-line]').forEach(row => observer.observe(row));
    return () => observer.disconnect();
  }, [lines, start, end]);

  function go(index: number) {
    const node = scroller.current;
    if (!node || !lines[index]) return;
    follow.current = false;
    setAway(true);
    anchor.current = { id: lines[index].id, offset: 0 };
    node.scrollTop = offsets[index];
    setViewport({ top: node.scrollTop, height: node.clientHeight });
  }
  function step(delta: number) {
    if (!matches.length) return;
    const index = matches[(result < 0 ? (delta > 0 ? 0 : matches.length - 1) : (result + delta + matches.length) % matches.length)];
    setHit(lines[index].id);
    go(index);
  }
  return <section className="meeting-reader">
    {saved && <audio controls preload="metadata" ref={audio}
      aria-label={rtl ? 'پخش جلسه' : 'Meeting playback'}
      onLoadedMetadata={event => { setPlayable(Number.isFinite(event.currentTarget.duration)); setAudioError(false); }}
      onTimeUpdate={event => { if (!event.currentTarget.ended) setPosition(event.currentTarget.currentTime); }}
      onEnded={() => setPosition(-1)}
      onError={() => { setPlayable(false); setAudioError(true); }} />}
    {audioError && <small role="status">{rtl ? 'صدای ذخیره‌شده برای پخش در دسترس نیست.' : 'Saved audio is unavailable.'}</small>}
    <div className="meeting-tools">
      <input type="search" dir="auto" value={query} placeholder={rtl ? 'جست‌وجو در متن' : 'Search transcript'}
        aria-label={rtl ? 'جست‌وجو در متن' : 'Search transcript'}
        onChange={e => { setQuery(e.target.value); setHit(''); }}
        onKeyDown={e => { if (e.key === 'Enter' && !e.nativeEvent.isComposing) { e.preventDefault(); step(e.shiftKey ? -1 : 1); } }} />
      <output aria-label={rtl ? 'تعداد خطوط یافت‌شده' : 'Matching lines'} dir="ltr">{result >= 0 ? (result + 1) + ' / ' : ''}{matches.length}</output>
      <button type="button" disabled={!matches.length} onClick={() => step(-1)}>{rtl ? 'قبلی' : 'Previous'}</button>
      <button type="button" disabled={!matches.length} onClick={() => step(1)}>{rtl ? 'بعدی' : 'Next'}</button>
      {live && away && <button type="button" onClick={() => {
        follow.current = true; setAway(false); setHit(''); anchor.current = null;
        if (scroller.current) scroller.current.scrollTop = scroller.current.scrollHeight;
      }}>{rtl ? 'بازگشت به زنده' : 'Back to live'}</button>}
    </div>
    <div ref={scroller} className="meeting-transcript" tabIndex={0} role="region"
    aria-label={rtl ? 'متن جلسه' : 'Meeting transcript'}
    onScroll={event => {
      const node = event.currentTarget;
      const index = rowAt(node.scrollTop);
      follow.current = node.scrollHeight - node.clientHeight - node.scrollTop < 36;
      setAway(!follow.current);
      anchor.current = lines[index] ? { id: lines[index].id, offset: node.scrollTop - offsets[index] } : null;
      setViewport({ top: node.scrollTop, height: node.clientHeight });
    }}>
    <div aria-hidden="true" style={{ height: offsets[start] }} />
    {lines.slice(start, end).map(line => <div key={line.id} data-meeting-line={line.id}>
      <p className={line.id === hit ? 'meeting-hit' : undefined} aria-current={current.has(line.id) ? 'true' : undefined}>
        <button type="button" disabled={!playable} dir="ltr" onClick={() => seek(line.seconds)}
          aria-label={(rtl ? 'رفتن به ' : 'Seek to ') + clock(line.seconds)}>{clock(line.seconds)}</button>
        <input dir="auto" maxLength={100} disabled={!data} value={data?.labels[line.id] ?? ''}
          title={data?.labels[line.id] || name(line.source)} placeholder={name(line.source)}
          aria-label={(rtl ? 'نام دستی این خط ' : 'Manual line name ') + clock(line.seconds) + ' ' + name(line.source)}
          onChange={e => edit({ kind: 'label', key: line.id, value: e.target.value })} />
        <span dir="auto">{line.text}</span>
      </p>
    </div>)}
    <div aria-hidden="true" style={{ height: offsets[lines.length] - offsets[end] }} />
    </div>
    <div className="meeting-tools">
      {live && <button type="button" disabled={!data || paused} onClick={mark}>{rtl ? 'نشانه‌گذاری' : 'Bookmark'}</button>}
      {markError && <small role="alert">{rtl ? 'زمان نشانه دریافت نشد.' : 'Could not get recording position.'}</small>}
      {(loadError || failed) ? <small role="alert">
        {loadError ? (rtl ? 'خواندن یادداشت‌ها ناموفق بود.' : 'Could not read annotations.')
          : (rtl ? 'تغییرات ذخیره نشد.' : 'Changes not saved.')}
        <button type="button" onClick={retry}>{rtl ? 'تلاش مجدد' : 'Retry'}</button>
      </small> : data && <small role="status">{saving ? (rtl ? 'در حال ذخیره…' : 'Saving…') : (rtl ? 'ذخیرهٔ خودکار' : 'Autosave')}</small>}
    </div>
    {data && <>
      <details>
        <summary>{rtl ? 'نام‌گذاری دستی منابع' : 'Manual source names'}</summary>
        {['microphone', 'system'].map(key => <label key={key}>{sourceTitle(key)}
          <input dir="auto" maxLength={100} value={data.names[key] ?? ''} placeholder={sourceTitle(key)}
            onChange={e => edit({ kind: 'name', key, value: e.target.value })} />
        </label>)}
      </details>
      <details>
        <summary>{rtl ? 'یادداشت جلسه' : 'Meeting notes'}</summary>
        <textarea dir="auto" rows={4} maxLength={250000} aria-label={rtl ? 'یادداشت جلسه' : 'Meeting notes'}
          value={data.notes} onChange={e => edit({ kind: 'notes', value: e.target.value })} />
      </details>
      {!!Object.keys(data.marks).length && <details open>
        <summary>{rtl ? 'نشانه‌ها' : 'Bookmarks'} · {Object.keys(data.marks).length}</summary>
        {Object.entries(data.marks).sort((a, b) => a[1].ms - b[1].ms).map(([key, item], i) =>
          <div key={key} className="meeting-tools">
            <button type="button" dir="ltr" disabled={!playable} onClick={() => seek(item.ms / 1000, true)}>{clock(item.ms / 1000)}</button>
            <input dir="auto" maxLength={100} placeholder={(rtl ? 'نشانه ' : 'Bookmark ') + (i + 1)}
              aria-label={(rtl ? 'عنوان نشانه ' : 'Bookmark title ') + (i + 1)} value={item.title}
              onChange={e => edit({ kind: 'title', key, value: e.target.value })} />
          </div>)}
      </details>}
    </>}
  </section>;
}

