import { api } from '../api';
import { errorMessage } from '../util';
import { docs } from './docs.svelte';
import { meta } from './meta.svelte';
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
    void vault.loadTree().catch(report);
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
