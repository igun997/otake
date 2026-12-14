<script lang="ts">
  import { untrack } from 'svelte';
  import Blocks from '../agent/Blocks.svelte';
  import { workspacePlugins, type PluginViewAction, type PluginViewData, type PluginViewField } from '../api';
  import { agent } from '../stores/agent.svelte';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { prompts } from '../stores/prompts.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { errorMessage } from '../util';

  // Draws one view of a plugin: its blocks, the fields to fill in and a button per action. An action posts the
  // fields as they are; the view it answers with replaces this one, or the view is read again.
  // `live`: the view is read again whenever the plugins of the workspace are (a home card, a status line).
  let {
    plugin,
    view,
    path,
    live = false,
    showTitle = true,
  }: {
    plugin: string;
    view: string;
    /** The file a file view is about. */
    path?: string;
    live?: boolean;
    /** A page or a dialog has its title already. */
    showTitle?: boolean;
  } = $props();

  let data = $state<PluginViewData | null>(null);
  let loadError = $state('');
  // The fields as they are typed: a text, a secret, a choice, a switch or a folder.
  let values = $state<Record<string, string | boolean>>({});
  // The action on its way: the buttons wait for it.
  let running = $state('');
  let seq = 0;
  // A unique prefix for the ids of the fields: a view may be drawn twice on one page.
  const uid = Math.random().toString(36).slice(2, 8);

  // The folders a folder field may name: the folders of the workspace, and the whole of it.
  const folders = $derived(
    workspace.entries
      .filter((entry) => entry.kind === 'folder')
      .map((entry) => entry.path)
      .sort((a, b) => a.localeCompare(b)),
  );

  /** Shows a view. `keep`: a field that is still there keeps what was typed into it. */
  function show(next: PluginViewData, keep: boolean): void {
    values = Object.fromEntries(
      next.fields.map((field) => [field.key, keep && field.key in values ? values[field.key]! : field.value]),
    );
    data = next;
  }

  // Counts the readings that came back, so that the next one can be timed from the last.
  let readings = $state(0);

  async function read(keep: boolean): Promise<void> {
    const id = ++seq;
    try {
      const next = await workspacePlugins.view(plugin, view, path);
      if (id !== seq) return;
      show(next, keep);
      loadError = '';
    } catch (err) {
      if (id === seq) loadError = errorMessage(err);
    } finally {
      if (id === seq) readings++;
    }
  }

  // A view that shows work going on asks to be read again: once the last reading is back, and
  // not while a person's action is on its way. What was typed into its fields stays.
  $effect(() => {
    void readings;
    const every = data?.refresh;
    if (!every || running !== '') return;
    const timer = setTimeout(() => void read(true), every * 1000);
    return () => clearTimeout(timer);
  });

  // The agent the plugin brings, when it brings one: the media of its views can be marked up
  // for it, and a view is read again with every step of a run of that agent, since the run
  // may have changed what the view shows.
  const helper = $derived(agent.agents.find((known) => known.id.startsWith(`${plugin}:`))?.id);
  const turn = $derived.by(() => {
    const last = agent.runs.findLast((run) => run.agent === helper);
    return last && helper ? `${last.id}:${last.state}:${last.steps.length}` : '';
  });
  let turned: string | undefined;
  $effect(() => {
    const now = turn;
    untrack(() => {
      if (turned !== undefined && turned !== now) void read(true);
      turned = now;
    });
  });

  // Reads the view when it is first shown, or when the file it is about changes. A live view also reads again
  // when the plugins are read again; its fields keep what was typed.
  let shown = '';
  $effect(() => {
    const key = `${plugin}/${view}?${path ?? ''}`;
    const stamp = live ? pluginsStore.stamp : 0;
    untrack(() => {
      const keep = key === shown && stamp !== 0;
      shown = key;
      void read(keep);
    });
  });

  async function act(action: PluginViewAction): Promise<void> {
    if (running !== '') return;
    if (action.confirm !== null) {
      const yes = await prompts.confirm({ title: action.label, message: action.confirm, okLabel: action.label });
      if (!yes) return;
    }
    running = action.id;
    try {
      const result = await workspacePlugins.action(plugin, view, action.id, { values: { ...values }, path });
      if (result.message) toasts.show(result.message, 'ok');
      if (result.view) show(result.view, false);
      else await read(true);
    } catch (err) {
      toasts.error(err);
    } finally {
      running = '';
    }
  }

  function setValue(field: PluginViewField, value: string | boolean): void {
    values[field.key] = value;
  }

  // The choices of a folder field: the whole workspace (""), then its folders. A folder the view names that
  // the workspace does not have is kept, so it is still shown.
  function folderOptions(field: PluginViewField): { value: string; label: string }[] {
    const current = String(values[field.key] ?? '');
    const known = ['', ...folders];
    const extra = current !== '' && !known.includes(current) ? [current] : [];
    return [...known, ...extra].map((value) => ({ value, label: value === '' ? 'Whole workspace' : value }));
  }
