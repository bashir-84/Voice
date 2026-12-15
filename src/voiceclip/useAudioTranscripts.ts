import { playbackRecord } from './audioQueueStorage';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useEffect, useRef, useState } from 'react';

type Summary = { id: string; name: string; updatedAt: number; revision: number };
type Transcript = Summary & { text: string };
type Pending = { row: Transcript; timer?: number; write?: Promise<boolean>; failed?: boolean };

export function useAudioTranscripts(enabled: boolean, showUnsaved: () => void) {
  const showUnsavedRef = useRef(showUnsaved);
  showUnsavedRef.current = showUnsaved;
  const [history, setHistory] = useState<Summary[]>([]);
  const [draft, setDraft] = useState<Transcript | null>(null);
  const [warning, setWarning] = useState(false);
  const [error, setError] = useState('');
  const [unsaved, setUnsaved] = useState(0);
  const [failed, setFailed] = useState(false);
  const pending = useRef(new Map<string, Pending>());
  const revisions = useRef(new Map<string, number>());
  const currentId = useRef<string | null>(null);
  const request = useRef(0);
  const deleted = useRef(new Set<string>());
  const deleting = useRef(new Map<string, Promise<void>>());
  const initialization = useRef<Promise<void> | null>(null);

  function initialize() {
    if (!initialization.current) {
      initialization.current = (async () => {
        if (!(await invoke<boolean>('audio_transcript_migration_done'))) {
          let raw: string | null | undefined;
          try { raw = localStorage.getItem('voiceclip.audio-transcripts.v1'); }
          catch { setWarning(true); }
          if (raw !== undefined) {
            let rows: unknown;
            try { rows = raw === null ? [] : JSON.parse(raw); }
            catch { rows = null; }
            // Let the database mark malformed input as skipped without changing the legacy source.
            setWarning((await invoke<number>('migrate_audio_transcripts', {
              rows: Array.isArray(rows) ? rows : [null],
            })) > 0);
          }
        }
        const rows = await invoke<Summary[]>('list_audio_transcripts');
        setHistory(current => [
          ...current,
          ...rows.filter(row => !deleted.current.has(row.id) && !current.some(item => item.id === row.id)),
        ]);
      })().catch(reason => {
        initialization.current = null;
        throw reason;
      });
    }
    return initialization.current;
  }

  function updateStatus() {
    setUnsaved(pending.current.size);
    setFailed([...pending.current.values()].some(entry => entry.failed));
  }

  function flush(id: string): Promise<boolean> {
    const entry = pending.current.get(id);
    if (!entry || deleted.current.has(id)) return Promise.resolve(true);
    window.clearTimeout(entry.timer);
    if (entry.write) return entry.write;
    entry.failed = false;
    const snapshot = entry.row;
    entry.write = (async () => {
      try {
        await initialize();
        if (deleted.current.has(id)) return true;
        const revision = await invoke<number>('save_audio_transcript', {
          row: { ...snapshot, revision: revisions.current.get(id) ?? snapshot.revision },
        });
        if (deleted.current.has(id)) return true;
        revisions.current.set(id, revision);
        if (entry.row === snapshot) pending.current.delete(id);
      } catch (reason) {
        if (deleted.current.has(id)) return true;
        entry.failed = true;
        setError(String(reason));
        return false;
      } finally {
        entry.write = undefined;
        updateStatus();
      }
      const saved = pending.current.has(id) ? await flush(id) : true;
      if (saved && [...pending.current.values()].every(item => !item.failed)) setError('');
      return saved;
    })();
    return entry.write;
  }

  async function flushAll(): Promise<boolean> {
    await Promise.all(deleting.current.values());
    const results = await Promise.all([...pending.current.keys()].map(flush));
    return results.every(Boolean) && pending.current.size === 0 && deleting.current.size === 0;
  }

  useEffect(() => {
    if (!enabled) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void initialize().catch(reason => { if (!disposed) setError(String(reason)); });
    void listen('voiceclip://flush-before-quit', () => {
      void flushAll().then(saved => {
        if (!saved) showUnsavedRef.current();
        return invoke('finish_audio_transcript_quit', { saved });
      }).catch(reason => setError(String(reason)));
    }).then(async stop => {
      if (disposed) { stop(); return; }
      unlisten = stop;
      await invoke('enable_audio_transcript_quit_flush');
    }).catch(reason => { if (!disposed) setError(String(reason)); });
    return () => {
      disposed = true;
      unlisten?.();
      for (const entry of pending.current.values()) window.clearTimeout(entry.timer);
      void flushAll();
    };
  }, [enabled]);

  function store(input: Omit<Transcript, 'revision'> & { revision?: number }, activate: boolean) {
    const row = { ...input, revision: input.revision ?? 0 };
    if (deleted.current.has(row.id)) return;
    if (activate || currentId.current === null) {
      currentId.current = row.id;
      setDraft(row);
    }
    const { id, name, updatedAt, revision } = row;
    setHistory(current => [{ id, name, updatedAt, revision }, ...current.filter(item => item.id !== id)]);
    const entry: Pending = pending.current.get(id) ?? { row };
    entry.row = row;
    window.clearTimeout(entry.timer);
    pending.current.set(id, entry);
    updateStatus();
    if (activate) entry.timer = window.setTimeout(() => { void flush(id); }, 400);
    else void flush(id);
  }

  async function open(id: string) {
    const attempt = ++request.current;
    setError('');
    try {
      const previous = currentId.current;
      if (previous) await flush(previous);
      if (attempt !== request.current || deleted.current.has(id)) return;
      let row: Transcript | null | undefined = pending.current.get(id)?.row;
      if (!row) {
        await initialize();
        row = await invoke<Transcript | null>('get_audio_transcript', { id });
      }
      if (attempt !== request.current || deleted.current.has(id) || !row) return;
      currentId.current = id;
      setDraft(pending.current.get(id)?.row ?? row);
    } catch (reason) {
      if (attempt === request.current) setError(String(reason));
    }
  }

  async function remove(id: string) {
    if (deleted.current.has(id)) return;
    const removal = removeTranscript(id);
    deleting.current.set(id, removal);
    try { await removal; }
    finally { deleting.current.delete(id); }
  }

  async function removeTranscript(id: string) {
    const entry = pending.current.get(id);
    deleted.current.add(id);
    window.clearTimeout(entry?.timer);
    try {
      await invoke('delete_audio_transcript', { id });
      await playbackRecord(id, null).catch(reason => setError(String(reason)));
      pending.current.delete(id);
      revisions.current.delete(id);
      if (currentId.current === id) {
        currentId.current = null;
        setDraft(null);
      }
      setHistory(current => current.filter(row => row.id !== id));
    } catch (reason) {
      deleted.current.delete(id);
      if (entry) entry.failed = true;
      setError(String(reason));
    } finally { updateStatus(); }
  }

  return { history, draft, store, open, remove, flushAll, unsaved, failed, warning, error };
}
