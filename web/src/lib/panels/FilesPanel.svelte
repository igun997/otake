<script lang="ts">
  import { tick } from 'svelte';
  import { ChevronRight, ChevronsDownUp, FilePlus, Folder, FolderOpen, FolderPlus } from '@lucide/svelte';
  import {
    copyPath,
    createFolder,
    createNote,
    deleteEntry,
    moveInto,
    openPath,
    renameEntry,
    uploadFiles,
  } from '../actions';
  import type { Kind } from '../api';
  import { menu, type MenuEntry } from '../stores/menu.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { vault } from '../stores/vault.svelte';
  import { buildRows, type TreeRow } from '../tree';
  import { dirname, entryName } from '../util';
  import KindIcon from '../ui/KindIcon.svelte';

  const DRAG_TYPE = 'application/x-otake-path';

  const rows = $derived(buildRows(vault.entries, vault.expanded));
  const activePath = $derived(tabs.active?.path ?? null);

  let focusedPath = $state<string | null>(null);
  let renaming = $state<string | null>(null);
  let renameDraft = $state('');
  let dropDir = $state<string | null>(null);
  let tree = $state<HTMLDivElement>();

  const rovingPath = $derived(focusedPath ?? rows[0]?.path ?? null);

  $effect(() => vault.saveExpanded());

  function folderOf(row: TreeRow): string {
    return row.isFolder ? row.path : dirname(row.path);
  }

  function toggle(path: string): void {
    if (vault.expanded.has(path)) vault.expanded.delete(path);
    else vault.expanded.add(path);
  }

  function activate(row: TreeRow): void {
    focusedPath = row.path;
    if (row.isFolder) toggle(row.path);
    else openPath(row.path);
  }

  async function focusRow(path: string): Promise<void> {
    focusedPath = path;
    await tick();
    tree?.querySelector<HTMLElement>(`[data-path="${CSS.escape(path)}"]`)?.focus();
  }

  function startRename(row: TreeRow): void {
    renaming = row.path;
    renameDraft = row.name;
  }

  async function commitRename(): Promise<void> {
    const path = renaming;
    if (path === null) return;
    renaming = null;
    const name = renameDraft.trim();
    const entry = vault.entry(path);
    if (!name || !entry || name === entryName(entry)) return;
    await renameEntry(path, name);
  }

  function menuFor(row: TreeRow): MenuEntry[] {
    const dir = folderOf(row);
    return [
      { label: 'New note here', run: () => createNote(dir) },
      { label: 'New folder here', run: () => createFolder(dir) },
      'separator',
      { label: 'Rename…', run: () => startRename(row) },
      { label: 'Copy path', run: () => copyPath(row.path) },
      'separator',
      { label: 'Delete…', danger: true, run: () => deleteEntry(row.path) },
    ];
  }

  function onRowKey(event: KeyboardEvent, row: TreeRow): void {
    const index = rows.findIndex((r) => r.path === row.path);
    const step = (delta: number): void => {
      const next = rows[index + delta];
      if (next) void focusRow(next.path);
    };
    if ((event.key === 'F10' && event.shiftKey) || event.key === 'ContextMenu') {
      menu.openAt(event.currentTarget as HTMLElement, menuFor(row));
    } else if (event.key === 'ArrowDown') {
      step(1);
    } else if (event.key === 'ArrowUp') {
      step(-1);
    } else if (event.key === 'ArrowRight') {
      if (row.isFolder && !row.expanded) vault.expanded.add(row.path);
      else if (row.isFolder) step(1);
    } else if (event.key === 'ArrowLeft') {
      if (row.isFolder && row.expanded) vault.expanded.delete(row.path);
      else if (dirname(row.path)) void focusRow(dirname(row.path));
    } else if (event.key === 'Enter' || event.key === ' ') {
      activate(row);
    } else if (event.key === 'F2') {
      startRename(row);
    } else if (event.key === 'Delete') {
      void deleteEntry(row.path);
    } else {
      return;
    }
    event.preventDefault();
  }

  function acceptsDrop(types: readonly string[]): boolean {
    return types.includes(DRAG_TYPE) || types.includes('Files');
  }

  function onDragStart(event: DragEvent, row: TreeRow): void {
    if (!event.dataTransfer) return;
    event.dataTransfer.setData(DRAG_TYPE, row.path);
    event.dataTransfer.effectAllowed = 'move';
  }

  function onDragOver(event: DragEvent, dir: string): void {
    const dt = event.dataTransfer;
    if (!dt || !acceptsDrop(dt.types)) return;
    event.preventDefault();
    event.stopPropagation();
    dt.dropEffect = dt.types.includes(DRAG_TYPE) ? 'move' : 'copy';
    dropDir = dir;
  }

  function onDrop(event: DragEvent, dir: string): void {
    const dt = event.dataTransfer;
    dropDir = null;
    if (!dt || !acceptsDrop(dt.types)) return;
    event.preventDefault();
    event.stopPropagation();
    const from = dt.getData(DRAG_TYPE);
    if (from) {
      void moveInto(from, dir);
      return;
    }
    const files = Array.from(dt.files);
    if (files.length > 0) void uploadFiles(files, dir);
  }

  function collapseAll(): void {
    vault.expanded.clear();
  }

  function selectAll(node: HTMLInputElement): void {
    node.focus();
    node.select();
  }
