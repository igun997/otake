<script lang="ts">
  import { onMount } from 'svelte';
  import { plugins, type InstalledPlugin } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage, formatTime } from '../util';
  import PluginApprovalList from './PluginApprovalList.svelte';
  import PluginIcon from './PluginIcon.svelte';

  // `onchange` takes the plugin as the server now has it; null when it was removed. `icon` is the one
  // its listing has; `source` names the marketplace it came from when that is not Otake's own.
  let {
    plugin,
    icon = null,
    source = '',
    onchange,
  }: {
    plugin: InstalledPlugin;
    icon?: { marketplace: string; path: string | null } | null;
    source?: string;
    onchange: (next: InstalledPlugin | null) => void;
  } = $props();

  const id = $derived(plugin.manifest.id);
  const record = $derived(plugin.record);
  const available = $derived(record.available);

  // The form as typed. A text setting holds its value; a secret holds only what is typed, never the stored one.
  let values = $state<Record<string, string>>({});
  // Secrets marked to be removed on the next save.
  let clearing = $state<Record<string, boolean>>({});
  // The action on its way ("save", "update" …): the buttons wait for it.
  let busy = $state('');
  let error = $state('');

  onMount(() => reset(plugin));

  function reset(next: InstalledPlugin): void {
    values = Object.fromEntries(next.settings.map((s) => [s.key, s.secret ? '' : (s.value ?? '')]));
    clearing = {};
  }

  /** What the form would send: null clears a setting, a value sets it; a setting not named stays. */
  function changes(): Record<string, string | null> {
    const out: Record<string, string | null> = {};
    for (const s of plugin.settings) {
      const typed = values[s.key] ?? '';
      if (s.secret) {
        if (clearing[s.key]) out[s.key] = null;
        else if (typed !== '') out[s.key] = typed;
      } else if (typed !== (s.value ?? '')) {
        out[s.key] = typed === '' ? null : typed;
      }
    }
    return out;
  }

  const pending = $derived(Object.keys(changes()).length > 0);

  /** Runs one request with the buttons waiting for it. A failure is shown in the card. */
  async function act(name: string, work: () => Promise<InstalledPlugin | null>): Promise<boolean> {
    if (busy !== '') return false;
    busy = name;
    error = '';
    try {
      onchange(await work());
      return true;
    } catch (err) {
      error = errorMessage(err);
      return false;
    } finally {
      busy = '';
    }
  }

  async function save(): Promise<void> {
    const settings = changes();
    if (Object.keys(settings).length === 0) return;
    await act('save', async () => {
      const next = await plugins.save(id, { settings });
      reset(next);
      return next;
    });
  }

  async function setAutomatic(input: HTMLInputElement): Promise<void> {
    const on = input.checked;
    const saved = await act('automatic', () => plugins.save(id, { automatic: on }));
    if (!saved) input.checked = record.automatic;
  }

  async function update(): Promise<void> {
    if (!available) return;
    if (available.asks_more) {
      const yes = await prompts.confirm({
        title: `Update ${plugin.manifest.name}?`,
        message: `Version ${available.version} asks for the access listed above. Install it with that access?`,
        okLabel: 'Update',
      });
      if (!yes) return;
      await act('update', () => plugins.update(id, available.approval));
    } else {
      await act('update', () => plugins.update(id));
    }
  }

  async function check(): Promise<void> {
    await act('check', async () => {
      const next = await plugins.check(id);
      toasts.show(
        next.record.available ? `Version ${next.record.available.version} is available.` : 'No newer release.',
        'ok',
      );
      return next;
    });
  }

  async function back(): Promise<void> {
    const previous = record.previous;
    await act('back', async () => {
      const next = await plugins.back(id);
      toasts.show(`Back on version ${previous}.`, 'ok');
      return next;
    });
  }

  async function remove(): Promise<void> {
    const yes = await prompts.confirm({
      title: `Remove ${plugin.manifest.name}?`,
      message:
        'Every version of it and its settings are removed. What workspaces kept about it stays in their .otake folders.',
      okLabel: 'Remove',
      danger: true,
    });
    if (!yes) return;
    await act('remove', async () => {
      await plugins.remove(id);
      return null;
    });
  }
</script>

