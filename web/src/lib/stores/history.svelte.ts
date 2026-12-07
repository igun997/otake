import type { Revision } from '../api';

/** A saved state of a note, open in the revision viewer in place of the note. */
export type Viewing = { path: string; revision: Revision; content: string };

/** The saved states of files: which file's history changed, and the revision the viewer shows. */
class HistoryStore {
  /** The file whose history changed on the server (a live `meta` event). `seq` makes each event a new value. */
  changed = $state<{ path: string; seq: number } | null>(null);
  viewing = $state.raw<Viewing | null>(null);
  /** The viewer marks what differs from the current note. */
  showChanges = $state(false);
  #seq = 0;

  /** Records that the history of `path` changed on the server. */
  onChanged(path: string): void {
    this.changed = { path, seq: ++this.#seq };
  }

  view(viewing: Viewing): void {
    this.viewing = viewing;
    this.showChanges = false;
  }

  close(): void {
    this.viewing = null;
    this.showChanges = false;
  }

  /** Closes the viewer when its note is left. */
  leave(path: string): void {
    if (this.viewing?.path === path) this.close();
  }
}

export const history = new HistoryStore();
