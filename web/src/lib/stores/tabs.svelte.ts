import type { Kind } from '../api';
import { readJson, writeJson } from '../storage';
import { isWithin, remapPath } from '../util';

export const GRAPH_KEY = '\u0000graph';

/** A center tab: an open file or a folder's page (key = path), or the graph view. */
export type Tab = { key: string; kind: Kind | 'graph'; path: string };

type Saved = { tabs: { kind: Kind | 'graph'; path: string }[]; active: string | null };

const storageKey = (workspaceId: string): string => `otake.tabs:${workspaceId}`;

class TabStore {
  items = $state.raw<Tab[]>([]);
  activeKey = $state<string | null>(null);
  /** Incremented whenever a tab is brought to the front, also the one that is active already. */
  shown = $state(0);
  #workspaceId: string | null = null;

  active = $derived(this.items.find((t) => t.key === this.activeKey) ?? null);
  /** The path of the file in the active tab; null for the graph view and a folder's page. */
  activeFile = $derived(
    this.active && this.active.kind !== 'graph' && this.active.kind !== 'folder' ? this.active.path : null,
  );

  /** Loads the tabs saved for this workspace, keeping only what still exists. */
  restore(workspaceId: string, kindOf: (path: string) => Kind | undefined): void {
    this.#workspaceId = workspaceId;
    const saved = readJson<Saved>(storageKey(workspaceId));
    const items: Tab[] = [];
    for (const t of saved?.tabs ?? []) {
      if (t.kind === 'graph') {
        items.push({ key: GRAPH_KEY, kind: 'graph', path: '' });
        continue;
      }
      const kind = kindOf(t.path);
      if (kind && !items.some((i) => i.key === t.path)) {
        items.push({ key: t.path, kind, path: t.path });
      }
    }
    this.items = items;
    const wanted = saved?.active ?? null;
    this.activeKey = items.some((i) => i.key === wanted) ? wanted : (items.at(-1)?.key ?? null);
    this.persist();
  }

  reset(): void {
    this.#workspaceId = null;
    this.items = [];
    this.activeKey = null;
  }

  /**
   * Opens a file, or a folder's page, in a tab, reusing the tab when it is already open.
   * Folders are walked through, not kept: a folder's page takes the place of the folder tab
   * there is, so going down a tree does not leave a tab for every step.
   */
  openFile(path: string, kind: Kind): void {
    if (!this.items.some((t) => t.key === path)) {
      const tab: Tab = { key: path, kind, path };
      const at = kind === 'folder' ? this.items.findIndex((t) => t.kind === 'folder') : -1;
      this.items = at < 0 ? [...this.items, tab] : this.items.with(at, tab);
    }
    this.front(path);
  }

  openGraph(): void {
    if (!this.items.some((t) => t.key === GRAPH_KEY)) {
      this.items = [...this.items, { key: GRAPH_KEY, kind: 'graph', path: '' }];
    }
    this.front(GRAPH_KEY);
  }

  activate(key: string): void {
    if (!this.items.some((t) => t.key === key)) return;
    this.front(key);
  }

  /** Closes a tab. When it was active, the neighbour to its right (else left) takes over. */
  close(key: string): void {
    const index = this.items.findIndex((t) => t.key === key);
    if (index < 0) return;
    const remaining = this.items.filter((t) => t.key !== key);
    if (this.activeKey === key) {
      this.activeKey = remaining[index]?.key ?? remaining[index - 1]?.key ?? null;
    }
    this.items = remaining;
    this.persist();
  }

  closeActive(): void {
    if (this.activeKey) this.close(this.activeKey);
  }

  /** Follows a rename or move of a file or folder. */
  renamePath(from: string, to: string): void {
    this.items = this.items.map((t) => {
      if (t.kind === 'graph' || !isWithin(t.path, from)) return t;
      const path = remapPath(t.path, from, to);
      return { ...t, key: path, path };
    });
    if (this.activeKey && this.activeKey !== GRAPH_KEY && isWithin(this.activeKey, from)) {
      this.activeKey = remapPath(this.activeKey, from, to);
    }
    this.persist();
  }

  /** Closes every tab at or below `path` (the file or folder was deleted). */
  removePath(path: string): void {
    const doomed = this.items.filter((t) => t.kind !== 'graph' && isWithin(t.path, path));
    for (const tab of doomed) this.close(tab.key);
  }

  private front(key: string): void {
    this.activeKey = key;
    this.shown++;
    this.persist();
  }

  private persist(): void {
    if (this.#workspaceId === null) return;
    const saved: Saved = {
      tabs: this.items.map((t) => ({ kind: t.kind, path: t.path })),
      active: this.activeKey,
    };
    writeJson(storageKey(this.#workspaceId), saved);
  }
}

export const tabs = new TabStore();