<article class="plugin" aria-labelledby="plugin-{id}">
  <header class="head">
    <PluginIcon marketplace={icon?.marketplace ?? null} path={icon?.path ?? null} size={40} />
    <div class="names">
      <h4 id="plugin-{id}" class="title">{plugin.manifest.name} <span class="muted">{record.current}</span></h4>
      <p class="field-hint">{plugin.manifest.description}</p>
    </div>
    {#if record.listed}
      <span class="chip chip-ok">Reviewed</span>
    {:else if source}
      <span class="chip">From {source}</span>
    {:else}
      <span class="chip chip-warn">Not reviewed</span>
    {/if}
  </header>

  <dl class="kv">
    <dt>Repository</dt>
    <dd>
      <a class="link" href="https://github.com/{record.repository}" target="_blank" rel="noopener noreferrer">
        {record.repository}
      </a>
    </dd>
    <dt>Last looked for a release</dt>
    <dd>{record.checked ? formatTime(record.checked) : 'Not yet'}</dd>
  </dl>

  {#if available}
    <div class="update">
      <p>Version {available.version} is available.</p>
      {#if available.notes}
        <p class="field-hint">{available.notes}</p>
      {/if}
      {#if available.asks_more}
        <p class="field-hint">It asks for more than was approved. Read it before you update.</p>
        <PluginApprovalList approval={available.approval} />
      {/if}
      <div class="actions">
        <button type="button" class="btn btn-primary" disabled={busy !== ''} aria-busy={busy === 'update'} onclick={() => void update()}>
          Update
        </button>
      </div>
    </div>
  {/if}

  {#if record.note}
    <p class="notice notice-warn" role="status">{record.note}</p>
  {/if}

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="auto-{id}">Update by itself</label>
      <span class="setting-desc">Looks for a release once a day and installs it. A release that asks for more waits for you.</span>
    </div>
    <div class="setting-control">
      <span class="switch">
        <input
          id="auto-{id}"
          type="checkbox"
          role="switch"
          checked={record.automatic}
          disabled={busy !== ''}
          onchange={(e) => void setAutomatic(e.currentTarget)}
        />
      </span>
    </div>
  </div>

  {#if plugin.settings.length > 0}
    <form
      class="stack"
      aria-label="Settings of {plugin.manifest.name}"
      onsubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {#each plugin.settings as s (s.key)}
        <div class="stack setting-field">
          <label class="field" for="set-{id}-{s.key}">
            <span>{s.label}{#if s.secret && s.set} <span class="chip">Saved</span>{/if}</span>
            {#if s.secret}
              <input
                id="set-{id}-{s.key}"
                class="input"
                type="password"
                autocomplete="new-password"
                spellcheck="false"
                bind:value={values[s.key]}
                oninput={() => (clearing[s.key] = false)}
                placeholder={s.set ? 'Saved. Leave empty to keep it.' : 'Not set'}
                aria-describedby="set-hint-{id}-{s.key}"
              />
            {:else}
              <input
                id="set-{id}-{s.key}"
                class="input"
                type="text"
                autocomplete="off"
                spellcheck="false"
                autocapitalize="off"
                bind:value={values[s.key]}
                aria-describedby="set-hint-{id}-{s.key}"
              />
            {/if}
          </label>
          <p id="set-hint-{id}-{s.key}" class="field-hint">
            {#if clearing[s.key]}The saved secret is removed when you save.{:else if s.hint}{s.hint}{/if}
          </p>
          {#if s.secret && s.set}
            <div>
              <button
                type="button"
                class="btn btn-sm"
                disabled={busy !== ''}
                onclick={() => {
                  values[s.key] = '';
                  clearing[s.key] = true;
                }}
              >
                Remove saved secret
              </button>
            </div>
          {/if}
        </div>
      {/each}
      <div>
        <button type="submit" class="btn btn-primary" disabled={busy !== '' || !pending} aria-busy={busy === 'save'}>
          {#if busy === 'save'}<span class="spinner"></span>{/if} Save settings
        </button>
      </div>
    </form>
  {/if}

  {#if error}
    <p class="notice notice-error" role="alert">{error}</p>
  {/if}

  <div class="actions">
    <button type="button" class="btn" disabled={busy !== ''} aria-busy={busy === 'check'} onclick={() => void check()}>
      Check for updates
    </button>
    {#if record.previous}
      <button type="button" class="btn" disabled={busy !== ''} onclick={() => void back()}>
        Go back to version {record.previous}
      </button>
    {/if}
    <button type="button" class="btn btn-danger" disabled={busy !== ''} onclick={() => void remove()}>Remove</button>
  </div>
</article>

<style>
  .plugin {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }

  .head {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    min-width: 0;
  }

  .names {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .title {
    margin: 0;
    font-size: 16px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .update {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border-radius: var(--radius);
    background: var(--bg-callout);
  }

  .update p {
    margin: 0;
    font-size: 14px;
  }

  .setting-field {
    gap: 6px;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .link {
    color: var(--text);
    text-decoration: underline;
    text-decoration-color: var(--link-underline);
    text-underline-offset: 2px;
    overflow-wrap: anywhere;
  }
</style>
