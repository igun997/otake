<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { reindex } from '../actions';
  import { api } from '../api';
  import AccountSection from '../settings/AccountSection.svelte';
  import ChatForm from '../settings/ChatForm.svelte';
  import EngineForm from '../settings/EngineForm.svelte';
  import FilesForm from '../settings/FilesForm.svelte';
  import MailSection from '../settings/MailSection.svelte';
  import StorageSection from '../settings/StorageSection.svelte';
  import MembersSection from '../settings/MembersSection.svelte';
  import McpSection from '../settings/McpSection.svelte';
  import MediaForm from '../settings/MediaForm.svelte';
  import PluginInstallSection from '../settings/PluginInstallSection.svelte';
  import RequirementsList from '../settings/RequirementsList.svelte';
  import ServersSection from '../settings/ServersSection.svelte';
  import SpeechForm from '../settings/SpeechForm.svelte';
  import SyncSection from '../settings/SyncSection.svelte';
  import PluginsSection from '../settings/PluginsSection.svelte';
  import AgentForm from '../settings/AgentForm.svelte';
  import BrowserSection from '../settings/BrowserSection.svelte';
  import TokensSection from '../settings/TokensSection.svelte';
  import VaultSection from '../settings/VaultSection.svelte';
  import UpdatePanel from '../settings/UpdatePanel.svelte';
  import { SettingsDraft } from '../settings/draft.svelte';
  import { requirements } from '../stores/requirements.svelte';
  import { session } from '../stores/session.svelte';
  import { theme, type ThemeChoice } from '../stores/theme.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import Modal from '../ui/Modal.svelte';
  import { errorMessage } from '../util';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  type Section = {
    id: string;
    label: string;
    /** Only on a server (the sections about mail and members). */
    server?: boolean;
    /** Only for an administrator. */
    admin?: boolean;
  };
  const groups: { label: string; sections: Section[] }[] = [
    {
      label: 'Workspace',
      sections: [
        { id: 'sec-engine', label: 'Knowledge engine' },
        { id: 'sec-media', label: 'Media' },
        { id: 'sec-speech', label: 'Speech to text' },
        { id: 'sec-chat', label: 'Chat model' },
        { id: 'sec-agent', label: 'Agent', admin: true },
        { id: 'sec-vault', label: 'Vault', admin: true },
        { id: 'sec-files', label: 'Files' },
        { id: 'sec-sync', label: 'Sync' },
        { id: 'sec-plugins', label: 'Plugins' },
        { id: 'sec-members', label: 'Members', admin: true, server: true },
      ],
    },
    {
      label: 'This Otake',
      sections: [
        { id: 'sec-account', label: 'Account' },
        { id: 'sec-email', label: 'Email', admin: true, server: true },
        { id: 'sec-storage', label: 'Storage', admin: true, server: true },
        { id: 'sec-browser', label: 'Browser', admin: true },
        { id: 'sec-requirements', label: 'Requirements' },
        { id: 'sec-tokens', label: 'Access tokens' },
        { id: 'sec-mcp', label: 'AI agents (MCP)' },
        { id: 'sec-plugin-install', label: 'Plugin marketplace', admin: true },
        { id: 'sec-servers', label: 'Servers' },
        { id: 'sec-appearance', label: 'Appearance' },
        { id: 'sec-about', label: 'About' },
      ],
    },
  ];
  // This browser's own settings and the read-only About stay usable for everyone.
  const LOCAL = new Set(['sec-appearance', 'sec-about']);
  // What a member sees. Every other section is an administrator's and is not shown to a member.
  const MEMBER_SECTIONS = new Set(['sec-tokens', 'sec-account', 'sec-mcp', 'sec-appearance', 'sec-about', 'sec-plugins']);
  // What a member may change: their own account and tokens. The other sections a member sees have no form to change.
  const MEMBER_EDITABLE = new Set(['sec-account', 'sec-tokens', 'sec-mcp']);
  // Sections built from the workspace settings: they wait for the draft.
  const NEEDS_DRAFT = new Set(['sec-engine', 'sec-media', 'sec-speech', 'sec-chat', 'sec-agent', 'sec-files']);

  /** Whether this caller sees a section: a member only their own, an administrator the rest, others not the admin ones. */
  function visible(section: Section): boolean {
    if (section.server && session.mode !== 'server') return false;
    if (session.user !== null) return MEMBER_SECTIONS.has(section.id);
    if (section.id === 'sec-account') return false;
    if (section.id === 'sec-tokens') return session.admin;
    return session.admin || !section.admin;
  }

  function editable(id: string): boolean {
    if (session.admin || LOCAL.has(id)) return true;
    return session.user !== null && MEMBER_EDITABLE.has(id);
  }

  const shownGroups = $derived(
    groups.map((g) => ({ label: g.label, sections: g.sections.filter(visible) })).filter((g) => g.sections.length > 0),
  );
  const sections = $derived(shownGroups.flatMap((g) => g.sections));

  let draft = $state<SettingsDraft | null>(null);
  // The payload as the server has it: the form is dirty when the draft's payload differs.
  let baseline = $state('');
  let loadError = $state('');
  let saving = $state(false);
  let active = $state('');

  const dirty = $derived(draft !== null && JSON.stringify(draft.toPayload()) !== baseline);
  const activeSection = $derived(sections.find((s) => s.id === active) ?? sections[0]);

  async function load(): Promise<void> {
    draft = null;
    loadError = '';
    // A member has no workspace settings to read.
    if (session.user !== null) return;
    try {
      const fresh = new SettingsDraft(await api.settings());
      baseline = JSON.stringify(fresh.toPayload());
      draft = fresh;
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  // Every opening reads the current settings from the server and starts at the first section.
  $effect(() => {
    if (open) {
      untrack(() => {
        active = sections[0]?.id ?? '';
        void load();
        if (session.user === null) void requirements.load();
      });
    }
  });
  // The sections arrive after the dialog opens, so the focus the dialog set on open found nothing: take it now.
  $effect(() => {
    if (!open) return;
    untrack(() => {
      void tick().then(() => {
        document.querySelector<HTMLElement>('nav[aria-label="Settings sections"] [aria-current="true"]')?.focus();
      });
    });
  });

  // ui.openSettings(section) asks for one section; it is taken once and then cleared.
  $effect(() => {
    const requested = ui.settingsSection;
    if (requested === null) return;
    untrack(() => {
      ui.settingsSection = null;
      if (sections.some((s) => s.id === requested)) active = requested;
    });
  });

  async function save(): Promise<void> {
    const current = draft;
    if (!current || !dirty) return;
    saving = true;
    try {
      const saved = await api.saveSettings(current.toPayload());
      session.setSettings(saved);
      toasts.show('Settings saved.', 'ok');
      onclose();
    } catch (err) {
      toasts.error(err);
    } finally {
      saving = false;
    }
  }

  function signOut(): void {
    onclose();
    void session.signOut();
  }

  function setTheme(value: ThemeChoice): void {
    theme.set(value);
  }
</script>

<Modal {open} title="Settings" width="settings" bare {onclose}>
  {#if loadError}
    <div class="state">
      <p class="notice notice-error" role="alert">{loadError}</p>
    </div>
  {:else}
    <div class="frame">
      <div class="settings">
        <nav class="nav" aria-label="Settings sections">
          {#each shownGroups as group (group.label)}
            <p class="nav-group">{group.label}</p>
            {#each group.sections as section (section.id)}
              <button
                type="button"
                class="nav-item"
                aria-current={active === section.id ? 'true' : undefined}
                onclick={() => (active = section.id)}
              >
                {section.label}
              </button>
            {/each}
          {/each}
        </nav>

        <select class="select nav-select" aria-label="Settings section" value={active} onchange={(e) => (active = e.currentTarget.value)}>
          {#each shownGroups as group (group.label)}
            <optgroup label={group.label}>
              {#each group.sections as section (section.id)}
                <option value={section.id}>{section.label}</option>
              {/each}
            </optgroup>
          {/each}
        </select>

        <form
          class="content"
          onsubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <div class="pane">
            {#if session.user === null && !editable(active)}
              <p class="notice" role="note">Only an administrator can change these settings, so they are shown read-only.</p>
            {/if}

            <section class="sec" aria-labelledby="h-{active}">
              <h3 id="h-{active}" class="section-title">{activeSection?.label}</h3>

              <fieldset class="sec-body" disabled={!editable(active)}>
                {#if NEEDS_DRAFT.has(active) && draft === null}
                  <p class="field-hint"><span class="spinner"></span> Loading settings…</p>
                {:else if active === 'sec-engine' && draft}
                  <EngineForm {draft} />
                {:else if active === 'sec-media' && draft}
                  <MediaForm {draft} />
                {:else if active === 'sec-speech' && draft}
                  <SpeechForm {draft} terms />
                {:else if active === 'sec-chat' && draft}
                  <ChatForm {draft} ffmpeg={workspace.status?.ffmpeg ?? null} />
                {:else if active === 'sec-agent' && draft}
                  <AgentForm {draft} />
                {:else if active === 'sec-vault'}
                  <VaultSection />
                {:else if active === 'sec-browser'}
                  <BrowserSection />
                {:else if active === 'sec-files' && draft}
                  <FilesForm {draft} />
                {:else if active === 'sec-plugins'}
                  <PluginsSection />
                {:else if active === 'sec-sync'}
                  <SyncSection />
                {:else if active === 'sec-members'}
                  <MembersSection />
                {:else if active === 'sec-account'}
                  <AccountSection />
                {:else if active === 'sec-email'}
                  <MailSection />
                {:else if active === 'sec-storage'}
                  <StorageSection />
                {:else if active === 'sec-requirements'}
                  <RequirementsList />
                {:else if active === 'sec-tokens'}
                  <TokensSection />
                {:else if active === 'sec-mcp'}
                  <McpSection />
                {:else if active === 'sec-plugin-install'}
                  <PluginInstallSection />
                {:else if active === 'sec-servers'}
                  <ServersSection />
                {:else if active === 'sec-appearance'}
                  <div class="setting">
                    <div class="setting-text">
                      <span class="setting-label" id="theme-label">Theme</span>
                      <span class="setting-desc">
                        {theme.choice === 'system'
                          ? `Follows the system, which is ${theme.value} right now.`
                          : 'Pinned in this browser. System follows the operating system instead.'}
                      </span>
                    </div>
                    <div class="setting-control">
                      <div class="segmented" role="radiogroup" aria-labelledby="theme-label">
                        <label class="segment">
                          <input
                            type="radio"
                            name="theme"
                            checked={theme.choice === 'system'}
                            onchange={() => setTheme('system')}
                          />
                          <span>System</span>
                        </label>
                        <label class="segment">
                          <input type="radio" name="theme" checked={theme.choice === 'light'} onchange={() => setTheme('light')} />
                          <span>Light</span>
                        </label>
                        <label class="segment">
                          <input type="radio" name="theme" checked={theme.choice === 'dark'} onchange={() => setTheme('dark')} />
                          <span>Dark</span>
                        </label>
                      </div>
                    </div>
                  </div>
                {:else if active === 'sec-about'}
                  <dl class="kv">
                    <dt>Version</dt>
                    <dd>{session.app?.version ?? ''}</dd>
                  </dl>
                  <UpdatePanel />
                  <dl class="kv about-rest">
                    <dt>Workspace</dt>
                    <dd>{session.current?.name ?? ''}</dd>
                    <dt>Path</dt>
                    <dd>{session.current?.path ?? ''}</dd>
                    <dt>Knowledge engine</dt>
                    <dd>
                      {workspace.status ? `${workspace.status.adapter.state}: ${workspace.status.adapter.message}` : 'Loading…'}
                    </dd>
                  </dl>
                  <div class="actions">
                    <button type="button" class="btn" onclick={() => void reindex(false)}>Re-index workspace</button>
                    <button type="button" class="btn" onclick={() => void reindex(true)}>Full re-index</button>
                  </div>
                {/if}
              </fieldset>
            </section>
          </div>

          <footer class="savebar">
            {#if session.mode === 'server'}
              <div class="signed-in">
                <span class="muted">
                  {session.user ? `Signed in as ${session.user.name}` : 'Signed in with an access token'}
                </span>
                <button type="button" class="btn btn-sm" onclick={signOut}>Sign out</button>
              </div>
            {/if}
            <button type="button" class="btn" onclick={onclose}>{session.admin ? 'Cancel' : 'Close'}</button>
            {#if session.admin}
              <button type="submit" class="btn btn-primary" disabled={!dirty || saving} aria-busy={saving}>
                {#if saving}<span class="spinner"></span>{/if} Save
              </button>
            {/if}
          </footer>
        </form>
      </div>
    </div>
  {/if}
</Modal>

<style>
  /* A touch screen: the small buttons of the sections (copy, send again, sign out) are 44 px high. */
  @media (pointer: coarse) {
    .content :global(.btn-sm) {
      height: var(--target-size);
    }
  }

  @media (pointer: coarse) {
    .nav-item {
      height: var(--target-size);
    }
  }

  /* A phone-width dialog: the gutters narrow, the save bar wraps and the loading state takes less room. */
  @container (max-width: 719px) {
    .settings {
      --pad-x: 20px;
    }

    .pane {
      padding: 20px var(--pad-x) 24px;
    }

    .savebar {
      flex-wrap: wrap;
    }
  }

  .state {
    padding: 36px 40px;
  }

  @media (max-width: 767px) {
    .state {
      padding: 24px 20px;
    }
  }

  .frame {
    container-type: inline-size;
    --pad-x: 40px;
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    min-height: 0;
  }

  @container (min-width: 960px) {
    .settings {
      --pad-x: 60px;
    }
  }

  .settings {
    display: grid;
    flex: 1 1 auto;
    grid-template-columns: 240px minmax(0, 1fr);
    min-height: 0;
  }

  .nav {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-height: 0;
    padding: 12px 8px;
    overflow: auto;
    background: var(--bg-page);
  }

  .nav-group {
    display: flex;
    align-items: center;
    height: 30px;
    margin: 0;
    padding: 0 10px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-faint);
  }

  .nav-group:not(:first-child) {
    margin-top: 12px;
  }

  .nav-item {
    display: flex;
    align-items: center;
    height: 28px;
    padding: 0 10px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text-muted);
    font-size: 14px;
    font-weight: 500;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    transition: background var(--transition);
  }

  .nav-item:hover {
    background: var(--bg-hover);
  }

  .nav-item[aria-current='true'] {
    background: var(--bg-active);
    color: var(--text);
    font-weight: 600;
  }

  .nav-select {
    display: none;
  }

  .content {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--bg-modal);
  }

  .pane {
    flex: 1 1 auto;
    min-height: 0;
    padding: 36px var(--pad-x) 32px;
    overflow: auto;
  }

  .sec {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  .sec-body {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 4px;
  }

  .savebar {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px var(--pad-x);
    border-top: 1px solid var(--border);
  }

  .signed-in {
    display: flex;
    flex: 1 1 auto;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    min-width: 0;
    margin-right: auto;
    font-size: 13px;
  }

  @container (max-width: 719px) {
    .settings {
      grid-template-columns: minmax(0, 1fr);
      grid-template-rows: auto minmax(0, 1fr);
    }

    .nav {
      display: none;
    }

    .nav-select {
      display: block;
      margin: 12px 56px 0 var(--pad-x);
    }

    .content {
      grid-row: 2;
    }
  }

  .about-rest {
    margin-top: 20px;
  }
</style>