</script>


<div class="panel">
  <div class="panel-head">
    <span class="panel-title" title={vault.name}>{vault.name || 'Files'}</span>
    <div class="head-actions">
      <button class="icon-btn" aria-label="New note" title="New note" onclick={() => createNote('')}>
        <FilePlus size={15} aria-hidden="true" />
      </button>
      <button class="icon-btn" aria-label="New folder" title="New folder" onclick={() => createFolder('')}>
        <FolderPlus size={15} aria-hidden="true" />
      </button>
      <button class="icon-btn" aria-label="Collapse all" title="Collapse all" onclick={collapseAll}>
        <ChevronsDownUp size={15} aria-hidden="true" />
      </button>
    </div>
  </div>

  <div
    class="tree"
    role="tree"
    tabindex="-1"
    aria-label="Files"
    bind:this={tree}
    class:drop-root={dropDir === ''}
    ondragover={(e) => onDragOver(e, '')}
    ondragleave={(e) => {
      if (e.target === e.currentTarget) dropDir = null;
    }}
    ondrop={(e) => onDrop(e, '')}
  >
    {#each rows as row (row.path)}
      <div
        class="row"
        class:active={row.path === activePath}
        class:drop={dropDir === folderOf(row) && row.isFolder}
        role="treeitem"
        tabindex={row.path === rovingPath ? 0 : -1}
        aria-level={row.depth + 1}
        aria-selected={row.path === activePath}
        aria-expanded={row.isFolder ? row.expanded : undefined}
        data-path={row.path}
        draggable={renaming === null}
        style:padding-left="{6 + row.depth * 12}px"
        onclick={() => activate(row)}
        onkeydown={(e) => onRowKey(e, row)}
        oncontextmenu={(e) => {
          e.preventDefault();
          menu.open(e.clientX, e.clientY, menuFor(row));
        }}
        ondragstart={(e) => onDragStart(e, row)}
        ondragover={(e) => onDragOver(e, folderOf(row))}
        ondragleave={() => {
          if (dropDir === folderOf(row)) dropDir = null;
        }}
        ondrop={(e) => onDrop(e, folderOf(row))}
      >
        {#if row.isFolder}
          <span class="chev" class:open={row.expanded} aria-hidden="true">
            <ChevronRight size={12} />
          </span>
          {#if row.expanded}
            <FolderOpen size={14} aria-hidden="true" />
          {:else}
            <Folder size={14} aria-hidden="true" />
          {/if}
        {:else}
          <span class="chev-space" aria-hidden="true"></span>
          <KindIcon kind={row.kind} size={14} />
        {/if}

        {#if renaming === row.path}
          <input
            class="rename"
            aria-label="Rename {row.name}"
            bind:value={renameDraft}
            use:selectAll
            onclick={(e) => e.stopPropagation()}
            onkeydown={(e) => {
              e.stopPropagation();
              if (e.key === 'Enter') {
                e.preventDefault();
                void commitRename();
              } else if (e.key === 'Escape') {
                e.preventDefault();
                renaming = null;
              }
            }}
            onblur={() => void commitRename()}
          />
        {:else}
          <span class="name">{row.name}</span>
        {/if}
      </div>
    {:else}
      <p class="empty muted">{vault.loaded ? 'This vault is empty. Create a note to start.' : 'Loading files…'}</p>
    {/each}
  </div>
</div>

<style>
  .panel {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .panel-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    padding: 8px 8px 6px 12px;
    min-width: 0;
  }

  .panel-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text-muted);
  }

  .head-actions {
    display: flex;
    gap: 2px;
    flex: none;
  }

  .tree {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 2px 4px 24px;
    outline: none;
  }

  .tree.drop-root {
    background: var(--accent-soft);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    height: var(--row-h);
    padding-right: 6px;
    border-radius: 4px;
    cursor: pointer;
    color: var(--text);
    white-space: nowrap;
    user-select: none;
  }

  .row:hover {
    background: var(--bg-hover);
  }

  .row.active {
    background: var(--bg-active);
  }

  .row.drop {
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .row:focus-visible {
    box-shadow: inset 0 0 0 2px var(--accent);
    border-radius: 4px;
  }

  .row :global(svg) {
    flex: none;
    color: var(--text-muted);
  }

  .chev {
    display: inline-flex;
    width: 12px;
    transition: transform var(--transition);
    color: var(--text-faint);
  }

  .chev.open {
    transform: rotate(90deg);
  }

  .chev-space {
    display: inline-block;
    width: 12px;
    flex: none;
  }

  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .rename {
    min-width: 0;
    flex: 1;
    height: 22px;
    padding: 0 4px;
    border: 1px solid var(--accent);
    border-radius: 4px;
    background: var(--bg-input);
    color: var(--text);
    font: inherit;
  }

  .empty {
    padding: 12px;
    font-size: 12px;
  }
</style>
