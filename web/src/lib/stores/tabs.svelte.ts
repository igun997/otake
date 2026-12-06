import type { Kind } from '../api';
import { readJson, writeJson } from '../storage';
import { isWithin, remapPath } from '../util';

export const GRAPH_KEY = '\u0000graph';

/** A center tab: an open file (key = path) or the graph view. */
export type Tab = { key: string; kind: Kind | 'graph'; path: string };

type Saved = { tabs: { kind: Kind | 'graph'; path: string }[]; active: string | null };

const storageKey = (workspaceId: string): string => `otake.tabs:${workspaceId}`;

class TabStore {
  items = $state.raw<Tab[]>([]);
  activeKey = $state<string | null>(null);
  #workspaceId: string | null = null;

  active = $derived(this.items.find((t) => t.key === this.activeKey) ?? null);

  /** Loads the tabs saved for this workspace, keeping only files that still exist. */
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
      if (kind && kind !== 'folder' && !items.some((i) => i.key === t.path)) {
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

  /** Opens a file in a tab, reusing the tab when it is already open. */
  openFile(path: string, kind: Kind): void {
    if (kind === 'folder') return;
    if (!this.items.some((t) => t.key === path)) {
      this.items = [...this.items, { key: path, kind, path }];
    }
    this.activeKey = path;
    this.persist();
  }

  openGraph(): void {
    if (!this.items.some((t) => t.key === GRAPH_KEY)) {
      this.items = [...this.items, { key: GRAPH_KEY, kind: 'graph', path: '' }];
    }
    this.activeKey = GRAPH_KEY;
    this.persist();
  }

  activate(key: string): void {
    if (!this.items.some((t) => t.key === key)) return;
    this.activeKey = key;
    this.persist();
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

  /** Closes every file tab at or below `path` (the file was deleted). */
  removePath(path: string): void {
    const doomed = this.items.filter((t) => t.kind !== 'graph' && isWithin(t.path, path));
    for (const tab of doomed) this.close(tab.key);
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
