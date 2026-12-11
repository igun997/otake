// Uploads of files into the workspaces: one file after the other, each through an upload session, with its progress.
// The store lives outside every dialog and view, so an upload goes on when the dialog that started it closes.
import { api, putBytes, type Entry, type PutAnswer, type UploadSession } from '../api';
import { errorMessage } from '../util';
import { session } from './session.svelte';
import { toasts } from './toasts.svelte';
import { workspace } from './workspace.svelte';

/** The largest file, in bytes, for everyone except an administrator of a server (who gets the server's limit). */
export const MAX_UPLOAD = 300 * 1024 * 1024;
/** Bytes per part when the session does not give a chunk size. */
const PART_BYTES = 8 * 1024 * 1024;
/** How often a part that failed is sent again before the upload counts as failed. */
const PART_RETRIES = 3;

export type UploadState = 'queued' | 'uploading' | 'done' | 'failed';
export type UploadItem = {
  id: number;
  workspaceId: string;
  name: string;
  /** The folder in the workspace. Undefined: the server's default, the attachments folder. */
  dir: string | undefined;
  size: number;
  file: File;
  state: UploadState;
  /** Bytes the server or the bucket has taken, plus what is on its way. */
  sent: number;
  mode: 'direct' | 'server' | null;
  /** The upload session of the current attempt, given up when the upload fails or is cancelled. */
  sessionId: string | null;
  /** The path the file was stored at, once done. */
  path: string | null;
  /** Why it failed. */
  error: string;
};

/** The largest file this caller may send: the server's limit for an administrator of a server, MAX_UPLOAD otherwise. */
export async function uploadLimit(): Promise<number> {
  if (!session.admin || session.mode !== 'server') return MAX_UPLOAD;
  try {
    return (await api.storage()).max_upload;
  } catch {
    // The server still refuses what is over its own limit, so the default is the safe answer here.
    return MAX_UPLOAD;
  }
}

/** The address of one part: the session URL with the offset the part starts at. */
function partUrl(url: string, offset: number): string {
  const target = new URL(url, window.location.href);
  target.searchParams.set('offset', String(offset));
  return target.href;
}

type PartBody = { received?: unknown; message?: unknown };

/** The JSON body of an answer, or an empty one when it has no JSON. */
function bodyOf(text: string): PartBody {
  try {
    return (JSON.parse(text) as PartBody | null) ?? {};
  } catch {
    return {};
  }
}

/** The reason a bucket gave for a refused PUT: its own message when it has one. */
function bucketReason(answer: PutAnswer): string {
  const message = /<Message>([^<]*)<\/Message>/.exec(answer.text)?.[1];
  if (!message) return `Upload refused by the bucket (${answer.status}).`;
  return `Upload refused by the bucket (${answer.status}): ${message}`;
}

function partReason(answer: PutAnswer): string {
  if (answer.status === 0) return 'The connection to the server was lost.';
  const message = bodyOf(answer.text).message;
  return typeof message === 'string' ? message : `Upload failed (${answer.status}).`;
}

/** Why a request failed, as the user should read it. A fetch that never answered is a TypeError. */
function reasonOf(err: unknown): string {
  if (err instanceof TypeError) return 'Could not reach the server.';
  return errorMessage(err);
}

class UploadStore {
  items = $state<UploadItem[]>([]);
  #next = 1;
  #running = false;
  /** Aborts the transfer in flight, by item id. */
  #controllers = new Map<number, AbortController>();
  /** Answers the call that queued an item: the name it was stored under, or null when it did not land. */
  #settlers = new Map<number, (entry: Entry | null) => void>();

  /** Queues `files` for `workspaceId` in `dir`. Resolves with the names stored; the failed ones are left out. */
  async add(workspaceId: string, files: File[], dir: string | undefined): Promise<string[]> {
    return (await this.addEntries(workspaceId, files, dir)).map((entry) => entry.name);
  }

  /** As `add`, resolving with the entries stored: a caller that needs where each file went. */
  async addEntries(workspaceId: string, files: File[], dir: string | undefined): Promise<Entry[]> {
    const landed: Promise<Entry | null>[] = [];
    for (const file of files) {
      const id = this.#next++;
      const { promise, resolve } = Promise.withResolvers<Entry | null>();
      this.#settlers.set(id, resolve);
      landed.push(promise);
      this.items.push({
        id,
        workspaceId,
        name: file.name,
        dir,
        size: file.size,
        file,
        state: 'queued',
        sent: 0,
        mode: null,
        sessionId: null,
        path: null,
        error: '',
      });
    }
    void this.#pump();
    const entries = await Promise.all(landed);
    return entries.filter((entry): entry is Entry => entry !== null);
  }

  /** Stops an upload that is queued or in flight, and takes it off the list. What was sent is removed. */
  cancel(id: number): void {
    this.#controllers.get(id)?.abort();
    this.#settle(id, null);
    this.#remove(id);
  }

