import { SvelteSet } from 'svelte/reactivity';
import { api, type Entry, type RemoteStatus, type Status } from '../api';
import { readJson, writeJson } from '../storage';
import { shortestLinkNames } from '../util';

const expandedKey = (id: string): string => `otake.folders:${id}`;

/** The workspace on screen: its file index, engine status, link to a server and folder expansion. */
class WorkspaceStore {
  /** True while a workspace is open in the shell and needs its data. */
  active = $state(false);
  name = $state('');
  entries = $state.raw<Entry[]>([]);
  status = $state.raw<Status | null>(null);
  remote = $state.raw<RemoteStatus | null>(null);
  loaded = $state(false);
  expanded = new SvelteSet<string>();
  #id: string | null = null;

  byPath = $derived(new Map(this.entries.map((e) => [e.path, e] as const)));
  /** Shortest unambiguous link text for every file, used by [[ completion. */
  linkNames = $derived(shortestLinkNames(this.entries));

  entry(path: string): Entry | undefined {
    return this.byPath.get(path);
  }

  async loadTree(): Promise<void> {
    const tree = await api.tree();
    this.name = tree.name;
    this.entries = tree.entries;
    this.loaded = true;
  }

  async loadStatus(): Promise<void> {
    this.status = await api.status();
  }

  async loadRemote(): Promise<void> {
    this.remote = await api.remote();
  }

  /** Expands every folder above `path` so it is visible in the tree. */
  revealPath(path: string): void {
    const parts = path.split('/');
    for (let i = 1; i < parts.length; i++) {
      this.expanded.add(parts.slice(0, i).join('/'));
    }
  }

  /** Opens the folders that were open the last time this workspace was on screen. */
  restoreExpanded(id: string): void {
    this.#id = id;
    this.expanded.clear();
    for (const path of readJson<string[]>(expandedKey(id)) ?? []) {
      if (this.byPath.get(path)?.kind === 'folder') this.expanded.add(path);
    }
  }

  /** Remembers the open folders; reads the set, so an effect calling it follows every change. */
  saveExpanded(): void {
    const open = [...this.expanded];
    if (this.#id !== null) writeJson(expandedKey(this.#id), open);
  }

  reset(): void {
    this.#id = null;
    this.active = false;
    this.name = '';
    this.entries = [];
    this.status = null;
    this.remote = null;
    this.loaded = false;
    this.expanded.clear();
  }
}

export const workspace = new WorkspaceStore();
