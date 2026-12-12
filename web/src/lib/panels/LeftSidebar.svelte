<script lang="ts">
  import {
    CalendarClock,
    CalendarDays,
    ChevronDown,
    House,
    ListChecks,
    Network,
    PanelLeft,
    Puzzle,
    Search,
    Settings,
    SquarePen,
    Tag,
  } from '@lucide/svelte';
  import { createNote, openDaily, openGraph, openHome } from '../actions';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { session } from '../stores/session.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { tasks } from '../stores/tasks.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import Logo from '../ui/Logo.svelte';
  import FilesPanel from './FilesPanel.svelte';
  import SidebarFooter from './SidebarFooter.svelte';

  const atAgent = $derived(ui.place === 'agent');
  const ofAgent = $derived(atAgent || ui.place === 'tasks' || ui.place === 'schedules');
  const atHome = $derived(!ofAgent && ui.place !== 'plugin' && (ui.place !== 'view' || tabs.active === null));
  const atGraph = $derived(ui.place !== 'plugin' && !atHome && tabs.active?.kind === 'graph');
</script>

<aside class="sidebar" aria-label="Sidebar">
  <div class="head">
    <button class="ws-switch" aria-label="Switch workspace" title="Switch workspace" onclick={() => ui.openDialog('workspaces')}>
      <span class="tile" aria-hidden="true"><Logo size={16} /></span>
      <span class="ws-name">{workspace.name || 'Files'}</span>
      <ChevronDown size={14} aria-hidden="true" />
    </button>
    <div class="head-actions">
      <button class="icon-btn" aria-label="Collapse sidebar" title="Collapse sidebar" onclick={() => ui.toggleLeft()}>
        <PanelLeft size={16} aria-hidden="true" />
      </button>
      {#if session.canWrite}
        <button class="icon-btn" aria-label="New note" title="New note" onclick={() => createNote('')}>
          <SquarePen size={16} aria-hidden="true" />
        </button>
      {/if}
    </div>
  </div>

  <nav class="nav" aria-label="Places">
    <button class="nav-row" aria-current={atHome ? 'page' : undefined} onclick={openHome}>
      <span class="ico" aria-hidden="true"><House size={16} /></span>
      <span>Home</span>
    </button>
    <button class="nav-row" aria-current={atAgent ? 'page' : undefined} onclick={() => ui.go('agent')}>
      <span class="ico" aria-hidden="true"><Logo size={16} /></span>
      <span>Agent</span>
    </button>
    <button class="nav-row" aria-current={ui.place === 'tasks' ? 'page' : undefined} onclick={() => ui.go('tasks')}>
      <span class="ico" aria-hidden="true"><ListChecks size={16} /></span>
      <span>Tasks</span>
      {#if tasks.needing > 0}
        <span class="count" title="{tasks.needing} need your action">
          {tasks.needing}<span class="sr-only"> need your action</span>
        </span>
      {/if}
    </button>
    <button class="nav-row" aria-current={ui.place === 'schedules' ? 'page' : undefined} onclick={() => ui.go('schedules')}>
      <span class="ico" aria-hidden="true"><CalendarClock size={16} /></span>
      <span>Schedules</span>
    </button>
    <button class="nav-row" title="Search (Ctrl+K)" onclick={() => ui.focusSearch()}>
      <span class="ico" aria-hidden="true"><Search size={16} /></span>
      <span>Search</span>
    </button>
    {#if session.canWrite}
      <button class="nav-row" title="Open today's daily note" onclick={openDaily}>
        <span class="ico" aria-hidden="true"><CalendarDays size={16} /></span>
        <span>Today</span>
      </button>
    {/if}
    <button class="nav-row" aria-current={atGraph ? 'page' : undefined} onclick={openGraph}>
      <span class="ico" aria-hidden="true"><Network size={16} /></span>
      <span>Graph view</span>
    </button>
    <button class="nav-row" onclick={() => ui.openDialog('tags')}>
      <span class="ico" aria-hidden="true"><Tag size={16} /></span>
      <span>Tags</span>
    </button>
    {#each pluginsStore.inPlace('page') as item (`${item.plugin.id}/${item.view.id}`)}
      {@const current = ui.place === 'plugin' && ui.pluginPage?.plugin === item.plugin.id && ui.pluginPage?.view === item.view.id}
      <button class="nav-row" aria-current={current ? 'page' : undefined} onclick={() => ui.openPluginPage(item.plugin.id, item.view.id)}>
        <span class="ico" aria-hidden="true"><Puzzle size={16} /></span>
        <span>{item.view.title}</span>
      </button>
    {/each}
  </nav>

  <FilesPanel />

  <div class="foot">
    <button class="nav-row" onclick={() => ui.openDialog('settings')}>
      <span class="ico" aria-hidden="true"><Settings size={16} /></span>
      <span>Settings</span>
    </button>
    <SidebarFooter />
  </div>
</aside>

<style>
  .sidebar {
    width: var(--sidebar-w);
    flex: none;
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-page);
  }

  .head {
    position: relative;
    display: flex;
    align-items: center;
    gap: 4px;
    height: 56px;
    padding: 0 8px;
    flex: none;
  }

  .ws-switch {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 40px;
    padding: 0 6px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text);
    font-weight: 600;
    text-align: left;
    transition: background-color var(--transition);
  }

  .ws-switch:hover {
    background: var(--bg-hover);
  }

  /* The mark, as it stands in the app's icon: ink on the teal. */
  .tile {
    display: inline-grid;
    place-items: center;
    width: 28px;
    height: 28px;
    flex: none;
    border-radius: 8px;
    background: var(--accent);
    color: var(--accent-contrast);
  }

  .ws-name {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ws-switch > :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .head-actions {
    display: none;
    align-items: center;
    gap: 2px;
    flex: none;
    margin-left: auto;
  }

  .sidebar:hover .head-actions,
  .sidebar:focus-within .head-actions {
    display: flex;
  }

  /* Without a pointer that hovers there is nothing to reveal them: they are always there. */
  @media (hover: none) {
    .head-actions {
      display: flex;
    }
  }

  .nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 0 8px;
    flex: none;
  }

  .nav-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: var(--row-h);
    padding: 0 8px 0 6px;
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text-muted);
    font-size: 14px;
    font-weight: 500;
    text-align: left;
    white-space: nowrap;
    transition: background-color var(--transition);
  }

  .nav-row:hover {
    background: var(--bg-hover);
  }

  /* How many of a place's things need a person. */
  .count {
    display: inline-grid;
    place-items: center;
    min-width: 18px;
    height: 18px;
    margin-inline-start: auto;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--warn-soft);
    color: var(--text);
    font-size: 11px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  /* Where you are: a raised row, in the text colour. */
  .nav-row[aria-current='page'] {
    background: var(--bg);
    box-shadow: var(--shadow-card);
    color: var(--text);
  }

  .nav-row[aria-current='page'] .ico {
    color: var(--accent-text);
  }

  .ico {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    flex: none;
    color: var(--icon);
  }

  .foot {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 0 8px;
    margin-top: 4px;
    flex: none;
  }

  .foot .nav-row {
    margin-bottom: 4px;
  }
</style>
