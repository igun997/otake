import { SvelteMap } from 'svelte/reactivity';
import { api, ApiError } from '../api';
import { errorMessage } from '../util';
import { meta } from './meta.svelte';
import { toasts } from './toasts.svelte';

const AUTOSAVE_MS = 800;

/**
 * One open note: the text on disk and the editor buffer, with autosave.
 * Saves are sent one at a time with `base_mtime`; a 409 marks a conflict for the user to resolve.
 */
export class NoteDoc {
  readonly path: string;
  /** Text last confirmed on disk. */
  saved = $state('');
  /** Editor buffer. */
  text = $state('');
  /** mtime of the file as last seen on disk (sent as base_mtime). */
  mtime = $state(0);
  /** Bumped when the buffer is replaced from disk; the editor resyncs on change. */
  version = $state(0);
  saving = $state(false);
  /** The file changed on disk and the save was refused. */
  conflict = $state(false);
  /** A disk change arrived while the buffer has unsaved edits: its mtime. */
  external = $state<number | null>(null);
  /** The file no longer exists on disk. */
  missing = $state(false);
  dirty = $derived(this.text !== this.saved);

  refs = 0;
  #timer: number | undefined;
  #inflight: Promise<void> | null = null;
  #lastError: string | null = null;

  constructor(path: string) {
    this.path = path;
  }

  init(content: string, mtime: number): void {
    this.saved = content;
    this.text = content;
    this.mtime = mtime;
    this.version++;
  }

  /** Editor input. Schedules an autosave. */
  edit(text: string): void {
    if (text === this.text) return;
    this.text = text;
    clearTimeout(this.#timer);
    this.#timer = window.setTimeout(() => void this.flush(), AUTOSAVE_MS);
  }

  /** Saves pending edits now and waits until the buffer is on disk (or a conflict stops it). */
  async flush(): Promise<void> {
    clearTimeout(this.#timer);
    while (this.#inflight) await this.#inflight;
    if (this.dirty && !this.conflict && !this.missing) await this.#put();
  }

  /** Saves the buffer over whatever is on disk (conflict resolution: "Overwrite"). */
  overwrite(): Promise<void> {
    clearTimeout(this.#timer);
    return this.#put(true);
  }

  /** Replaces the buffer with the file on disk (conflict resolution: "Reload"). */
  async reload(): Promise<void> {
    clearTimeout(this.#timer);
    while (this.#inflight) await this.#inflight;
    const res = await api.note(this.path);
    this.saved = res.content;
    this.text = res.content;
    this.mtime = res.mtime;
    this.conflict = false;
    this.external = null;
    this.missing = false;
    this.version++;
    meta.accept(this.path, res.meta);
  }

  /** Keeps the buffer and accepts the disk version as the base for the next save. */
  keepMine(): void {
    if (this.external !== null) this.mtime = this.external;
    this.external = null;
    this.conflict = false;
    this.scheduleSave();
  }

  /** The server reported this file changed. */
  onDiskChange(mtime: number): void {
    if (mtime === this.mtime || this.missing) return;
    // Echo of our own save still in flight: the save answer will set the new mtime.
    if (this.#inflight) return;
    if (!this.dirty) {
      void this.#reloadQuietly();
    } else {
      this.external = mtime;
    }
  }

  cancelTimers(): void {
    clearTimeout(this.#timer);
  }

  scheduleSave(): void {
    clearTimeout(this.#timer);
    this.#timer = window.setTimeout(() => void this.flush(), AUTOSAVE_MS);
  }

  async #reloadQuietly(): Promise<void> {
    try {
      const res = await api.note(this.path);
      if (this.dirty) return;
      if (res.content !== this.saved) {
        this.saved = res.content;
        this.text = res.content;
        this.version++;
      }
      this.mtime = res.mtime;
      this.external = null;
      meta.accept(this.path, res.meta);
    } catch (err) {
      if (err instanceof ApiError && err.status === 404) this.missing = true;
    }
  }

  #put(overwrite = false): Promise<void> {
    if (this.#inflight) return this.#inflight;
    const text = this.text;
    const base = overwrite ? undefined : this.mtime;
    this.saving = true;
    const run = (async () => {
      try {
        const res = await api.saveNote(this.path, text, base);
        this.saved = text;
        this.mtime = res.mtime;
        this.conflict = false;
        this.external = null;
        this.#lastError = null;
        meta.accept(this.path, res.meta);
      } catch (err) {
        if (err instanceof ApiError && err.status === 409) {
          this.conflict = true;
        } else if (err instanceof ApiError && err.status === 404) {
          this.missing = true;
        } else if (this.#lastError !== errorMessage(err)) {
          this.#lastError = errorMessage(err);
          toasts.error(err);
        }
      } finally {
        this.saving = false;
        this.#inflight = null;
      }
    })();
    this.#inflight = run;
    return run;
  }
}

class DocStore {
  #docs = new SvelteMap<string, NoteDoc>();
  #opening = new Map<string, Promise<NoteDoc>>();

  get(path: string): NoteDoc | undefined {
    return this.#docs.get(path);
  }

  /** Loads a note (or returns the open one) and takes a reference to it. */
  open(path: string): Promise<NoteDoc> {
    const existing = this.#docs.get(path);
    if (existing) {
      existing.refs++;
      return Promise.resolve(existing);
    }
    const pending = this.#opening.get(path);
    if (pending) {
      return pending.then((doc) => {
        doc.refs++;
        return doc;
      });
    }
    const load = api.note(path).then((res) => {
      const doc = new NoteDoc(path);
      doc.init(res.content, res.mtime);
      doc.refs = 1;
      this.#docs.set(path, doc);
      this.#opening.delete(path);
      meta.accept(path, res.meta);
      return doc;
    });
    this.#opening.set(path, load);
    load.catch(() => this.#opening.delete(path));
    return load;
  }

  /** Drops a reference. The doc is saved and forgotten once nothing views it and it is clean. */
  async release(path: string): Promise<void> {
    const doc = this.#docs.get(path);
    if (!doc) return;
    doc.refs = Math.max(0, doc.refs - 1);
    if (doc.refs > 0) return;
    await doc.flush();
    if (doc.refs === 0 && !doc.dirty) this.#docs.delete(path);
  }

  /** Saves every dirty note (before a rename, delete, workspace switch or page hide). */
  async flushAll(): Promise<void> {
    await Promise.all([...this.#docs.values()].map((doc) => doc.flush()));
  }

  /** Saves one note and everything below it. */
  async flushUnder(path: string): Promise<void> {
    const prefix = `${path}/`;
    await Promise.all(
      [...this.#docs.values()]
        .filter((doc) => doc.path === path || doc.path.startsWith(prefix))
        .map((doc) => doc.flush()),
    );
  }

  /** Forgets a note (and below) without saving: its file is being removed or moved. */
  discardUnder(path: string): void {
    const prefix = `${path}/`;
    for (const doc of [...this.#docs.values()]) {
      if (doc.path === path || doc.path.startsWith(prefix)) {
        doc.cancelTimers();
        this.#docs.delete(doc.path);
      }
    }
  }

  /** Forwards a disk change to the open document, if it is open. */
  onDiskChange(path: string, mtime: number): void {
    this.#docs.get(path)?.onDiskChange(mtime);
  }

  clear(): void {
    for (const doc of this.#docs.values()) doc.cancelTimers();
    this.#docs.clear();
  }
}

export const docs = new DocStore();
