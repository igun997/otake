<script lang="ts">
  import { Eye, PenLine } from '@lucide/svelte';
  import { renameEntry } from '../actions';
  import { ApiError } from '../api';
  import { diffLines } from '../diff';
  import { docs, type NoteDoc } from '../stores/docs.svelte';
  import { history } from '../stores/history.svelte';
  import { meta } from '../stores/meta.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { errorMessage, formatTime, noteTitle, relativeTime } from '../util';
  import LineDiff from './LineDiff.svelte';
  import NoteEditor from './NoteEditor.svelte';
  import NoteReader from './NoteReader.svelte';
  import RevisionBar from './RevisionBar.svelte';
  import ViewHeader from './ViewHeader.svelte';

  let { path }: { path: string } = $props();

  let doc = $state<NoteDoc | null>(null);
  let error = $state('');
  let renaming = $state(false);
  let titleDraft = $state('');

  // Loads the note and holds a reference to it while this view is mounted.
  $effect(() => {
    const current = path;
    let held: NoteDoc | null = null;
    let cancelled = false;
    doc = null;
    error = '';
    docs.open(current).then(
      (opened) => {
        if (cancelled) {
          void docs.release(current);
          return;
        }
        held = opened;
        doc = opened;
      },
      (err: unknown) => {
        if (cancelled) return;
        error = err instanceof ApiError && err.status === 404 ? 'This note no longer exists.' : errorMessage(err);
      },
    );
    return () => {
      cancelled = true;
      if (held) void docs.release(current);
    };
  });

  // A note created from the tree or the ribbon opens with its title in rename mode.
  $effect(() => {
    if (doc && ui.pendingRename === path) {
      ui.pendingRename = null;
      startRename();
    }
  });

  // Leaving the note (its tab closes, or another one opens) closes its revision viewer.
  $effect(() => {
    const current = path;
    return () => history.leave(current);
  });

  // A saved note says nothing: only work in flight and work not yet kept are worth a word.
  const status = $derived(!doc ? '' : doc.saving ? 'Saving…' : doc.dirty ? 'Unsaved changes' : '');

  // The saved version on screen, when its viewer is open for this note.
  const viewing = $derived(history.viewing?.path === path ? history.viewing : null);
  // What differs between that version and the current note, when the viewer marks it.
  const diff = $derived(viewing && doc && history.showChanges ? diffLines(viewing.content, doc.text) : null);
  // The latest change to the note, from its meta.
  const edited = $derived(meta.path === path ? (meta.data?.edited ?? null) : null);

  function startRename(): void {
    titleDraft = noteTitle(path);
    renaming = true;
  }

  /** Applies the title draft. With `toBody`, the cursor moves into the body once the rename is done. */
  async function commitRename(toBody = false): Promise<void> {
    if (!renaming) return;
    renaming = false;
    if (titleDraft.trim() !== noteTitle(path)) await renameEntry(path, titleDraft);
    if (toBody && ui.mode === 'edit') ui.editorFocusPath = path;
  }

  function cancelRename(): void {
    renaming = false;
  }

  function onTitleKey(event: KeyboardEvent): void {
    if (event.key === 'Enter') {
      event.preventDefault();
      void commitRename(true);
    } else if (event.key === 'Escape') {
      event.preventDefault();
      cancelRename();
      if (ui.mode === 'edit') ui.editorFocusPath = path;
    }
  }

  function selectAll(node: HTMLInputElement): void {
    node.focus();
    node.select();
  }
</script>