  /** Takes a finished or failed upload off the list. */
  dismiss(id: number): void {
    this.#remove(id);
  }

  /** Sends a failed upload again, as a new session. */
  retry(id: number): void {
    const item = this.#item(id);
    if (!item || item.state !== 'failed') return;
    item.state = 'queued';
    item.error = '';
    void this.#pump();
  }

  /** Takes the uploads that are done off the list. */
  clearDone(): void {
    this.items = this.items.filter((item) => item.state !== 'done');
  }

  #item(id: number): UploadItem | undefined {
    return this.items.find((item) => item.id === id);
  }

  #remove(id: number): void {
    const index = this.items.findIndex((item) => item.id === id);
    if (index !== -1) this.items.splice(index, 1);
  }

  #settle(id: number, entry: Entry | null): void {
    this.#settlers.get(id)?.(entry);
    this.#settlers.delete(id);
  }

  #nextQueued(): number | undefined {
    return this.items.find((item) => item.state === 'queued')?.id;
  }

  async #pump(): Promise<void> {
    if (this.#running) return;
    this.#running = true;
    try {
      for (let id = this.#nextQueued(); id !== undefined; id = this.#nextQueued()) {
        await this.#run(id);
      }
    } finally {
      this.#running = false;
    }
  }

  async #run(id: number): Promise<void> {
    const item = this.#item(id);
    if (!item) return;
    const controller = new AbortController();
    this.#controllers.set(id, controller);
    item.state = 'uploading';
    item.sent = 0;
    item.error = '';
    item.mode = null;
    item.sessionId = null;
    try {
      const entry: Entry = await this.#transfer(item, controller.signal);
      item.state = 'done';
      item.sent = item.size;
      item.path = entry.path;
      this.#settle(id, entry);
      if (item.workspaceId === session.workspaceId) void workspace.loadTree().catch((err) => toasts.error(err));
    } catch (err) {
      // A cancelled upload is off the list already; its session is given up all the same.
      if (item.sessionId !== null) void api.cancelUpload(item.workspaceId, item.sessionId).catch(() => undefined);
      if (!controller.signal.aborted) {
        item.state = 'failed';
        item.error = reasonOf(err);
        this.#settle(id, null);
      }
    } finally {
      this.#controllers.delete(id);
    }
  }

  /** Stores one file: directly in the bucket when the session says so, else through the server in parts. */
  async #transfer(item: UploadItem, signal: AbortSignal): Promise<Entry> {
    const { workspaceId, name, dir, size } = item;
    let upload = await api.startUpload(workspaceId, { name, dir, size });
    item.sessionId = upload.id;
    item.mode = upload.mode;
    signal.throwIfAborted();

    if (upload.mode === 'direct') {
      // A slice has no type, so the browser adds no Content-Type beyond the headers the session gives.
      const answer = await putBytes(
        upload.url,
        item.file.slice(),
        upload.headers,
        (loaded) => {
          item.sent = loaded;
        },
        signal,
      );
      if (answer.status >= 200 && answer.status < 300) return api.completeUpload(workspaceId, upload.id);
      if (answer.status !== 0) throw new Error(bucketReason(answer));
      // No answer at all: the browser could not reach the bucket (CORS or network). Send the file through the server.
      await api.cancelUpload(workspaceId, upload.id).catch(() => undefined);
      item.sent = 0;
      upload = await api.startUpload(workspaceId, { name, dir, size, direct: false });
      item.sessionId = upload.id;
      item.mode = upload.mode;
      signal.throwIfAborted();
    }

    await this.#sendParts(item, upload, signal);
    return api.completeUpload(workspaceId, upload.id);
  }

  /**
   * Sends the file in parts, each at the offset the server has. A part that fails is sent again, from the offset
   * the server reports (a 409 names it), up to PART_RETRIES times.
   */
  async #sendParts(item: UploadItem, upload: UploadSession, signal: AbortSignal): Promise<void> {
    const chunk = upload.chunk ?? PART_BYTES;
    let offset = 0;
    let failures = 0;
    do {
      const start = offset;
      const answer = await putBytes(
        partUrl(upload.url, start),
        item.file.slice(start, start + chunk),
        upload.headers,
        (loaded) => {
          item.sent = start + loaded;
        },
        signal,
      );
      const received = bodyOf(answer.text).received;
      const stored = answer.status >= 200 && answer.status < 300 && typeof received === 'number';
      if (stored && (received > offset || item.size === 0)) {
        offset = received;
        failures = 0;
      } else {
        failures++;
        if (failures > PART_RETRIES) throw new Error(partReason(answer));
        // A part the server cannot take at this offset is refused with the count it has: go on from there.
        if (answer.status === 409 && typeof received === 'number') offset = received;
      }
      item.sent = offset;
    } while (offset < item.size);
  }
}

export const uploads = new UploadStore();
