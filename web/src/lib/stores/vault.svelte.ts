import { SvelteSet } from 'svelte/reactivity';
import { api, type Entry, type Status } from '../api';
import { shortestLinkNames } from '../util';

/** The open vault's file index: tree entries, adapter status and folder expansion. */
class VaultStore {
  /** True while a vault is open and the workspace or setup needs its data. */
  active = $state(false);
  name = $state('');
  entries = $state.raw<Entry[]>([]);
  status = $state.raw<Status | null>(null);
  loaded = $state(false);
  expanded = new SvelteSet<string>();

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

  /** Expands every folder above `path` so it is visible in the tree. */
  revealPath(path: string): void {
    const parts = path.split('/');
    for (let i = 1; i < parts.length; i++) {
      this.expanded.add(parts.slice(0, i).join('/'));
    }
  }

  reset(): void {
    this.active = false;
    this.name = '';
    this.entries = [];
    this.status = null;
    this.loaded = false;
    this.expanded.clear();
  }
}

export const vault = new VaultStore();
