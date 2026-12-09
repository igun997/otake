<script lang="ts">
  // A folder's page: what it is about (from the folder's own note), what it holds, what
  // changed in it, its files, and its part of the graph.
  import { untrack } from 'svelte';
  import { ChevronRight, Ellipsis, Folder } from '@lucide/svelte';
  import { openPath, renameByAsking } from '../actions';
  import { api, type FolderPage } from '../api';
  import { agent } from '../stores/agent.svelte';
  import { menu } from '../stores/menu.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import ActivityList from '../ui/ActivityList.svelte';
  import KindIcon from '../ui/KindIcon.svelte';
  import { basename, dirname, entryName, errorMessage, naturalCompare } from '../util';
  import { fileMenu } from './fileMenu';
  import GraphView from './GraphView.svelte';
  import ViewHeader from './ViewHeader.svelte';

  let { path }: { path: string } = $props();

  type TabId = 'overview' | 'files' | 'graph';
  const TABS: { id: TabId; label: string }[] = [
    { id: 'overview', label: 'Overview' },
    { id: 'files', label: 'Files' },
    { id: 'graph', label: 'Graph' },
  ];
  let tab = $state<TabId>('overview');
  let page = $state.raw<FolderPage | null>(null);
  let error = $state('');
  let seq = 0;

  async function load(): Promise<void> {
    const mine = ++seq;
    try {
      const answer = await api.folder(path);
      if (mine !== seq) return;
      page = answer;
      error = '';
    } catch (err) {
      if (mine === seq) error = errorMessage(err);
    }
  }

  // Loaded when the page opens, and again when files come, go or change.
  $effect(() => {
    void path;
    void workspace.entries;
    untrack(() => void load());
  });

  /** What lies directly in the folder: folders first, then files, by name. */
  const entries = $derived(
    workspace.entries
      .filter((entry) => dirname(entry.path) === path)
      .sort((a, b) => Number(b.kind === 'folder') - Number(a.kind === 'folder') || naturalCompare(a.name, b.name)),
  );

  const counts = $derived(
    page
      ? [
          { label: 'Notes', value: page.counts.notes },
          { label: 'Recordings', value: page.counts.recordings },
          { label: 'Minutes', value: page.counts.minutes },
        ]
      : [],
  );

  /** The arrow keys move between the tabs, as in any tab list. */
  function onTabKey(event: KeyboardEvent): void {
    const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const at = TABS.findIndex((item) => item.id === tab);
    const next = TABS[(at + step + TABS.length) % TABS.length];
    if (!next) return;
    tab = next.id;
    document.getElementById(`folder-tab-${next.id}`)?.focus();
  }

  function ask(): void {
    agent.ask(path);
  }
</script>

<ViewHeader />

