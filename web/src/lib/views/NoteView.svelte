<script lang="ts">
  import { Eye, PenLine } from '@lucide/svelte';
  import { renameEntry } from '../actions';
  import { ApiError } from '../api';
  import { docs, type NoteDoc } from '../stores/docs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { errorMessage, noteTitle } from '../util';
  import NoteEditor from './NoteEditor.svelte';
  import NoteReader from './NoteReader.svelte';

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

  const status = $derived(
    !doc ? '' : doc.saving ? 'Saving…' : doc.dirty ? 'Unsaved changes' : 'Saved',
  );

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
  <header class="note-head">
    {#if renaming}
      <input
        class="title-input"
        aria-label="Note name"
        bind:value={titleDraft}
        use:selectAll
        onkeydown={onTitleKey}
        onblur={() => void commitRename()}
      />
    {:else}
      <button class="title" title="Rename" onclick={startRename}>{noteTitle(path)}</button>
    {/if}

    <div class="head-actions">
      <span class="status" aria-live="polite">{status}</span>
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
    </div>
  </header>

  {#if doc}
    {@const current = doc}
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

    <div class="body">
      {#if ui.mode === 'edit'}
        <NoteEditor doc={current} />
      {:else}
        <NoteReader doc={current} />
      {/if}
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

  .note-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 16px;
    min-height: 44px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .title {
    min-width: 0;
    padding: 2px 6px;
    margin-left: -6px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    font-size: 16px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .title:hover {
    background: var(--bg-hover);
  }

  .title-input {
    min-width: 0;
    flex: 1;
    max-width: 420px;
    height: 30px;
    padding: 0 8px;
    border: 1px solid var(--accent);
    border-radius: var(--radius);
    background: var(--bg-input);
    font-size: 15px;
    font-weight: 600;
  }

  .head-actions {
    display: flex;
    align-items: center;
    gap: 12px;
    flex: none;
  }

  .status {
    font-size: 12px;
    color: var(--text-faint);
  }

  .mode-toggle {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    border-radius: var(--radius);
    background: var(--bg-sidebar);
  }

  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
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
</style>