</script>

<div class="pview" aria-busy={running !== '' || data === null}>
  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {:else if data === null}
    <p class="muted"><span class="spinner"></span> Loading…</p>
  {:else}
    {#if showTitle}
      <h3 class="ptitle">{data.title}</h3>
    {/if}

    {#if data.blocks.length > 0}
      <Blocks blocks={data.blocks} by={helper} />
    {/if}

    {#each data.fields as field (field.key)}
      {#if field.kind === 'toggle'}
        <div class="setting">
          <div class="setting-text">
            <label class="setting-label" for="pv-{uid}-{field.key}">{field.label}</label>
            {#if field.hint}<span class="setting-desc">{field.hint}</span>{/if}
          </div>
          <div class="setting-control">
            <span class="switch">
              <input
                id="pv-{uid}-{field.key}"
                type="checkbox"
                role="switch"
                checked={values[field.key] === true}
                disabled={running !== ''}
                onchange={(e) => setValue(field, e.currentTarget.checked)}
              />
            </span>
          </div>
        </div>
      {:else if field.kind === 'select'}
        <div class="field">
          <label class="field-label" for="pv-{uid}-{field.key}">{field.label}</label>
          <select
            id="pv-{uid}-{field.key}"
            class="select"
            value={String(values[field.key] ?? '')}
            disabled={running !== ''}
            aria-describedby={field.hint ? `pv-${uid}-${field.key}-hint` : undefined}
            onchange={(e) => setValue(field, e.currentTarget.value)}
          >
            {#each field.options as option (option.value)}
              <option value={option.value}>{option.label}</option>
            {/each}
          </select>
          {#if field.hint}<p id="pv-{uid}-{field.key}-hint" class="field-hint">{field.hint}</p>{/if}
        </div>
      {:else if field.kind === 'folder'}
        <div class="field">
          <label class="field-label" for="pv-{uid}-{field.key}">{field.label}</label>
          <select
            id="pv-{uid}-{field.key}"
            class="select"
            value={String(values[field.key] ?? '')}
            disabled={running !== ''}
            aria-describedby={field.hint ? `pv-${uid}-${field.key}-hint` : undefined}
            onchange={(e) => setValue(field, e.currentTarget.value)}
          >
            {#each folderOptions(field) as option (option.value)}
              <option value={option.value}>{option.label}</option>
            {/each}
          </select>
          {#if field.hint}<p id="pv-{uid}-{field.key}-hint" class="field-hint">{field.hint}</p>{/if}
        </div>
      {:else}
        <div class="field">
          <label class="field-label" for="pv-{uid}-{field.key}">{field.label}</label>
          <input
            id="pv-{uid}-{field.key}"
            class="input"
            type={field.kind === 'secret' ? 'password' : 'text'}
            autocomplete={field.kind === 'secret' ? 'new-password' : 'off'}
            autocapitalize="off"
            spellcheck="false"
            value={String(values[field.key] ?? '')}
            disabled={running !== ''}
            aria-describedby={field.hint ? `pv-${uid}-${field.key}-hint` : undefined}
            oninput={(e) => setValue(field, e.currentTarget.value)}
          />
          {#if field.hint}<p id="pv-{uid}-{field.key}-hint" class="field-hint">{field.hint}</p>{/if}
        </div>
      {/if}
    {/each}

    {#if data.actions.length > 0}
      <div class="actions">
        {#each data.actions as action (action.id)}
          <button
            type="button"
            class="btn"
            class:btn-primary={action.primary}
            disabled={running !== ''}
            aria-busy={running === action.id}
            onclick={() => void act(action)}
          >
            {action.label}
          </button>
        {/each}
      </div>
    {/if}
  {/if}
</div>

<style>
  .pview {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  .ptitle {
    margin: 0;
    font-size: 16px;
    font-weight: 500;
    line-height: 1.3;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .field-label {
    font-size: 12px;
    font-weight: 500;
    color: var(--text-muted);
  }

  .field .input,
  .field .select {
    width: 100%;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
