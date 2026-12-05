import { api, onUnauthorized, type AppInfo, type Settings } from '../api';
import { errorMessage } from '../util';
import { docs } from './docs.svelte';
import { meta } from './meta.svelte';
import { startLive } from './live.svelte';
import { tabs } from './tabs.svelte';
import { toasts } from './toasts.svelte';
import { ui } from './ui.svelte';
import { vault } from './vault.svelte';

/** Which top-level screen is shown. */
export type Phase = 'loading' | 'login' | 'picker' | 'setup' | 'workspace' | 'error';

/** Boot flow: session -> app (vault?) -> settings (setup done?) -> workspace. */
class SessionStore {
  phase = $state<Phase>('loading');
  app = $state.raw<AppInfo | null>(null);
  settings = $state.raw<Settings | null>(null);
  error = $state('');
  #vaultPath: string | null = null;
  #live = false;

  constructor() {
    onUnauthorized(() => {
      this.phase = 'login';
    });
  }

  async boot(): Promise<void> {
    this.phase = 'loading';
    this.error = '';
    try {
      const session = await api.session();
      if (!session.authenticated) {
        this.phase = 'login';
        return;
      }
      if (!this.#live) {
        this.#live = true;
        startLive({ onVault: () => void this.loadApp().catch(toasts.error) });
      }
      await this.loadApp();
    } catch (err) {
      this.error = errorMessage(err);
      this.phase = 'error';
    }
  }

  /** Reads the app and settings and picks the screen. */
  async loadApp(): Promise<void> {
    const app = await api.app();
    this.app = app;
    const vaultPath = app.vault?.path ?? null;
    if (vaultPath !== this.#vaultPath) {
      this.#vaultPath = vaultPath;
      docs.clear();
      tabs.reset();
      meta.clear();
      ui.pendingRename = null;
    }

    if (!app.vault) {
      vault.reset();
      this.settings = null;
      this.phase = 'picker';
      return;
    }

    vault.active = true;
    const settings = await api.settings();
    this.settings = settings;
    await vault.loadStatus();
    if (!settings.setup_done) {
      this.phase = 'setup';
      return;
    }
    await vault.loadTree();
    vault.restoreExpanded(app.vault.path);
    tabs.restore(app.vault.path, (path) => vault.entry(path)?.kind);
    this.phase = 'workspace';
  }

  async login(token: string): Promise<void> {
    await api.login(token);
    await this.boot();
  }

  setSettings(settings: Settings): void {
    this.settings = settings;
  }
}

export const session = new SessionStore();
