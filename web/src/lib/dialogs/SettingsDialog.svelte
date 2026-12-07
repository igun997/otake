<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { reindex } from '../actions';
  import { api } from '../api';
  import ChatForm from '../settings/ChatForm.svelte';
  import EngineForm from '../settings/EngineForm.svelte';
  import FilesForm from '../settings/FilesForm.svelte';
  import McpSection from '../settings/McpSection.svelte';
  import MediaForm from '../settings/MediaForm.svelte';
  import RequirementsList from '../settings/RequirementsList.svelte';
  import ServersSection from '../settings/ServersSection.svelte';
  import SpeechForm from '../settings/SpeechForm.svelte';
  import SyncSection from '../settings/SyncSection.svelte';
  import TokensSection from '../settings/TokensSection.svelte';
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

  type Section = { id: string; label: string };
  const groups: { label: string; sections: Section[] }[] = [
    {
      label: 'Workspace',
      sections: [
        { id: 'sec-engine', label: 'Knowledge engine' },
        { id: 'sec-media', label: 'Media' },
        { id: 'sec-speech', label: 'Speech to text' },
        { id: 'sec-chat', label: 'Chat model' },
        { id: 'sec-files', label: 'Files' },
        { id: 'sec-sync', label: 'Sync' },
      ],
    },
    {
      label: 'This Otake',
      sections: [
        { id: 'sec-requirements', label: 'Requirements' },
        { id: 'sec-tokens', label: 'Access tokens' },
        { id: 'sec-mcp', label: 'AI agents (MCP)' },
        { id: 'sec-servers', label: 'Servers' },
        { id: 'sec-appearance', label: 'Appearance' },
        { id: 'sec-about', label: 'About' },
      ],
    },
  ];
  const sections = groups.flatMap((g) => g.sections);
  const FIRST = 'sec-engine';
  // This browser's own settings and the read-only About stay usable for everyone.
  const LOCAL = new Set(['sec-appearance', 'sec-about']);

  let draft = $state<SettingsDraft | null>(null);
  // The payload as the server has it: the form is dirty when the draft's payload differs.
  let baseline = $state('');
  let loadError = $state('');
  let saving = $state(false);
  let active = $state(FIRST);

  const dirty = $derived(draft !== null && JSON.stringify(draft.toPayload()) !== baseline);
  const activeSection = $derived(sections.find((s) => s.id === active) ?? sections[0]);

  async function load(): Promise<void> {
    draft = null;
    loadError = '';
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
        active = FIRST;
        void load();
        void requirements.load();
      });
    }
  });
  // The form arrives after the dialog opens, so the focus the dialog set on open found nothing: take it now.
  $effect(() => {
    if (!open || draft === null) return;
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

  function setTheme(value: ThemeChoice): void {
    theme.set(value);
  }
</script>

<Modal {open} title="Settings" width="settings" bare {onclose}>
  {#if loadError}
    <div class="state">
      <p class="notice notice-error" role="alert">{loadError}</p>
    </div>
  {:else if !draft}
    <div class="state">
      <p class="field-hint"><span class="spinner"></span> Loading settings…</p>
    </div>
  {:else}
    {@const current = draft}
    <div class="frame">
      <div class="settings">
        <nav class="nav" aria-label="Settings sections">
          {#each groups as group (group.label)}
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
          {#each groups as group (group.label)}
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
            {#if !session.admin && !LOCAL.has(active)}
              <p class="notice" role="note">Only an administrator can change these settings, so they are shown read-only.</p>
            {/if}

            <section class="sec" aria-labelledby="h-{active}">
              <h3 id="h-{active}" class="section-title">{activeSection?.label}</h3>

              <fieldset class="sec-body" disabled={!session.admin && !LOCAL.has(active)}>
                {#if active === 'sec-engine'}
                  <EngineForm draft={current} />
                {:else if active === 'sec-media'}
                  <MediaForm draft={current} />
                {:else if active === 'sec-speech'}
                  <SpeechForm draft={current} />
                {:else if active === 'sec-chat'}
                  <ChatForm draft={current} ffmpeg={workspace.status?.ffmpeg ?? null} />
                {:else if active === 'sec-files'}
                  <FilesForm draft={current} />
                {:else if active === 'sec-sync'}
                  <SyncSection />
                {:else if active === 'sec-requirements'}
                  <RequirementsList />
                {:else if active === 'sec-tokens'}
                  {#if session.admin}<TokensSection />{/if}
                {:else if active === 'sec-mcp'}
                  <McpSection />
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
  .state {
    padding: 36px 40px;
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
    background: var(--bg-sidebar);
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
    color: var(--text-sidebar);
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