<div class="note">
  <ViewHeader>
    {#snippet title()}{/snippet}

    {#snippet actions()}
      <div class="head-actions">
        {#if edited}
          <span class="edited" title={formatTime(edited.time)}>
            Edited by {edited.by?.name ?? 'Outside Otake'}, {relativeTime(edited.time)}
          </span>
        {/if}
        <span class="status" aria-live="polite">{status}</span>
        {#if session.canWrite}
          <div class="mode-toggle" role="group" aria-label="View mode">
            <button
              class="icon-btn"
              aria-pressed={ui.mode === 'edit'}
              aria-label="Editing"
              title="Editing (Ctrl+E)"
              onclick={() => ui.setMode('edit')}
            >
              <PenLine size={15} aria-hidden="true" />
            </button>
            <button
              class="icon-btn"
              aria-pressed={ui.mode === 'read'}
              aria-label="Reading"
              title="Reading (Ctrl+E)"
              onclick={() => ui.setMode('read')}
            >
              <Eye size={15} aria-hidden="true" />
            </button>
          </div>
        {/if}
      </div>
    {/snippet}
  </ViewHeader>

  {#if doc}
    {@const current = doc}
    {#if viewing}
      <RevisionBar {viewing} />
    {/if}
    {#if current.missing}
      <div class="banner banner-error" role="alert">
        This note was deleted on disk. Your edits cannot be saved.
      </div>
    {:else if current.conflict}
      <div class="banner" role="alert">
        <span>This note changed on disk, so your version was not saved.</span>
        <button class="btn" onclick={() => void current.reload()}>Reload from disk</button>
        <button class="btn btn-danger" onclick={() => void current.overwrite()}>Overwrite with my version</button>
      </div>
    {:else if current.external !== null}
      <div class="banner" role="alert">
        <span>This note changed on disk while you have unsaved edits.</span>
        <button class="btn" onclick={() => void current.reload()}>Reload from disk</button>
        <button class="btn" onclick={() => current.keepMine()}>Keep my version</button>
      </div>
    {/if}

    <div class="note-scroll">
      <div class="page">
        <h1 class="page-title">
          {#if viewing}
            {noteTitle(path)}
          {:else if renaming}
            <input
              class="title-input"
              aria-label="Note name"
              bind:value={titleDraft}
              use:selectAll
              onkeydown={onTitleKey}
              onblur={() => void commitRename()}
            />
          {:else}
            {#if session.canWrite}
              <button class="title" title="Rename" onclick={startRename}>{noteTitle(path)}</button>
            {:else}
              <span class="title">{noteTitle(path)}</span>
            {/if}
          {/if}
        </h1>

        {#if viewing && diff}
          <LineDiff lines={diff} />
        {:else if viewing}
          <NoteReader doc={{ path, text: viewing.content }} />
        {:else if ui.mode === 'edit' && session.canWrite}
          <NoteEditor doc={current} />
        {:else}
          <NoteReader doc={current} />
        {/if}
      </div>
    </div>
  {:else if error}
    <p class="center danger-text" role="alert">{error}</p>
  {:else}
    <p class="center muted"><span class="spinner"></span> Loading…</p>
  {/if}
</div>

<style>
  .note {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  /* The page scrolls as one: title, properties and note text. */
  .note-scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    container-type: inline-size;
  }

  .page {
    max-width: calc(var(--page-w) + 2 * var(--page-pad));
    margin: 0 auto;
    padding: 80px var(--page-pad) 30dvh;
  }

  @container (max-width: 900px) {
    .page {
      padding-inline: 24px;
    }
  }

  .page-title {
    margin: 0 0 16px;
    font-size: 40px;
    font-weight: 700;
    line-height: 1.2;
    overflow-wrap: anywhere;
  }

  /* A phone: less space above the title, and a smaller title so a long name wraps less. */
  @container (max-width: 480px) {
    .page {
      padding-top: 32px;
    }

    .page-title {
      font-size: 30px;
    }
  }

  /* A phone turned sideways is short: the page keeps less space above the title. */
  @media (pointer: coarse) and (max-height: 540px) {
    .page {
      padding-top: 32px;
    }
  }

  .title {
    display: inline-block;
    max-width: calc(100% + 12px);
    margin: 0 -6px;
    padding: 0 6px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text);
    font: inherit;
    text-align: left;
    overflow-wrap: anywhere;
  }

  .title:hover {
    background: var(--bg-hover);
  }

  .title-input {
    display: block;
    width: 100%;
    padding: 0;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--text);
    font: inherit;
    box-shadow: none;
  }

  .title-input:focus-visible {
    box-shadow: none;
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
  }

  .edited {
    min-width: 0;
    max-width: 280px;
    overflow: hidden;
    font-size: 12px;
    color: var(--text-faint);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @container (max-width: 720px) {
    .edited {
      display: none;
    }
  }

  .status {
    font-size: 12px;
    color: var(--text-faint);
  }

  .mode-toggle {
    display: inline-flex;
    gap: 2px;
  }

  .banner {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--warn);
    background: var(--bg-sidebar);
    flex: none;
  }

  .banner-error {
    border-bottom-color: var(--danger);
  }

  .banner > span {
    flex: 1;
    min-width: 200px;
  }

  .center {
    padding: 24px;
    text-align: center;
  }

  /* A finger: the title is a rename button; its hit area reaches 4 px past the text, to 44 px tall,
     without moving the title. */
  @media (pointer: coarse) {
    .title {
      position: relative;
    }

    .title::after {
      content: '';
      position: absolute;
      inset: -4px 0;
    }
  }
</style>
