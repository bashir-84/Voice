type SavedRow = {
  id: string;
  file: File;
  language: 'fa' | 'en' | 'fa,en';
  status: 'pending' | 'queued' | 'processing' | 'done' | 'failed' | 'cancelled';
  selected: boolean;
  message?: string;
};

const databaseName = 'voiceclip-audio-queue-v1';
let operation = Promise.resolve();
function database(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(databaseName, 1);
    request.onupgradeneeded = () => request.result.createObjectStore('queue');
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

export async function readQueue(): Promise<SavedRow[]> {
  const db = await database();
  try {
    return await new Promise((resolve, reject) => {
      const request = db.transaction('queue', 'readonly').objectStore('queue').get('rows');
      request.onsuccess = () => resolve(Array.isArray(request.result) ? request.result : []);
      request.onerror = () => reject(request.error);
    });
  } finally { db.close(); }
}

export function saveQueue(rows: SavedRow[]): Promise<void> {
  const snapshot = rows.map(row => ({ ...row, selected: false }));
  const next = operation.catch(() => {}).then(async () => {
    const db = await database();
    try {
      await new Promise<void>((resolve, reject) => {
        const transaction = db.transaction('queue', 'readwrite');
        transaction.objectStore('queue').put(snapshot, 'rows');
        transaction.oncomplete = () => resolve();
        transaction.onerror = () => reject(transaction.error);
        transaction.onabort = () => reject(transaction.error);
      });
    } finally { db.close(); }
  });
  operation = next;
  return next;
}


export type TimedResult = {
  version: number;
  text: string;
  segments: { id: number; startMs: number; endMs: number; source: string; originalText: string }[];
};
export type PlaybackRecord = Pick<TimedResult, 'version' | 'segments'> & { fingerprint: string; linkedFile?: File };

export async function fingerprint(file: File, onProgress?: (fraction: number) => void) {
  let digest = new Uint8Array(32);
  for (let offset = 0; offset < file.size; offset += 1024 * 1024) {
    const bytes = new Uint8Array(await file.slice(offset, offset + 1024 * 1024).arrayBuffer());
    const block = new Uint8Array(digest.length + bytes.length);
    block.set(digest);
    block.set(bytes, digest.length);
    digest = new Uint8Array(await crypto.subtle.digest('SHA-256', block));
    onProgress?.((offset + bytes.length) / file.size);
  }
  return file.size + ':' + Array.from(digest, byte => byte.toString(16).padStart(2, '0')).join('');
}

export async function playbackRecord(id: string, record?: PlaybackRecord | null): Promise<PlaybackRecord | undefined> {
  const db = await database();
  try {
    return await new Promise((resolve, reject) => {
      const tx = db.transaction('queue', record !== undefined ? 'readwrite' : 'readonly');
      const store = tx.objectStore('queue');
      const request = record === null ? store.delete('timing:' + id) : record ? store.put(record, 'timing:' + id) : store.get('timing:' + id);
      tx.oncomplete = () => resolve(record ?? request.result);
      tx.onabort = () => reject(tx.error);
      tx.onerror = () => reject(tx.error);
    });
  } finally { db.close(); }
}

