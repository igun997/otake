import { api } from '../api';
import { errorMessage } from '../util';
import { docs } from './docs.svelte';
import { meta } from './meta.svelte';
import { tabs } from './tabs.svelte';
import { toasts } from './toasts.svelte';
import { vault } from './vault.svelte';

export type LiveHooks = { onVault: () => void };

let source: EventSource | null = null;
let wasDown = false;

function report(err: unknown): void {
  toasts.show(errorMessage(err), 'error');
}

function parse<T>(event: Event): T {
  return JSON.parse((event as MessageEvent<string>).data) as T;
}

/** How long a tab may point at a path the tree no longer has: a rename in this app renames its tab a moment after the tree changes. */
const VANISH_GRACE_MS = 500;

/** Closes the tabs of files that were deleted outside the app, keeping notes with unsaved text. */
function closeVanished(): void {
  const gone = (path: string): boolean => vault.entry(path) === undefined && !docs.get(path)?.dirty;
  const suspects = tabs.items.filter((t) => t.kind !== 'graph' && gone(t.path)).map((t) => t.path);
  if (suspects.length === 0) return;
  setTimeout(() => {
    for (const path of suspects) if (vault.active && gone(path)) tabs.close(path);
  }, VANISH_GRACE_MS);
}

/** Opens the app's single event stream. Browser reconnects are automatic; a reconnect reloads state. */
export function startLive(hooks: LiveHooks): void {
  if (source) return;
  const es = new EventSource(api.eventsUrl);
  source = es;

  es.addEventListener('open', () => {
    if (!wasDown) return;
    wasDown = false;
    if (!vault.active) return;
    void vault.loadTree().catch(report);
    void vault.loadStatus().catch(report);
    meta.refresh().catch(report);
  });
  es.addEventListener('error', () => {
    wasDown = true;
  });
  es.addEventListener('tree', () => {
    if (!vault.active) return;
    void vault.loadTree().then(closeVanished).catch(report);
    void meta.refresh();
  });
  es.addEventListener('status', () => {
    if (!vault.active) return;
    void vault.loadStatus().catch(report);
  });
  es.addEventListener('vault', () => hooks.onVault());
  es.addEventListener('file', (event) => {
    const data = parse<{ path: string; mtime: number }>(event);
    docs.onDiskChange(data.path, data.mtime);
    meta.onChanged(data.path);
  });
  es.addEventListener('meta', (event) => {
    meta.onChanged(parse<{ path: string }>(event).path);
  });
}
