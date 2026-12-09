<script lang="ts">
  import { ArrowLeft, GitCompare, RotateCcw } from '@lucide/svelte';
  import { revisions } from '../api';
  import { docs } from '../stores/docs.svelte';
  import { history, type Viewing } from '../stores/history.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { formatTime, relativeTime } from '../util';

  // The bar over an older version of the note. The version itself is shown below it.
  let { viewing }: { viewing: Viewing } = $props();

  const who = $derived(viewing.revision.by?.name ?? 'Outside Otake');
  // A workspace that says its caller only reads hides the restore. One that does not say is writable.
  const canRestore = $derived(session.current?.access !== 'read');

  let restoring = $state(false);
  let whoEl = $state<HTMLElement>();

  // The bar is what a screen reader should read first when a version opens.
  $effect(() => {
    whoEl?.focus({ preventScroll: true });
  });

  async function restore(): Promise<void> {
    // Closing the viewer clears `viewing`, so what the toast needs is read first.
    const { path, revision } = viewing;
    restoring = true;
    try {
      // Unsaved edits go to disk first, so they stay in the history next to the restored text.
      await docs.get(path)?.flush();
      const restored = await revisions.restore(revision.id);
      history.onChanged(path);
      docs.onDiskChange(path, restored.mtime);
      history.close();
      toasts.show(`Restored the version of ${formatTime(revision.time)}.`, 'ok');
    } catch (err) {
      toasts.error(err);
    } finally {
      restoring = false;
    }
  }
</script>

<div class="bar" role="region" aria-label="Older version of this note">
  <p class="who" tabindex="-1" bind:this={whoEl}>
    <strong>{who}</strong>,
    <time datetime={new Date(viewing.revision.time).toISOString()} title={formatTime(viewing.revision.time)}>
      {relativeTime(viewing.revision.time)}
    </time>
  </p>
  <div class="actions">
    <button
      type="button"
      class="btn btn-sm"
      aria-pressed={history.showChanges}
      onclick={() => (history.showChanges = !history.showChanges)}
    >
      <GitCompare size={14} aria-hidden="true" /> Show changes
    </button>
    {#if canRestore}
      <button type="button" class="btn btn-sm btn-primary" disabled={restoring} aria-busy={restoring} onclick={() => void restore()}>
        {#if restoring}<span class="spinner"></span>{:else}<RotateCcw size={14} aria-hidden="true" />{/if}
        Restore this version
      </button>
    {/if}
    <button type="button" class="btn btn-sm btn-ghost" onclick={() => history.close()}>
      <ArrowLeft size={14} aria-hidden="true" /> Back to the note
    </button>
  </div>
</div>

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
    padding: 8px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-sidebar);
    flex: none;
  }

  .who {
    flex: 1 1 200px;
    min-width: 0;
    margin: 0;
    font-size: 14px;
    overflow-wrap: anywhere;
  }

  time {
    color: var(--text-muted);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .actions .btn[aria-pressed='true'] {
    background: var(--bg-active);
  }

  /* A finger: the buttons are as tall as the other touch buttons (the small size is 36 px). */
  @media (pointer: coarse) {
    .actions .btn {
      height: var(--target-size);
    }

    .actions {
      gap: 8px;
    }
  }
</style>
