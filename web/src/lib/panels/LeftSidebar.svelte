<script lang="ts">
  import { CalendarDays, ChevronDown, Network, PanelLeft, Search, Settings, SquarePen, Tag, X } from '@lucide/svelte';
  import { createNote, openDaily, openGraph } from '../actions';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import FilesPanel from './FilesPanel.svelte';
  import SidebarFooter from './SidebarFooter.svelte';

  const initial = $derived((workspace.name || 'Files').trim().charAt(0).toUpperCase());
</script>

<aside class="sidebar" aria-label="Sidebar">
  <div class="head">
    <button class="ws-switch" aria-label="Switch workspace" title="Switch workspace" onclick={() => ui.openDialog('workspaces')}>
      <span class="tile" aria-hidden="true">{initial}</span>
      <span class="ws-name">{workspace.name || 'Files'}</span>
      <ChevronDown size={12} aria-hidden="true" />
    </button>
    <div class="head-actions">
      {#if !viewport.compact}
        <button class="icon-btn" aria-label="Collapse sidebar" title="Collapse sidebar" onclick={() => ui.toggleLeft()}>
          <PanelLeft size={16} aria-hidden="true" />
        </button>
      {/if}
      {#if session.canWrite}
        <button class="icon-btn" aria-label="New note" title="New note" onclick={() => createNote('')}>
          <SquarePen size={16} aria-hidden="true" />
        </button>
      {/if}
      {#if viewport.compact}
        <!-- The drawer's way out, in its far corner, and where focus lands when it opens. -->
        <!-- svelte-ignore a11y_autofocus -->
        <button class="icon-btn" aria-label="Close menu" title="Close menu" autofocus onclick={() => ui.closeDrawer('left')}>
          <X size={18} aria-hidden="true" />
        </button>
      {/if}
    </div>
  </div>

  <nav class="nav" aria-label="Main">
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
    <button class="nav-row" title="Graph view" onclick={openGraph}>
      <span class="ico" aria-hidden="true"><Network size={16} /></span>
      <span>Graph view</span>
    </button>
    <button class="nav-row" title="Tags" onclick={() => ui.openDialog('tags')}>
      <span class="ico" aria-hidden="true"><Tag size={16} /></span>
      <span>Tags</span>
    </button>
  </nav>

  <FilesPanel />

  <div class="foot">
    <button class="nav-row" aria-label="Settings" title="Settings" onclick={() => ui.openDialog('settings')}>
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
    background: var(--bg-sidebar);
  }

  .head {
    position: relative;
    display: flex;
    align-items: center;
    gap: 4px;
    height: var(--topbar-h);
    padding: 0 8px 0 8px;
    flex: none;
  }

  .ws-switch {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 6px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text);
    font-size: 14px;
    font-weight: 500;
    text-align: left;
  }

  .ws-switch:hover {
    background: var(--bg-hover);
  }

  .tile {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    flex: none;
    border-radius: var(--radius);
    background: var(--text);
    color: var(--bg);
    font-size: 12px;
    font-weight: 600;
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

  /* In the drawer of a phone-sized window the sidebar is the drawer's whole panel. */
  :global(.drawer-sheet) .sidebar {
    flex: 1;
  }

  /* A phone held sideways: too short to give the file list a scroller of its own under the
     rows above it, so the whole panel scrolls as one. */
  @media (max-height: 540px) {
    :global(.drawer-sheet) .sidebar {
      overflow-y: auto;
    }

    :global(.drawer-sheet) .foot {
      margin-top: auto;
      padding-top: 4px;
    }
  }

  .nav {
    display: flex;
    flex-direction: column;
    gap: 1px;
    padding: 0 8px;
    flex: none;
  }

  .nav-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: var(--row-h);
    padding: 0 6px 0 4px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text-sidebar);
    font-size: 14px;
    font-weight: 500;
    text-align: left;
    white-space: nowrap;
  }

  .nav-row:hover {
    background: var(--bg-hover);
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
    gap: 1px;
    padding: 0 8px;
    margin-top: 4px;
    flex: none;
  }

  .foot .nav-row {
    margin-bottom: 4px;
  }
</style>
