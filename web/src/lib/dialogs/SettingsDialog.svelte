<script lang="ts">
  import { untrack } from 'svelte';
  import { reindex } from '../actions';
  import { api } from '../api';
  import EngineForm from '../settings/EngineForm.svelte';
  import { SettingsDraft } from '../settings/draft.svelte';
  import MediaForm from '../settings/MediaForm.svelte';
  import { session } from '../stores/session.svelte';
  import { theme, type Theme } from '../stores/theme.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { vault } from '../stores/vault.svelte';
  import Modal from '../ui/Modal.svelte';
  import { errorMessage } from '../util';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  let draft = $state<SettingsDraft | null>(null);
  let loadError = $state('');
  let saving = $state(false);

  async function load(): Promise<void> {
    draft = null;
    loadError = '';
    try {
      draft = new SettingsDraft(await api.settings());
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  // Every opening reads the current settings from the server.
  $effect(() => {
    if (open) untrack(() => void load());
  });

  async function save(): Promise<void> {
    const current = draft;
    if (!current) return;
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

  function setTheme(value: Theme): void {
    theme.set(value);
  }
</script>

<Modal {open} title="Settings" width="lg" {onclose}>
  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {:else if !draft}
    <p class="muted"><span class="spinner"></span> Loading settings…</p>
  {:else}
    {@const current = draft}
    <form
      class="form"
      onsubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <section aria-labelledby="sec-engine">
        <h3 id="sec-engine" class="sr-only">Knowledge engine</h3>
        <EngineForm draft={current} />
      </section>

      <section aria-labelledby="sec-media">
        <h3 id="sec-media" class="sr-only">Media and AI</h3>
        <div class="stack">
          <MediaForm draft={current} ffmpeg={vault.status?.ffmpeg ?? null} />
        </div>
      </section>

      <fieldset class="group">
        <legend>Files</legend>
        <label class="field">
          <span>Daily notes folder</span>
          <input class="input" bind:value={current.value.daily.folder} placeholder="Vault root" />
        </label>
        <label class="field">
          <span>Daily note file name format</span>
          <input class="input" bind:value={current.value.daily.format} />
        </label>
        <label class="field">
          <span>Attachments folder</span>
          <input class="input" bind:value={current.value.attachments.folder} />
          <span class="field-hint">Where files pasted or dropped into notes are stored.</span>
        </label>
      </fieldset>

      <fieldset class="group">
        <legend>Appearance</legend>
        <div class="segmented" role="radiogroup" aria-label="Theme">
          <label class="segment">
            <input type="radio" name="theme" checked={theme.value === 'dark'} onchange={() => setTheme('dark')} />
            <span>Dark</span>
          </label>
          <label class="segment">
            <input type="radio" name="theme" checked={theme.value === 'light'} onchange={() => setTheme('light')} />
            <span>Light</span>
          </label>
        </div>
      </fieldset>

      <fieldset class="group">
        <legend>About</legend>
        <dl class="about">
          <dt>Version</dt>
          <dd>{session.app?.version ?? ''}</dd>
          <dt>Vault</dt>
          <dd>{session.app?.vault?.name ?? ''}</dd>
          <dt>Path</dt>
          <dd class="path">{session.app?.vault?.path ?? ''}</dd>
          <dt>Knowledge engine</dt>
          <dd>{vault.status ? `${vault.status.adapter.state}: ${vault.status.adapter.message}` : 'Loading…'}</dd>
        </dl>
        <div class="row">
          <button type="button" class="btn" onclick={() => void reindex(false)}>Re-index vault</button>
          <button type="button" class="btn" onclick={() => void reindex(true)}>Full re-index</button>
        </div>
      </fieldset>

      <footer class="footer">
        <button type="button" class="btn" onclick={onclose}>Cancel</button>
        <button type="submit" class="btn btn-primary" disabled={saving} aria-busy={saving}>
          {#if saving}<span class="spinner"></span>{/if} Save
        </button>
      </footer>
    </form>
  {/if}
</Modal>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .form section {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .segmented {
    display: flex;
    gap: 6px;
  }

  .segment {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    cursor: pointer;
  }

  .segment:has(input:checked) {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .about {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 6px 16px;
    margin: 0;
  }

  .about dt {
    color: var(--text-muted);
  }

  .about dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .row {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }

  .footer {
    position: sticky;
    bottom: -16px;
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin: 0 -16px -16px;
    padding: 12px 16px;
    border-top: 1px solid var(--border);
    background: var(--bg-elev);
  }
</style>
