<script lang="ts">
  import { untrack } from 'svelte';
  import { CircleCheck, Download, TriangleAlert } from '@lucide/svelte';
  import { api, type UtekeProbe } from '../api';
  import { errorMessage } from '../util';
  import { toasts } from '../stores/toasts.svelte';
  import type { SettingsDraft } from './draft.svelte';

  let { draft }: { draft: SettingsDraft } = $props();

  type Choice = 'managed' | 'external' | 'builtin';

  const choice = $derived<Choice>(
    draft.value.adapter.kind === 'builtin' ? 'builtin' : draft.value.adapter.uteke.mode,
  );

  let probe = $state<UtekeProbe | null>(null);
  let probeError = $state('');
  let probing = $state(false);
  let installing = $state(false);

  async function loadProbe(): Promise<void> {
    probing = true;
    probeError = '';
    try {
      probe = await api.utekeProbe();
    } catch (err) {
      probeError = errorMessage(err);
    } finally {
      probing = false;
    }
  }

  async function install(): Promise<void> {
    installing = true;
    try {
      probe = await api.utekeInstall();
      toasts.show(probe.ok ? 'uteke installed.' : 'uteke was downloaded but is not ready.', probe.ok ? 'ok' : 'error');
    } catch (err) {
      toasts.error(err);
    } finally {
      installing = false;
    }
  }

  function choose(next: Choice): void {
    if (next === 'builtin') {
      draft.value.adapter.kind = 'builtin';
    } else {
      draft.value.adapter.kind = 'uteke';
      draft.value.adapter.uteke.mode = next;
    }
  }

  // Probe the managed engine whenever it is selected.
  $effect(() => {
    if (choice === 'managed') untrack(() => void loadProbe());
  });
</script>

<fieldset class="group">
  <legend>Knowledge engine</legend>
  <p class="field-hint">Search by meaning and similar notes need an engine. Keyword search works without one.</p>

  <div class="choices" role="radiogroup" aria-label="Knowledge engine">
    <label class="choice">
      <input type="radio" name="engine" checked={choice === 'managed'} onchange={() => choose('managed')} />
      <span>uteke (managed)</span>
    </label>
    <label class="choice">
      <input type="radio" name="engine" checked={choice === 'external'} onchange={() => choose('external')} />
      <span>uteke (external server)</span>
    </label>
    <label class="choice">
      <input type="radio" name="engine" checked={choice === 'builtin'} onchange={() => choose('builtin')} />
      <span>Built-in keyword search</span>
    </label>
  </div>

  {#if choice === 'managed'}
    <div class="probe" aria-live="polite">
      {#if probing}
        <p class="muted"><span class="spinner"></span> Checking uteke…</p>
      {:else if probeError}
        <p class="notice notice-error">{probeError}</p>
      {:else if probe}
        {#if probe.ok}
          <p class="notice notice-ok">
            <CircleCheck size={14} aria-hidden="true" />
            uteke {probe.version} is ready{probe.path ? ` at ${probe.path}` : ''}.
          </p>
        {:else if probe.found}
          <p class="notice notice-warn">
            <TriangleAlert size={14} aria-hidden="true" />
            uteke {probe.version ?? 'unknown version'} is older than {probe.min_version}.
          </p>
        {:else}
          <p class="notice notice-warn">
            <TriangleAlert size={14} aria-hidden="true" />
            uteke was not found on this computer.
          </p>
        {/if}

        {#if !probe.ok}
          {#if probe.installable}
            <button class="btn" onclick={install} disabled={installing} aria-busy={installing}>
              {#if installing}
                <span class="spinner"></span> Downloading uteke… this can take a minute
              {:else}
                <Download size={14} aria-hidden="true" /> Download uteke {probe.pinned_version}
              {/if}
            </button>
          {:else}
            <p class="field-hint">No uteke release exists for this system. Install uteke yourself and set its path below.</p>
          {/if}
        {/if}
      {/if}
    </div>

    <label class="field">
      <span>uteke-serve path</span>
      <input class="input" bind:value={draft.value.adapter.uteke.binary} placeholder="Empty: find it automatically" />
    </label>
  {:else if choice === 'external'}
    <label class="field">
      <span>Server URL</span>
      <input class="input" type="url" bind:value={draft.value.adapter.uteke.url} placeholder="http://127.0.0.1:8767" />
    </label>
    <label class="field">
      <span>Access token</span>
      <input
        class="input"
        type="password"
        autocomplete="off"
        value={draft.tokenInput ?? ''}
        oninput={(e) => (draft.tokenInput = e.currentTarget.value)}
        placeholder={draft.value.adapter.uteke.token_set ? 'Saved. Type to replace.' : 'Not set'}
      />
      {#if draft.tokenInput === ''}
        <span class="field-hint danger-text">The saved token will be removed.</span>
      {:else if draft.value.adapter.uteke.token_set && draft.tokenInput === null}
        <span class="field-hint">A token is saved. Leave this empty to keep it.</span>
      {/if}
    </label>
    {#if draft.value.adapter.uteke.token_set && draft.tokenInput === null}
      <button class="btn btn-ghost" onclick={() => (draft.tokenInput = '')}>Remove saved token</button>
    {/if}
  {:else}
    <p class="field-hint">Keyword search over the text of your notes. Search by meaning and similar notes are off.</p>
  {/if}
</fieldset>

<style>
  .choices {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .probe {
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: flex-start;
  }

  .probe :global(.notice) {
    margin: 0;
  }
</style>
