<script lang="ts">
  // Changes to files, newest first: what it is, who did what, and when. A row opens the file
  // when it is still there.
  import { openPath } from '../actions';
  import type { Revision } from '../api';
  import { workspace } from '../stores/workspace.svelte';
  import { basename, noteTitle, relativeTime } from '../util';
  import KindIcon from './KindIcon.svelte';

  let { items }: { items: Revision[] } = $props();

  const DID: Record<Revision['action'], string> = {
    created: 'Created',
    edited: 'Edited',
    deleted: 'Deleted',
    moved: 'Moved',
    restored: 'Restored',
  };

  function title(path: string): string {
    return path.toLowerCase().endsWith('.md') ? noteTitle(path) : basename(path);
  }
</script>

<ul class="activity">
  {#each items as item (item.id)}
    {@const entry = workspace.entry(item.path)}
    <li>
      {#snippet body()}
        <span class="icon"><KindIcon kind={entry?.kind ?? 'other'} size={18} /></span>
        <span class="text">
          <span class="name">{title(item.path)}</span>
          <span class="meta">
            {DID[item.action]}{item.by ? ` by ${item.by.name}` : ''} · {relativeTime(item.time)}
          </span>
        </span>
      {/snippet}
      {#if entry}
        <button type="button" class="row" onclick={() => openPath(item.path)}>{@render body()}</button>
      {:else}
        <div class="row gone">{@render body()}</div>
      {/if}
    </li>
  {/each}
</ul>

<style>
  .activity {
    margin: 0;
    padding: 4px;
    list-style: none;
  }

  .row {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    width: 100%;
    min-height: 52px;
    padding: 8px 12px;
    border: 0;
    border-radius: var(--radius-lg);
    background: none;
    text-align: start;
    transition: background-color var(--transition);
  }

  button.row:hover {
    background: var(--bg-hover);
  }

  button.row:active {
    background: var(--bg-active);
  }

  .gone .name {
    color: var(--text-muted);
  }

  .icon {
    display: inline-flex;
    flex: none;
    padding-top: 2px;
    color: var(--icon);
  }

  .text {
    display: flex;
    flex-direction: column;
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
</style>
