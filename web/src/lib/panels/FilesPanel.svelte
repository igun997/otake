<script lang="ts">
  import { tick } from 'svelte';
  import {
    ChevronRight,
    ChevronsDownUp,
    Ellipsis,
    FilePlus,
    Folder,
    FolderOpen,
    FolderPlus,
    Upload,
  } from '@lucide/svelte';
  import {
    createFolder,
    createNote,
    deleteEntry,
    moveInto,
    openPath,
    renameEntry,
    uploadFiles,
  } from '../actions';
  import { menu } from '../stores/menu.svelte';
  import { session } from '../stores/session.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { buildRows, type TreeRow } from '../tree';
  import KindIcon from '../ui/KindIcon.svelte';
  import { fileMenu } from '../views/fileMenu';
  import { dirname, entryName } from '../util';

  const DRAG_TYPE = 'application/x-otake-path';

  const rows = $derived(buildRows(workspace.entries, workspace.expanded));
  const activePath = $derived(ui.place === 'view' ? (tabs.active?.path ?? null) : null);

  let focusedPath = $state<string | null>(null);
  let renaming = $state<string | null>(null);
  let renameDraft = $state('');
  let dropDir = $state<string | null>(null);
  let picker = $state<HTMLInputElement | null>(null);
  let tree = $state<HTMLDivElement>();

  const rovingPath = $derived(focusedPath ?? rows[0]?.path ?? null);

  $effect(() => workspace.saveExpanded());

  // A file or folder shown from elsewhere (the top bar): expand its parents, scroll to it, rename it when asked.
  $effect(() => {
    const req = ui.treeRequest;
    if (!req) return;
    ui.treeRequest = null;
    workspace.revealPath(req.path);
    if (req.expand) workspace.expanded.add(req.path);
    void tick().then(() => {
      tree?.querySelector<HTMLElement>(`[data-path="${CSS.escape(req.path)}"]`)?.scrollIntoView({ block: 'nearest' });
      if (req.rename) startRename(req.path);
    });
  });

  function folderOf(row: TreeRow): string {
    return row.isFolder ? row.path : dirname(row.path);
  }

  function toggle(path: string): void {
    if (workspace.expanded.has(path)) workspace.expanded.delete(path);
    else workspace.expanded.add(path);
  }

  function activate(row: TreeRow): void {
    focusedPath = row.path;
    // A folder's row opens its page, and the folder in the tree so its files are at hand.
    if (row.isFolder) workspace.expanded.add(row.path);
    openPath(row.path);
  }

  async function focusRow(path: string): Promise<void> {
    focusedPath = path;
    await tick();
    tree?.querySelector<HTMLElement>(`[data-path="${CSS.escape(path)}"]`)?.focus();
  }

  function startRename(path: string): void {
    const entry = workspace.entry(path);
    if (!entry) return;
    renaming = path;
    renameDraft = entryName(entry);
  }

  async function commitRename(): Promise<void> {
    const path = renaming;
    if (path === null) return;
    renaming = null;
    const name = renameDraft.trim();
    const entry = workspace.entry(path);
    if (!name || !entry || name === entryName(entry)) return;
    await renameEntry(path, name);
  }

  function onRowKey(event: KeyboardEvent, row: TreeRow): void {
    const index = rows.findIndex((r) => r.path === row.path);
    const step = (delta: number): void => {
      const next = rows[index + delta];
      if (next) void focusRow(next.path);
    };
    if ((event.key === 'F10' && event.shiftKey) || event.key === 'ContextMenu') {
      menu.openAt(event.currentTarget as HTMLElement, fileMenu(row.path, () => startRename(row.path)));
    } else if (event.key === 'ArrowDown') {
      step(1);
    } else if (event.key === 'ArrowUp') {
      step(-1);
    } else if (event.key === 'ArrowRight') {
      if (row.isFolder && !row.expanded) workspace.expanded.add(row.path);
      else if (row.isFolder) step(1);
    } else if (event.key === 'ArrowLeft') {
      if (row.isFolder && row.expanded) workspace.expanded.delete(row.path);
      else if (dirname(row.path)) void focusRow(dirname(row.path));
    } else if (event.key === 'Enter' || event.key === ' ') {
      activate(row);
    } else if (event.key === 'F2') {
      if (session.canWrite) startRename(row.path);
    } else if (event.key === 'Delete') {
      if (session.canWrite) void deleteEntry(row.path);
    } else {
      return;
    }
    event.preventDefault();
  }

  function acceptsDrop(types: readonly string[]): boolean {
    return session.canWrite && (types.includes(DRAG_TYPE) || types.includes('Files'));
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

  /** The files picked with the upload button go to the top of the workspace. */
  function pickFiles(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const files = Array.from(input.files ?? []);
    // Cleared so that picking the same file again still fires a change.
    input.value = '';
    if (files.length > 0) void uploadFiles(files, '');
  }

  function collapseAll(): void {
    workspace.expanded.clear();
  }

  function selectAll(node: HTMLInputElement): void {
    node.focus();
    node.select();
  }
</script>

<div class="files">
  <div class="section-head">
    <span class="tree-label">Files</span>
    <span class="section-actions">
      {#if session.canWrite}
        <button class="icon-btn" aria-label="Upload files" title="Upload files" onclick={() => picker?.click()}>
          <Upload size={14} aria-hidden="true" />
        </button>
        <input bind:this={picker} type="file" multiple hidden onchange={pickFiles} />
        <button class="icon-btn" aria-label="New folder" title="New folder" onclick={() => createFolder('')}>
          <FolderPlus size={14} aria-hidden="true" />
        </button>
      {/if}
      <button class="icon-btn" aria-label="Collapse all" title="Collapse all" onclick={collapseAll}>
        <ChevronsDownUp size={14} aria-hidden="true" />
      </button>
    </span>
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
        class="tree-row"
        class:active={row.path === activePath}
        class:drop={dropDir === folderOf(row) && row.isFolder}
        role="treeitem"
        tabindex={row.path === rovingPath ? 0 : -1}
        aria-level={row.depth + 1}
        aria-selected={row.path === activePath}
        aria-expanded={row.isFolder ? row.expanded : undefined}
        data-path={row.path}
        draggable={renaming === null && session.canWrite}
        style:padding-left="{4 + row.depth * 12}px"
        onclick={() => activate(row)}
        onkeydown={(e) => onRowKey(e, row)}
        oncontextmenu={(e) => {
          e.preventDefault();
          menu.open(e.clientX, e.clientY, fileMenu(row.path, () => startRename(row.path)));
        }}
        ondragstart={(e) => onDragStart(e, row)}
        ondragover={(e) => onDragOver(e, folderOf(row))}
        ondragleave={() => {
          if (dropDir === folderOf(row)) dropDir = null;
        }}
        ondrop={(e) => onDrop(e, folderOf(row))}
      >
        {#if row.isFolder}
          <!-- The arrow opens and closes the folder; the rest of the row opens its page. -->
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <span
            class="chev"
            class:open={row.expanded}
            aria-hidden="true"
            onclick={(e) => {
              e.stopPropagation();
              toggle(row.path);
            }}
          >
            <ChevronRight size={12} />
          </span>
          {#if row.expanded}
            <FolderOpen size={16} aria-hidden="true" />
          {:else}
            <Folder size={16} aria-hidden="true" />
          {/if}
        {:else}
          <span class="chev-space" aria-hidden="true"></span>
          <KindIcon kind={row.kind} size={16} />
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
          <span class="row-actions">
            {#if row.isFolder && session.canWrite}
              <button
                class="row-btn"
                tabindex="-1"
                aria-label="New note in {row.name}"
                title="New note"
                onclick={(e) => {
                  e.stopPropagation();
                  void createNote(row.path);
                }}
              >
                <FilePlus size={14} aria-hidden="true" />
              </button>
            {/if}
            <button
              class="row-btn"
              tabindex="-1"
              aria-label="More actions for {row.name}"
              title="More"
              aria-haspopup="menu"
              onclick={(e) => {
                e.stopPropagation();
                menu.openAt(e.currentTarget, fileMenu(row.path, () => startRename(row.path)));
              }}
            >
              <Ellipsis size={14} aria-hidden="true" />
            </button>
          </span>
        {/if}
      </div>
    {:else}
      <p class="empty muted">{workspace.loaded ? 'This workspace is empty. Create a note to start.' : 'Loading files…'}</p>
    {/each}
  </div>
</div>

<style>
  .files {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 4px;
    height: 30px;
    padding: 0 8px 0 18px;
    flex: none;
  }

  .tree-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-faint);
  }

  .section-actions {
    display: flex;
    gap: 2px;
    flex: none;
    opacity: 0;
    transition: opacity var(--transition);
  }

  .files:hover .section-actions,
  .files:focus-within .section-actions {
    opacity: 1;
  }

  .tree {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 8px 24px;
    outline: none;
  }

  .tree.drop-root {
    background: var(--accent-soft);
  }

  .tree-row {
    display: flex;
    flex-wrap: nowrap;
    align-items: center;
    gap: 6px;
    height: var(--row-h);
    padding-right: 4px;
    border-radius: var(--radius);
    color: var(--text-muted);
    font-size: 14px;
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    user-select: none;
  }

  .tree-row:hover {
    background: var(--bg-hover);
  }

  .tree-row.active {
    background: var(--bg-active);
    color: var(--text);
  }

  .tree-row.drop {
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .tree-row:focus-visible {
    box-shadow: var(--focus-ring);
    outline: none;
  }

  .tree-row :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .chev {
    display: inline-flex;
    width: 20px;
    height: 24px;
    margin-inline: -2px;
    flex: none;
    align-items: center;
    justify-content: center;
    border-radius: 4px;
    transition: transform var(--transition);
    color: var(--icon);
  }

  .chev.open {
    transform: rotate(90deg);
  }

  .chev-space {
    display: inline-block;
    width: 16px;
    flex: none;
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .row-actions {
    display: none;
    align-items: center;
    gap: 2px;
    flex: none;
  }

  .tree-row:hover .row-actions,
  .tree-row:focus-within .row-actions {
    display: flex;
  }

  .row-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--icon);
  }

  .row-btn:hover {
    background: var(--bg-active);
    color: var(--text);
  }

  .rename {
    min-width: 0;
    flex: 1;
    height: 24px;
    padding: 0 6px;
    border: 1px solid var(--accent);
    border-radius: var(--radius-sm);
    background: var(--bg-input);
    color: var(--text);
    font: inherit;
  }

  .empty {
    padding: 8px 10px;
    font-size: 12px;
  }

  /* Without a pointer that hovers, what hover would reveal is always there. */
  @media (hover: none) {
    .section-actions {
      opacity: 1;
    }

    .row-actions {
      display: flex;
    }
  }

  /* A finger needs more than 20 px: the buttons grow, and reach a little past their edge. */
  @media (pointer: coarse) {
    .row-btn {
      position: relative;
      width: 32px;
      height: 32px;
    }

    .row-btn::after {
      content: '';
      position: absolute;
      inset: -6px -2px;
    }

    .rename {
      height: 32px;
      font-size: 16px;
    }
  }

  /* A phone held sideways (see LeftSidebar): the list takes its full height and the panel scrolls. */
  @media (max-height: 540px) {
    :global(.drawer-sheet) .files {
      flex: none;
    }

    :global(.drawer-sheet) .tree {
      flex: none;
      overflow: visible;
    }
  }
</style>