<div class="folder">
  <header class="head">
    <span class="tile"><Folder size={22} aria-hidden="true" /></span>
    <div class="head-text">
      <h1>{basename(path)}</h1>
      {#if page?.status}<span class="status">{page.status}</span>{/if}
    </div>
  </header>

  <div class="tabs" role="tablist" aria-label="Parts of this folder" tabindex="-1" onkeydown={onTabKey}>
    {#each TABS as item (item.id)}
      <button
        type="button"
        role="tab"
        id="folder-tab-{item.id}"
        aria-selected={tab === item.id}
        tabindex={tab === item.id ? 0 : -1}
        onclick={() => (tab = item.id)}
      >
        {item.label}
      </button>
    {/each}
  </div>

  <div class="panel" class:graph={tab === 'graph'} role="tabpanel" aria-labelledby="folder-tab-{tab}">
    {#if tab === 'overview'}
      <div class="stack">
        {#if error !== '' && !page}
          <div class="notice notice-error" role="alert">
            <span>{error}</span>
            <button type="button" class="btn btn-sm" onclick={load}>Try again</button>
          </div>
        {/if}
        {#if page?.summary}
          <div class="card summary">
            <p>{page.summary}</p>
            {#if page.note}
              {@const note = page.note}
              <button type="button" class="link" onclick={() => openPath(note)}>Open the note</button>
            {/if}
          </div>
        {/if}
        {#if page}
          <dl class="counts">
            {#each counts as count (count.label)}
              <div class="card count">
                <dt>{count.label}</dt>
                <dd class="num">{count.value}</dd>
              </div>
            {/each}
          </dl>
          {#if page.recent.length > 0}
            <section aria-labelledby="folder-recent">
              <h2 id="folder-recent">Recent activity</h2>
              <div class="card"><ActivityList items={page.recent} /></div>
            </section>
          {/if}
        {/if}
        {#if session.canWrite}
          <button type="button" class="btn ask" onclick={ask}>Ask about this folder</button>
        {/if}
      </div>
    {:else if tab === 'files'}
      {#if entries.length === 0}
        <p class="muted empty">This folder is empty.</p>
      {:else}
        <ul class="card files">
          {#each entries as entry (entry.path)}
            <li>
              <button type="button" class="file" onclick={() => openPath(entry.path)}>
                <span class="file-icon"><KindIcon kind={entry.kind} size={18} /></span>
                <span class="file-name">{entryName(entry)}</span>
                {#if entry.kind === 'folder'}<ChevronRight size={16} aria-hidden="true" />{/if}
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
    {:else}
      <GraphView within={path} />
    {/if}
  </div>
</div>

<style>
  .folder {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
    background: var(--bg-page);
    container: folder / inline-size;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 14px;
    width: 100%;
    max-width: 760px;
    margin: 0 auto;
    padding: 20px 24px 12px;
  }

  .tile {
    display: inline-grid;
    place-items: center;
    width: 44px;
    height: 44px;
    flex: none;
    border-radius: var(--radius-lg);
    background: var(--accent-soft);
    color: var(--accent-text);
  }

  .head-text {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    min-width: 0;
  }

  h1 {
    font-size: 22px;
    letter-spacing: -0.01em;
    overflow-wrap: anywhere;
  }

  .status {
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-text);
    font-size: 12px;
    font-weight: 500;
  }

  .tabs {
    display: flex;
    gap: 4px;
    width: 100%;
    max-width: 760px;
    margin: 0 auto;
    padding: 0 20px;
    border-bottom: 1px solid var(--border);
  }

  [role='tab'] {
    position: relative;
    min-height: 44px;
    padding: 0 12px;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--text-muted);
    font-weight: 500;
  }

  [role='tab']:hover {
    color: var(--text);
  }

  /* The open tab is told by colour and by a rule under it, never by a heavier weight. */
  [role='tab'][aria-selected='true'] {
    color: var(--accent-text);
  }

  [role='tab'][aria-selected='true']::after {
    content: '';
    position: absolute;
    inset: auto 12px -1px;
    border-bottom: 2px solid currentColor;
  }

  .panel {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 16px 24px 32px;
  }

  .panel.graph {
    position: relative;
    display: flex;
    padding: 0;
    overflow: hidden;
  }

  .stack,
  .files,
  .empty {
    max-width: 712px;
    margin: 0 auto;
  }

  .stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .summary {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding: 16px;
  }

  .summary p {
    max-width: 65ch;
    text-wrap: pretty;
  }

  .link {
    min-height: var(--target-size);
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--accent-text);
    font-weight: 600;
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .counts {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
    margin: 0;
  }

  .count {
    display: flex;
    flex-direction: column-reverse;
    justify-content: flex-end;
    gap: 2px;
    padding: 12px 14px;
  }

  .count dt {
    font-size: 13px;
    color: var(--text-muted);
  }

  .count dd {
    margin: 0;
    font-size: 22px;
    font-weight: 600;
    line-height: 1.2;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  h2 {
    padding: 8px 4px 0;
    font-size: 15px;
  }

  .ask {
    align-self: flex-start;
  }

  .files {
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
    transition: background-color var(--transition);
  }

  .file:hover {
    background: var(--bg-hover);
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

  .file > :global(svg) {
    flex: none;
    color: var(--icon);
  }

  @container folder (max-width: 560px) {
    .head {
      padding: 12px 16px 8px;
    }

    .tabs {
      padding: 0 8px;
    }

    .panel {
      padding: 12px 16px 24px;
    }
  }
</style>
