<script lang="ts">
  // Which browser the agents of this Otake drive: Obscura, which Otake downloads and keeps,
  // or a Chrome that is installed on this machine. Each workspace switches the browser on for
  // its own agent; this is only about the program.
  import { onMount } from 'svelte';
  import { api, type BrowserInfo } from '../api';
  import { requirements } from '../stores/requirements.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../util';

  let info = $state<BrowserInfo | null>(null);
  let loadError = $state('');
  let engine = $state<BrowserInfo['engine']>('obscura');
  let path = $state('');
  let privateNetwork = $state(false);
  let saving = $state(false);
  let installing = $state(false);

  const row = $derived(requirements.get('browser'));
  const busy = $derived(installing || row?.status === 'installing');
  const dirty = $derived(
    info !== null && (engine !== info.engine || path.trim() !== info.path || privateNetwork !== info.private_network),
  );

  function take(next: BrowserInfo): void {
    info = next;
    engine = next.engine;
    path = next.path;
    privateNetwork = next.private_network;
  }

  async function load(): Promise<void> {
    try {
      take(await api.browser());
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  onMount(() => {
    void load();
    void requirements.load();
  });

  // An install that ended: what was found is asked for again.
  let wasBusy = false;
  $effect(() => {
    const now = row?.status === 'installing';
    if (wasBusy && !now) void load();
    wasBusy = now;
  });

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving) return;
    saving = true;
    try {
      take(await api.browserSave({ engine, path: path.trim(), private_network: privateNetwork }));
      void requirements.load();
      toasts.show('Saved. The next request uses it.', 'ok');
    } catch (err) {
      toasts.error(err);
    } finally {
      saving = false;
    }
  }

  async function install(): Promise<void> {
    installing = true;
    try {
      await requirements.install('browser');
    } catch (err) {
      toasts.error(err);
    } finally {
      installing = false;
    }
  }
</script>

{#if loadError}
  <p class="notice notice-error" role="alert">{loadError}</p>
{:else if info === null}
  <p class="field-hint"><span class="spinner"></span> Loading…</p>
{:else}
  <form class="stack" onsubmit={save}>
    <p class="field-hint">
      The agent of a workspace can open web pages when its workspace allows it (Settings, Agent). This is the browser
      it drives. It has no window: you see what it did as pictures with each request.
    </p>

    <fieldset class="engines">
      <legend>Browser</legend>
      <label class="engine">
        <input type="radio" name="engine" value="obscura" bind:group={engine} />
        <span>
          <strong>Obscura</strong>
          <span class="field-hint">A small browser made for this. Otake downloads it (about 70 MB) and keeps it up to date.</span>
        </span>
      </label>
      <label class="engine">
        <input type="radio" name="engine" value="chrome" bind:group={engine} />
        <span>
          <strong>Chrome or Chromium on this machine</strong>
          <span class="field-hint">For sites that do not work in Obscura. It has to be installed already.</span>
        </span>
      </label>
    </fieldset>

    <div class="found" role="status">
      {#if dirty}
        <span class="chip">Save to check</span>
      {:else if info.found.path}
        <span class="chip chip-ok">Ready</span>
        <span class="field-hint">
          {info.found.engine === 'chrome' ? 'Chrome' : 'Obscura'}
          {info.found.version ?? ''} at <code>{info.found.path}</code>
        </span>
      {:else}
        <span class="chip chip-warn">Not found</span>
        {#if info.engine === 'obscura' && info.found.installable}
          <button type="button" class="btn btn-sm btn-primary" disabled={busy} onclick={install}>
            {#if busy}<span class="spinner"></span>{/if} Download Obscura
          </button>
          {#if row?.progress}<span class="field-hint">{row.progress}</span>{/if}
        {:else if info.engine === 'obscura'}
          <span class="field-hint">Obscura has no download for this machine. Choose Chrome, or give the path of an Obscura you installed.</span>
        {:else}
          <span class="field-hint">No Chrome or Chromium was found. Install one, or give its path below.</span>
        {/if}
      {/if}
    </div>
    {#if row?.status === 'failed' && row.detail}
      <p class="notice notice-error" role="alert">{row.detail}</p>
    {/if}

    <label class="field">
      <span>Path of the program (optional)</span>
      <input
        class="input"
        name="path"
        bind:value={path}
        placeholder="Found by itself"
        autocapitalize="none"
        autocomplete="off"
        spellcheck="false"
      />
    </label>

    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="browser-private">Let it open addresses of this network</label>
        <span class="setting-desc">
          Such as an intranet, 192.168.x.x or localhost. Off, the agent reaches the internet only, so a web page cannot
          send it to a device or service inside your network.
        </span>
      </div>
      <div class="setting-control">
        <span class="switch"><input id="browser-private" type="checkbox" bind:checked={privateNetwork} /></span>
      </div>
    </div>

    <div class="dialog-actions">
      <button type="submit" class="btn btn-primary" disabled={saving || !dirty}>Save the browser</button>
    </div>
  </form>
{/if}

<style>
  .engines {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    border: 0;
  }

  .engines legend {
    padding: 0 0 6px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-muted);
  }

  .engine {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    cursor: pointer;
  }

  .engine:has(input:checked) {
    border-color: var(--accent);
    background: var(--accent-tint);
  }

  .engine input {
    flex: none;
    margin-top: 3px;
  }

  .engine > span {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .found {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
</style>
