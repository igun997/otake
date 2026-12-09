<script lang="ts">
  // The files of the workspace on a phone: its top folders as cards, then the loose files.
  // A folder opens its page; from there its own files and folders go deeper.
  import { untrack } from 'svelte';
  import { ChevronRight, Ellipsis, FilePlus, Folder, FolderPlus, Upload } from '@lucide/svelte';
  import { createFolder, createNote, openPath, renameByAsking, uploadFiles } from '../actions';
  import { api, type FolderSummary } from '../api';
  import { menu } from '../stores/menu.svelte';
  import { session } from '../stores/session.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import KindIcon from '../ui/KindIcon.svelte';
  import { entryName, naturalCompare } from '../util';
  import { fileMenu } from './fileMenu';

  const top = $derived(workspace.entries.filter((entry) => !entry.path.includes('/')));
  const folders = $derived(
    top.filter((entry) => entry.kind === 'folder').sort((a, b) => naturalCompare(a.name, b.name)),
  );
  const loose = $derived(top.filter((entry) => entry.kind !== 'folder').sort((a, b) => naturalCompare(a.name, b.name)));

  /** What each folder holds and how it stands, by path. Cards show their name before this arrives. */
  let about = $state.raw(new Map<string, FolderSummary>());
  let seq = 0;

  $effect(() => {
    void workspace.entries;
    untrack(() => {
      const mine = ++seq;
      api
        .folders()
        .then((list) => {
          if (mine === seq) about = new Map(list.map((item) => [item.path, item] as const));
        })
        .catch(() => {
          // The cards keep their names; the folder's page says what went wrong.
        });
    });
  });

  let picker = $state<HTMLInputElement>();

  function pickFiles(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const files = [...(input.files ?? [])];
    input.value = '';
    if (files.length > 0) void uploadFiles(files);
  }

  function holds(summary: FolderSummary): string {
    const { notes, recordings } = summary.counts;
    const parts = [`${notes} ${notes === 1 ? 'note' : 'notes'}`];
    if (recordings > 0) parts.push(`${recordings} ${recordings === 1 ? 'recording' : 'recordings'}`);
    return parts.join(' · ');
  }
</script>

<div class="screen">
  <header class="top">
    <h1>Files</h1>
    {#if session.canWrite}
      <button type="button" class="icon-btn" aria-label="New note" title="New note" onclick={() => createNote('')}>
        <FilePlus size={20} aria-hidden="true" />
      </button>
      <button type="button" class="icon-btn" aria-label="New folder" title="New folder" onclick={() => createFolder('')}>
        <FolderPlus size={20} aria-hidden="true" />
      </button>
      <button type="button" class="icon-btn" aria-label="Upload files" title="Upload files" onclick={() => picker?.click()}>
        <Upload size={20} aria-hidden="true" />
      </button>
      <input bind:this={picker} type="file" multiple hidden onchange={pickFiles} />
    {/if}
  </header>

  <div class="body">
    {#if !workspace.loaded}
      <p class="muted"><span class="spinner"></span> Loading…</p>
    {:else if top.length === 0}
      <div class="card first">
        <p>No files yet.</p>
        <p class="muted">Write a note or upload a file to start.</p>
      </div>
    {/if}

    {#if folders.length > 0}
      <ul class="folders">
        {#each folders as folder (folder.path)}
          {@const summary = about.get(folder.path)}
          <li>
            <button type="button" class="card folder" onclick={() => openPath(folder.path)}>
              <span class="tile"><Folder size={20} aria-hidden="true" /></span>
              <span class="text">
                <span class="name">{folder.name}</span>
                {#if summary}
                  <span class="meta num">{holds(summary)}</span>
                  {#if summary.status}<span class="status">{summary.status}</span>{/if}
                {/if}
              </span>
              <ChevronRight size={18} aria-hidden="true" />
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    {#if loose.length > 0}
      <ul class="card files">
        {#each loose as entry (entry.path)}
          <li>
            <button type="button" class="file" onclick={() => openPath(entry.path)}>
              <span class="file-icon"><KindIcon kind={entry.kind} size={18} /></span>
              <span class="file-name">{entryName(entry)}</span>
            </button>
            <button
              type="button"
              class="icon-btn"
              aria-label="More for {entryName(entry)}"
              title="More"
              aria-haspopup="menu"
              onclick={(event) =>
                menu.openAt(
                  event.currentTarget,
                  fileMenu(entry.path, () => void renameByAsking(entry.path)),
                )}
            >
              <Ellipsis size={18} aria-hidden="true" />
            </button>
          </li>
        {/each}
      </ul>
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
    gap: 4px;
    flex: none;
    min-height: var(--topbar-h);
    padding: env(safe-area-inset-top, 0px) max(8px, env(safe-area-inset-right, 0px)) 0
      max(16px, env(safe-area-inset-left, 0px));
  }

  h1 {
    flex: 1;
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

  .first {
    padding: 20px;
  }

  .folders {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .folder {
    display: flex;
    align-items: center;
    gap: 12px;
    width: 100%;
    min-height: 64px;
    padding: 12px;
    border: 1px solid transparent;
    text-align: start;
    transition:
      background-color var(--transition),
      scale 150ms ease-out;
  }

  .folder:active {
    scale: 0.97;
  }

  .folder > :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .tile {
    display: inline-grid;
    place-items: center;
    width: 40px;
    height: 40px;
    flex: none;
    border-radius: var(--radius-lg);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    min-width: 0;
  }

  .name {
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .meta {
    font-size: 13px;
    color: var(--text-muted);
  }

  .status {
    margin-top: 2px;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: 12px;
    font-weight: 500;
  }

  .files {
    margin: 0;
    padding: 4px;
    list-style: none;
  }

  .files > li {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-right: 4px;
  }

  .file {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 12px;
    min-width: 0;
    min-height: 44px;
    padding: 6px 12px;
    border: 0;
    border-radius: var(--radius-lg);
    background: none;
    text-align: start;
  }

  .file:active {
    background: var(--bg-active);
  }

  .file-icon {
    display: inline-flex;
    flex: none;
    color: var(--icon);
  }

  .file-name {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  @media (prefers-reduced-motion: reduce) {
    .folder:active {
      scale: 1;
    }
  }
</style>
