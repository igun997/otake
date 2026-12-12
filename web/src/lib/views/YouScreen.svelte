<script lang="ts">
  // The person's own screen on a phone: who they are, the workspace they are in, how the app
  // looks, and the way to settings and out.
  import { ChevronRight } from '@lucide/svelte';
  import PluginStatusLine from '../plugins/PluginStatusLine.svelte';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { session } from '../stores/session.svelte';
  import { tasks } from '../stores/tasks.svelte';
  import { theme, type ThemeChoice } from '../stores/theme.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';

  const LOOKS: { id: ThemeChoice; label: string }[] = [
    { id: 'system', label: 'System' },
    { id: 'light', label: 'Light' },
    { id: 'dark', label: 'Dark' },
  ];
</script>

<div class="screen">
  <header class="top">
    <h1>You</h1>
  </header>

  <div class="body">
    {#if session.user}
      <div class="card who">
        <span class="name">{session.user.name}</span>
        <span class="muted">{session.user.email}</span>
      </div>
    {/if}

    <ul class="card links">
      <li>
        <button type="button" class="row" onclick={() => ui.openDialog('workspaces')}>
          <span class="row-text">
            <span class="label">Workspace</span>
            <span class="value">{workspace.name}</span>
          </span>
          <ChevronRight size={18} aria-hidden="true" />
        </button>
      </li>
      <li>
        <button type="button" class="row" onclick={() => ui.go('tasks')}>
          <span class="row-text">
            <span class="value">Tasks</span>
            {#if tasks.needing > 0}<span class="label">{tasks.needing} need your action</span>{/if}
          </span>
          <ChevronRight size={18} aria-hidden="true" />
        </button>
      </li>
      <li>
        <button type="button" class="row" onclick={() => ui.go('schedules')}>
          <span class="row-text"><span class="value">Schedules</span></span>
          <ChevronRight size={18} aria-hidden="true" />
        </button>
      </li>
      <li>
        <button type="button" class="row" onclick={() => ui.openDialog('tags')}>
          <span class="row-text"><span class="value">Tags</span></span>
          <ChevronRight size={18} aria-hidden="true" />
        </button>
      </li>
      <!-- The pages plugins add: the sidebar that lists them on a desk is not on a phone. -->
      {#each pluginsStore.inPlace('page') as item (`${item.plugin.id}/${item.view.id}`)}
        <li>
          <button type="button" class="row" onclick={() => ui.openPluginPage(item.plugin.id, item.view.id)}>
            <span class="row-text"><span class="value">{item.view.title}</span></span>
            <ChevronRight size={18} aria-hidden="true" />
          </button>
        </li>
      {/each}
      <li>
        <button type="button" class="row" onclick={() => ui.openDialog('settings')}>
          <span class="row-text"><span class="value">Settings</span></span>
          <ChevronRight size={18} aria-hidden="true" />
        </button>
      </li>
    </ul>

    {#if pluginsStore.inPlace('status').length > 0}
      <div class="card says">
        {#each pluginsStore.inPlace('status') as item (`${item.plugin.id}/${item.view.id}`)}
          <PluginStatusLine plugin={item.plugin.id} view={item.view.id} />
        {/each}
      </div>
    {/if}

    <fieldset class="card look">
      <legend>Appearance</legend>
      <div class="segmented">
        {#each LOOKS as look (look.id)}
          <label class="segment">
            <input type="radio" name="you-theme" checked={theme.choice === look.id} onchange={() => theme.set(look.id)} />
            {look.label}
          </label>
        {/each}
      </div>
    </fieldset>

    {#if session.user}
      <button type="button" class="btn out" onclick={() => session.signOut()}>Sign out</button>
    {/if}
  </div>
</div>

<style>
  .screen {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .top {
    display: flex;
    align-items: center;
    flex: none;
    min-height: var(--topbar-h);
    padding: env(safe-area-inset-top, 0px) max(16px, env(safe-area-inset-right, 0px)) 0
      max(16px, env(safe-area-inset-left, 0px));
  }

  h1 {
    font-size: 22px;
    letter-spacing: -0.01em;
  }

  .body {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-height: 0;
    overflow-y: auto;
    padding: 8px 16px 24px;
  }

  .who {
    display: flex;
    flex-direction: column;
    padding: 16px;
    overflow-wrap: anywhere;
  }

  .name {
    font-size: 16px;
    font-weight: 600;
  }

  .says {
    padding: 10px;
  }

  .links {
    margin: 0;
    padding: 4px;
    list-style: none;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 48px;
    padding: 6px 12px;
    border: 0;
    border-radius: var(--radius-lg);
    background: none;
    text-align: start;
  }

  .row:active {
    background: var(--bg-active);
  }

  .row > :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .row-text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .label {
    font-size: 13px;
    color: var(--text-muted);
  }

  .value {
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .look {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    margin: 0;
    padding: 16px;
    border: 0;
  }

  .look legend {
    float: left;
    width: 100%;
    padding: 0;
    font-weight: 500;
  }

  .look .segmented {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    clear: both;
  }

  .out {
    align-self: flex-start;
  }
</style>
