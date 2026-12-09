<script lang="ts">
  import type { Snippet } from 'svelte';
  import { ArrowLeft, Ellipsis, PanelLeft, PanelRight } from '@lucide/svelte';
  import { openPath, renameByAsking } from '../actions';
  import { docs } from '../stores/docs.svelte';
  import { menu } from '../stores/menu.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import { basename, countWords, noteTitle } from '../util';
  import { fileMenu } from './fileMenu';
  import type { MenuEntry } from '../stores/menu.svelte';
  import { session } from '../stores/session.svelte';

  // The top bar of the page column. A file or folder shows its path as breadcrumbs; the graph view passes its title.
  // Views pass their own controls as `actions`. On home it shows only the sidebar and right panel toggles.
  let { title, actions }: { title?: Snippet; actions?: Snippet } = $props();

  const active = $derived(ui.place === 'view' ? tabs.active : null);
  const path = $derived(active && active.kind !== 'graph' ? active.path : null);

  /** The folders above the open file, outermost first: "a/b/note.md" gives "a" and "a/b". */
  const folders = $derived.by(() => {
    if (path === null) return [];
    const parts = path.split('/');
    return parts.slice(0, -1).map((name, i) => ({ name, path: parts.slice(0, i + 1).join('/') }));
  });

  const current = $derived(
    path === null ? '' : active?.kind === 'note' ? noteTitle(path) : basename(path),
  );

  const note = $derived(active?.kind === 'note' ? docs.get(active.path) : undefined);
  const text = $derived(note?.text ?? '');

  /**
   * The More menu of what is open. A note being edited also offers its find bar, which only Ctrl+F opened.
   * A name is changed in the sidebar's tree where there is one; a phone, and a folder's page, ask for it.
   */
  function moreMenu(file: string): MenuEntry[] {
    const inTree = !viewport.compact && active?.kind !== 'folder';
    const items = fileMenu(file, () => (inTree ? ui.revealInTree(file, { rename: true }) : void renameByAsking(file)));
    if (!note || ui.mode !== 'edit' || !session.canWrite) return items;
    return [{ label: 'Find in note', run: () => ui.findSeq++ }, 'separator', ...items];
  }
</script>

<header class="top">
  {#if viewport.compact}
    <!-- A phone shows one thing at a time: this is the way back to where it was opened from. -->
    <button class="icon-btn" aria-label="Back" title="Back" onclick={() => ui.back()}>
      <ArrowLeft size={20} aria-hidden="true" />
    </button>
  {:else if !ui.leftOpen}
    <button class="icon-btn open-side" aria-label="Open sidebar" title="Open sidebar" onclick={() => ui.toggleLeft()}>
      <PanelLeft size={18} aria-hidden="true" />
    </button>
  {/if}

  <nav class="crumbs" aria-label="Location">
    <!-- A folder's page carries its own name as its heading: the bar shows only what is above it. -->
    {#each folders as folder, at (folder.path)}
      <button class="crumb" title={folder.path} onclick={() => openPath(folder.path)}>
        {folder.name}
      </button>
      {#if active?.kind !== 'folder' || at < folders.length - 1}
        <span class="sep" aria-hidden="true">/</span>
      {/if}
    {/each}
    {#if path !== null && active?.kind !== 'folder'}
      <span class="current" title={path}>{current}</span>
    {:else if title}
      <span class="current">{@render title()}</span>
    {/if}
  </nav>

  <div class="actions">
    {#if note && ui.mode === 'edit' && session.canWrite}
      <span class="count">{countWords(text)} words · {text.length} characters</span>
    {/if}
    {@render actions?.()}
    {#if path !== null}
      {@const file = path}
      <button
        class="icon-btn"
        aria-label="More"
        title="More"
        aria-haspopup="menu"
        onclick={(e) => menu.openAt(e.currentTarget, moreMenu(file))}
      >
        <Ellipsis size={18} aria-hidden="true" />
      </button>
    {/if}
    <!-- A phone has the details of a file in a drawer; the agent has its own place in the bar. -->
    {#if !viewport.compact || tabs.activeFile !== null}
      <button
        class="icon-btn open-details"
        aria-label={viewport.compact ? 'Details' : 'Toggle right panel'}
        aria-pressed={ui.detailsShown}
        title={viewport.compact ? 'Details' : 'Toggle right panel'}
        onclick={() => ui.toggleRight()}
      >
        <PanelRight size={18} aria-hidden="true" />
      </button>
    {/if}
  </div>
</header>

<style>
  .top {
    container-type: inline-size;
    display: flex;
    align-items: center;
    gap: 8px;
    height: var(--topbar-h);
    min-width: 0;
    padding: 0 10px 0 12px;
    flex: none;
  }


  .crumbs {
    flex: 1;
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 0;
    overflow: hidden;
    font-size: 14px;
    white-space: nowrap;
  }

  .crumb {
    flex: 0 0 auto;
    min-width: 0;
    max-width: 160px;
    padding: 2px 6px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-muted);
    font: inherit;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .crumb:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .sep {
    flex: none;
    color: var(--text-faint);
  }

  .current {
    flex: 0 1 auto;
    min-width: 4em;
    padding: 2px 6px;
    overflow: hidden;
    color: var(--text);
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
  }

  .count {
    font-size: 12px;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .actions > .icon-btn {
    color: var(--icon);
  }

  .actions > .icon-btn:hover:not(:disabled) {
    color: var(--text);
  }

  @container (max-width: 640px) {
    .count {
      display: none;
    }
  }

  /* A phone: the folders are in the menu, the bar keeps the name of what is open. */
  @container (max-width: 480px) {
    .crumb,
    .sep {
      display: none;
    }

    .current {
      padding-left: 2px;
    }
  }

  @media (max-width: 767px) {
    .top {
      gap: 4px;
      padding: 0 max(8px, env(safe-area-inset-right, 0px)) 0 max(8px, env(safe-area-inset-left, 0px));
    }

    .actions {
      gap: 4px;
    }
  }
</style>
