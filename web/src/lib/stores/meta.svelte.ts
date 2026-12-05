import { api, ApiError, type FileMeta } from '../api';
import { toasts } from './toasts.svelte';

/** FileMeta of the file shown in the workspace (backlinks, links, headings, media state). */
class MetaStore {
  path = $state<string | null>(null);
  data = $state.raw<FileMeta | null>(null);
  #seq = 0;

  /** Points the store at another file and loads its meta. */
  async show(path: string | null): Promise<void> {
    this.path = path;
    this.data = null;
    await this.refresh();
  }

  async refresh(): Promise<void> {
    const path = this.path;
    if (!path) return;
    const seq = ++this.#seq;
    try {
      const meta = await api.meta(path);
      if (seq === this.#seq && this.path === path) this.data = meta;
    } catch (err) {
      // 404: the file is gone; its view or its closing tab says so.
      const gone = err instanceof ApiError && err.status === 404;
      if (this.path === path && !gone) toasts.error(err);
    }
  }

  /** Applies meta that came with a save answer. */
  accept(path: string, meta: FileMeta): void {
    if (path !== this.path) return;
    this.#seq++;
    this.data = meta;
  }

  /** Reloads when derived data for `path` changed on the server. */
  onChanged(path: string): void {
    if (path === this.path) void this.refresh();
  }

  clear(): void {
    this.path = null;
    this.data = null;
  }
}

export const meta = new MetaStore();
