import { errorMessage } from '../util';
import { agent } from './agent.svelte';
import { briefing } from './briefing.svelte';
import { docs } from './docs.svelte';
import { history } from './history.svelte';
import { meta } from './meta.svelte';
import { pluginsStore } from './plugins.svelte';
import { requirements } from './requirements.svelte';
import { schedules } from './schedules.svelte';
import { tabs } from './tabs.svelte';
import { tasks } from './tasks.svelte';
import { toasts } from './toasts.svelte';
import { workspace } from './workspace.svelte';

/**
 * One WebSocket carries the app's events and those of the workspace on screen.
 * Not EventSource: a browser gives a page six HTTP connections to a server and every
 * event stream holds one for good, so a third window of the app could no longer load.
 */
type LiveMessage = { scope: 'app' | 'workspace'; event: string; data: Record<string, unknown> };

const RETRY_MIN_MS = 1000;
const RETRY_MAX_MS = 15000;

let socket: WebSocket | null = null;
let retryMs = RETRY_MIN_MS;
let retryTimer: ReturnType<typeof setTimeout> | undefined;
/** The connection dropped since the state on screen was loaded. */
let wasDown = false;
let followed: string | null = null;
let onWorkspaces: (() => void) | null = null;

function report(err: unknown): void {
  toasts.show(errorMessage(err), 'error');
}

/** How long a tab may point at a path the tree no longer has: a rename in this app renames its tab a moment after the tree changes. */
const VANISH_GRACE_MS = 500;

/** Closes the tabs of files that were deleted outside the app, keeping notes with unsaved text. */
function closeVanished(): void {
  const gone = (path: string): boolean => workspace.entry(path) === undefined && !docs.get(path)?.dirty;
  const suspects = tabs.items.filter((t) => t.kind !== 'graph' && gone(t.path)).map((t) => t.path);
  if (suspects.length === 0) return;
  setTimeout(() => {
    for (const path of suspects) if (workspace.active && gone(path)) tabs.close(path);
  }, VANISH_GRACE_MS);
}

function reloadWorkspace(): void {
  if (!workspace.active) return;
  void workspace.loadTree().then(closeVanished).catch(report);
  void workspace.loadStatus().catch(report);
  void workspace.loadRemote().catch(report);
  void pluginsStore.load().catch(report);
  void meta.refresh();
  void agent.load();
  void tasks.load();
  schedules.stale();
  briefing.stale();
}

function onMessage(message: LiveMessage): void {
  if (message.scope === 'app') {
    if (message.event === 'workspaces') onWorkspaces?.();
    else if (message.event === 'requirements') void requirements.load();
    return;
  }
  switch (message.event) {
    case 'tree':
      if (!workspace.active) return;
      void workspace.loadTree().then(closeVanished).catch(report);
      void meta.refresh();
      briefing.stale();
      return;
    case 'status':
      if (workspace.active) void workspace.loadStatus().catch(report);
      briefing.stale();
      return;
    case 'plugins':
      if (workspace.active) void pluginsStore.load().catch(report);
      return;
    case 'agent':
      // A run moved on, or a schedule changed: the event names either.
      if (!workspace.active) return;
      void agent.changed((message.data as { run: string }).run);
      tasks.stale();
      schedules.stale();
      briefing.stale();
      return;
    case 'remote':
      if (workspace.active) void workspace.loadRemote().catch(report);
      return;
    case 'settings':
      // Whether the agent is ready follows the chat model.
      if (workspace.active) void agent.load();
      return;
    case 'file': {
      const { path, mtime } = message.data as { path: string; mtime: number };
      docs.onDiskChange(path, mtime);
      meta.onChanged(path);
      // A file that is not a note is shown with its size, which the tree holds.
      if (workspace.active && workspace.entry(path)?.kind !== 'note') {
        void workspace.loadTree().catch(report);
      }
      return;
    }
    case 'meta': {
      const { path } = message.data as { path: string };
      meta.onChanged(path);
      history.onChanged(path);
      briefing.stale();
      return;
    }
    case 'reload':
      // The server dropped events this page was too slow to take.
      reloadWorkspace();
      return;
  }
}

function send(): void {
  if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ workspace: followed }));
}

function connect(): void {
  const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
  const ws = new WebSocket(`${scheme}//${location.host}/api/live`);
  socket = ws;
  ws.addEventListener('open', () => {
    retryMs = RETRY_MIN_MS;
    send();
    if (!wasDown) return;
    // Whatever happened while the connection was down was not heard.
    wasDown = false;
    onWorkspaces?.();
    void requirements.load();
    reloadWorkspace();
  });
  ws.addEventListener('message', (event: MessageEvent<string>) => {
    try {
      onMessage(JSON.parse(event.data) as LiveMessage);
    } catch (err) {
      report(err);
    }
  });
  ws.addEventListener('close', () => {
    if (socket !== ws) return;
    socket = null;
    wasDown = true;
    clearTimeout(retryTimer);
    retryTimer = setTimeout(connect, retryMs);
    retryMs = Math.min(retryMs * 2, RETRY_MAX_MS);
  });
}

/** Opens the live connection: the registry (`workspaces`) and the requirements. Opened once per page. */
export function startAppEvents(hooks: { onWorkspaces: () => void }): void {
  onWorkspaces = hooks.onWorkspaces;
  if (!socket) connect();
}

/** Follows one workspace's events, replacing the workspace before. A reconnect reloads state. */
export function followWorkspace(id: string): void {
  followed = id;
  send();
}

/** Stops following the workspace on screen. */
export function unfollowWorkspace(): void {
  if (followed === null) return;
  followed = null;
  send();
}
