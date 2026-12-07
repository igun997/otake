import {
  api,
  onUnauthorized,
  setCurrentWorkspace,
  type AppInfo,
  type Mode,
  type Settings,
  type WorkspaceInfo,
} from '../api';
import { errorMessage } from '../util';
import { docs } from './docs.svelte';
import { followWorkspace, startAppEvents, unfollowWorkspace } from './live.svelte';
import { meta } from './meta.svelte';
import { tabs } from './tabs.svelte';
import { toasts } from './toasts.svelte';
import { ui } from './ui.svelte';
import { workspace } from './workspace.svelte';

/** Which top-level screen is shown. */
export type Phase = 'loading' | 'login' | 'consent' | 'picker' | 'setup' | 'workspace' | 'error';

const WORKSPACE_PATH = /^\/w\/([0-9a-f]{32})\/?$/;
/** The OAuth consent page. Its address is kept: nothing here may rewrite it. */
const CONSENT_PATH = /^\/oauth\/authorize\/?$/;

/** The workspace the address bar names (`/w/<id>`), or null. */
function urlWorkspaceId(): string | null {
  return WORKSPACE_PATH.exec(window.location.pathname)?.[1] ?? null;
}

/** Writes the address of a workspace (or the picker, for null) without reloading the page. */
function writeUrl(id: string | null, how: 'push' | 'replace'): void {
  const target = id === null ? '/' : `/w/${id}`;
  if (window.location.pathname === target) return;
  if (how === 'push') window.history.pushState(null, '', target);
  else window.history.replaceState(null, '', target);
}

/**
 * Boot flow: session -> registry -> the workspace in the address (or the most recent one) -> its
 * settings (setup done?) -> its tree. Several workspaces can be open in one window: switching
 * swaps the stores and the id the API calls use, not the page.
 */
class SessionStore {
  phase = $state<Phase>('loading');
  mode = $state<Mode>('desktop');
  admin = $state(false);
  app = $state.raw<AppInfo | null>(null);
  /** Id of the workspace on screen; null on the picker. */
  workspaceId = $state<string | null>(null);
  settings = $state.raw<Settings | null>(null);
  error = $state('');
  #listening = false;

  constructor() {
    onUnauthorized(() => {
      this.phase = 'login';
    });
  }

  /** The workspace on screen, as the registry lists it. */
  get current(): WorkspaceInfo | null {
    return this.app?.workspaces.find((w) => w.id === this.workspaceId) ?? null;
  }

  async boot(): Promise<void> {
    this.phase = 'loading';
    this.error = '';
    try {
      const session = await api.session();
      this.mode = session.mode;
      this.admin = session.admin;
      if (!session.authenticated) {
        this.phase = 'login';
        return;
      }
      if (CONSENT_PATH.test(window.location.pathname)) {
        this.phase = 'consent';
        return;
      }
      if (!this.#listening) {
        this.#listening = true;
        startAppEvents({ onWorkspaces: () => void this.loadApp().catch((err) => toasts.error(err)) });
        window.addEventListener('popstate', this.#onPopState);
      }
      await this.loadApp();
    } catch (err) {
      this.error = errorMessage(err);
      this.phase = 'error';
    }
  }

  /** Reads the registry and shows the workspace it names; the picker when there is none. */
  async loadApp(): Promise<void> {
    const app = await api.app();
    this.app = app;
    this.mode = app.mode;
    this.admin = app.admin;
    const id = this.#choose(app);
    if (id === null) {
      await this.#detach();
      this.phase = 'picker';
      writeUrl(null, 'replace');
      return;
    }
    if (id === this.workspaceId) return;
    await this.#enter(id, 'replace');
  }

  /** Makes another registered workspace the one on screen, without reloading the page. */
  async switchTo(id: string): Promise<void> {
    if (id === this.workspaceId) return;
    await this.#enter(id, 'push');
  }

  /** Registers, or refreshes the registry with, a workspace the caller just created or opened, and shows it. */
  async openWorkspace(id: string): Promise<void> {
    await this.loadApp();
    await this.switchTo(id);
  }

  /** Shows the list of registered workspaces, for when the one in the address cannot open. */
  async showPicker(): Promise<void> {
    await this.#detach();
    this.phase = 'picker';
    writeUrl(null, 'push');
  }

  async login(token: string): Promise<void> {
    await api.login(token);
    await this.boot();
  }

  /** Called when the first-run setup of the workspace on screen is saved. */
  async finishSetup(saved: Settings): Promise<void> {
    const id = this.workspaceId;
    if (id === null) return;
    this.settings = saved;
    await this.#showScreen(id, saved);
  }

  setSettings(settings: Settings): void {
    this.settings = settings;
  }

  /** The workspace to show: the one on screen, else the one in the address, else the most recent. */
  #choose(app: AppInfo): string | null {
    const known = (id: string | null): id is string => id !== null && app.workspaces.some((w) => w.id === id);
    if (known(this.workspaceId)) return this.workspaceId;
    const fromUrl = urlWorkspaceId();
    if (known(fromUrl)) return fromUrl;
    return app.workspaces[0]?.id ?? null;
  }

  async #enter(id: string, how: 'push' | 'replace' | 'none'): Promise<void> {
    try {
      await this.#detach();
      setCurrentWorkspace(id);
      this.workspaceId = id;
      if (how !== 'none') writeUrl(id, how);
      followWorkspace(id);
      workspace.active = true;
      const settings = await api.settings();
      this.settings = settings;
      // Neither holds the first screen back: the engine may take a moment to answer.
      void workspace.loadStatus().catch((err) => toasts.error(err));
      void workspace.loadRemote().catch((err) => toasts.error(err));
      await this.#showScreen(id, settings);
    } catch (err) {
      this.error = errorMessage(err);
      this.phase = 'error';
    }
  }

  async #showScreen(id: string, settings: Settings): Promise<void> {
    if (!settings.setup_done) {
      this.phase = 'setup';
      return;
    }
    await workspace.loadTree();
    workspace.restoreExpanded(id);
    tabs.restore(id, (path) => workspace.entry(path)?.kind);
    this.phase = 'workspace';
  }

  /** Saves what the workspace on screen has open and drops its view state. */
  async #detach(): Promise<void> {
    await docs.flushAll();
    docs.clear();
    tabs.reset();
    meta.clear();
    ui.pendingRename = null;
    workspace.reset();
    unfollowWorkspace();
    setCurrentWorkspace(null);
    this.workspaceId = null;
    this.settings = null;
  }

  #onPopState = (): void => {
    const id = urlWorkspaceId();
    if (id === null || id === this.workspaceId) return;
    if (!this.app?.workspaces.some((w) => w.id === id)) return;
    void this.#enter(id, 'none');
  };
}

export const session = new SessionStore();
