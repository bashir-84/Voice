import { useEffect, useRef, useState } from 'react';
import { fingerprint, playbackRecord, type PlaybackRecord } from './audioQueueStorage';

export function seekAudio(audio: HTMLAudioElement, milliseconds: number) {
  if (!Number.isFinite(milliseconds) || !Number.isFinite(audio.duration)) return;
  audio.currentTime = Math.max(0, Math.min(audio.duration, milliseconds / 1000));
}

export function TranscriptPlayer({ id, file, rtl }: { id: string; file?: File; rtl: boolean }) {
  const [timing, setTiming] = useState<PlaybackRecord>();
  const [linked, setLinked] = useState<File>();
  const [url, setUrl] = useState('');
  const [error, setError] = useState('');
  const [sync, setSync] = useState(true);
  const [position, setPosition] = useState(-1);
  const [loading, setLoading] = useState(true);
  const selection = useRef(0);
  const audio = useRef<HTMLAudioElement>(null);
  useEffect(() => {
    let live = true;
    void playbackRecord(id).then(value => {
      if (live && value?.version === 1) setTiming(value);
    }).catch(() => {
      if (live) setError(rtl ? 'خواندن زمان‌بندی ممکن نشد.' : 'Could not load timing.');
    }).finally(() => { if (live) setLoading(false); });
    return () => { live = false; selection.current++; };
  }, [id]);
  useEffect(() => {
    const source = linked ?? file ?? timing?.linkedFile;
    if (!source || !timing) return;
    const objectUrl = URL.createObjectURL(source);
    setUrl(objectUrl);
    setPosition(-1);
    return () => URL.revokeObjectURL(objectUrl);
  }, [file, linked, timing]);

  return <section aria-label={rtl ? 'پخش فایل صوتی' : 'Audio playback'}>
    {loading && <p role="status">{rtl ? 'در حال خواندن زمان‌بندی…' : 'Loading timing…'}</p>}
    {!loading && !timing && <p>{rtl ? 'برای این متن زمان‌بندی ذخیره نشده است.' : 'No timing is saved for this transcript.'}</p>}
    {timing && !url && <label>{rtl ? 'صوت در دسترس نیست. فایل اصلی را دوباره انتخاب کنید.' : 'Audio unavailable. Select the original file again.'}
      <input type="file" accept="audio/*,.m4a,.wav" onChange={event => {
        const selected = event.target.files?.[0];
        event.target.value = '';
        if (!selected) return;
        const attempt = ++selection.current;
        setError('');
        void fingerprint(selected).then(value => {
          if (selection.current !== attempt) return;
          if (value === timing.fingerprint) {
            setLinked(selected);
            void playbackRecord(id, { ...timing, linkedFile: selected }).catch(() => {
              if (selection.current === attempt) setError(rtl ? 'ذخیرهٔ پیوند برای اجرای بعدی ممکن نشد.' : 'Could not keep this link after restart.');
            });
          } else setError(rtl ? 'محتوای فایل با صوت تبدیل‌شده یکسان نیست.' : 'This file does not match the transcribed audio.');
        }).catch(() => {
          if (selection.current === attempt) setError(rtl ? 'خواندن فایل ممکن نشد.' : 'Could not read the file.');
        });
      }} />
    </label>}
    {error && <p role="alert">{error}</p>}
    {timing && url && <>
      <audio ref={audio} controls preload="metadata" src={url}
        onTimeUpdate={event => setPosition(event.currentTarget.currentTime * 1000)}
        onError={() => setError(rtl ? 'پخش این فایل در دسترس نیست.' : 'Playback is unavailable for this file.')} />
      <label><input type="checkbox" checked={sync} onChange={event => setSync(event.target.checked)} />
        {rtl ? 'همگام‌سازی متن و صدا' : 'Sync text and audio'}
      </label>
      <p>{rtl ? 'زمان‌بندی متن اصلی' : 'Original transcript timing'}</p>
      <ul style={{ maxHeight: '12rem', overflowY: 'auto' }}>
        {timing.segments.map(segment => {
          const active = sync && position >= segment.startMs && position < segment.endMs;
          const seconds = Math.floor(segment.startMs / 1000);
          return <li key={segment.id} aria-current={active ? 'true' : undefined}
            style={active ? { background: 'var(--cream)' } : undefined}>
            <button type="button" dir="ltr" onClick={() => {
              if (audio.current) seekAudio(audio.current, segment.startMs);
            }}>{Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, '0')}</button>{' '}
            <bdi>{segment.originalText}</bdi>
          </li>;
        })}
      </ul>
    </>}
  </section>;
}

