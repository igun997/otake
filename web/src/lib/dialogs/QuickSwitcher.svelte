<script lang="ts">
  import { Search } from '@lucide/svelte';
  import { createNoteAt, openPath } from '../actions';
  import KindIcon from '../ui/KindIcon.svelte';
  import Modal from '../ui/Modal.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { session } from '../stores/session.svelte';
  import { fuzzyScore, noteTitle } from '../util';
  import type { Kind } from '../api';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  let query = $state('');
  let index = $state(0);

  type Item =
    | { kind: 'file'; key: string; path: string; fileKind: Kind; label: string }
    | { kind: 'create'; key: string; path: string; label: string };

  const MAX = 50;

  const items = $derived.by<Item[]>(() => {
    const q = query.trim();
    const files = workspace.entries.filter((e) => e.kind !== 'folder');
    const toItem = (path: string, fileKind: Kind): Item => ({
      kind: 'file',
      key: path,
      path,
      fileKind,
      label: fileKind === 'note' ? noteTitle(path) : path,
    });
    if (!q) return files.slice(0, MAX).map((e) => toItem(e.path, e.kind));

    const ranked = files
      .map((e) => ({ entry: e, score: Math.max(fuzzyScore(q, e.path), fuzzyScore(q, e.name) * 1.2) }))
      .filter((r) => r.score >= 0)
      .sort((a, b) => b.score - a.score)
      .slice(0, MAX);
    if (ranked.length > 0) return ranked.map((r) => toItem(r.entry.path, r.entry.kind));

    const path = q.toLowerCase().endsWith('.md') ? q : `${q}.md`;
    return session.canWrite ? [{ kind: 'create', key: `create:${path}`, path, label: q }] : [];
  });

  // Each opening starts with an empty query.
  $effect(() => {
    if (open) {
      query = '';
      index = 0;
    }
  });

  function choose(i: number): void {
    const item = items[i];
    if (!item) return;
    onclose();
    if (item.kind === 'create') void createNoteAt(item.path, false);
    else openPath(item.path);
  }

  function onKey(event: KeyboardEvent): void {
    const count = items.length;
    if (event.key === 'ArrowDown' && count > 0) {
      event.preventDefault();
      index = (index + 1) % count;
    } else if (event.key === 'ArrowUp' && count > 0) {
      event.preventDefault();
      index = (index - 1 + count) % count;
    } else if (event.key === 'Enter') {
      event.preventDefault();
      choose(index);
    }
  }
</script>

<Modal {open} title="Quick switcher" width="search" align="top" closable={false} bare {onclose}>
  <div class="search">
    <div class="head">
      <Search size={18} aria-hidden="true" />
      <!-- svelte-ignore a11y_autofocus: the switcher's query field is the dialog's only control -->
      <input
        class="query"
        role="combobox"
        aria-expanded="true"
        aria-controls="switcher-list"
        aria-autocomplete="list"
        aria-activedescendant={items.length > 0 ? `switcher-opt-${index}` : undefined}
        aria-label="Find a file by name"
        placeholder="Find a file by name…"
        autocomplete="off"
        autofocus
        bind:value={query}
        oninput={() => (index = 0)}
        onkeydown={onKey}
      />
    </div>

    <ul id="switcher-list" role="listbox" class="results" aria-label="Matching files">
      {#each items as item, i (item.key)}
        <!-- svelte-ignore a11y_click_events_have_key_events: keyboard selection runs from the combobox input -->
        <li
          id="switcher-opt-{i}"
          role="option"
          aria-selected={i === index}
          class="option"
          class:active={i === index}
          onclick={() => choose(i)}
          onmouseenter={() => (index = i)}
        >
          {#if item.kind === 'create'}
            <span class="create">Create note “{item.label}”</span>
            <span class="detail">{item.path}</span>
          {:else}
            <KindIcon kind={item.fileKind} size={16} />
            <span class="label">{item.label}</span>
            {#if item.fileKind === 'note'}
              <span class="detail">{item.path}</span>
            {/if}
          {/if}
        </li>
      {:else}
        <li class="none">Type to search files.</li>
      {/each}
    </ul>

    <div class="hints" aria-hidden="true">
      <span>↑↓ Select</span>
      <span>↵ Open</span>
      <span>Esc Close</span>
    </div>
  </div>
</Modal>

<style>
  .search {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 48px;
    padding: 0 16px;
    border-bottom: 1px solid var(--border);
  }

  .head > :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .query {
    flex: 1 1 auto;
    min-width: 0;
    height: 100%;
    border: 0;
    background: transparent;
    font-size: 16px;
    color: var(--text);
  }

  .query:focus-visible {
    box-shadow: none;
  }

  .query::placeholder {
    color: var(--text-faint);
  }

  .results {
    display: flex;
    flex-direction: column;
    gap: 1px;
    max-height: min(52dvh, 420px);
    margin: 0;
    padding: 4px;
    list-style: none;
    overflow: auto;
  }

  .option {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 36px;
    min-width: 0;
    padding: 4px 8px;
    border-radius: var(--radius);
    cursor: pointer;
    font-size: 14px;
  }

  .option.active {
    background: var(--bg-hover);
  }

  .option :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .label,
  .create {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .detail {
    margin-left: auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--text-muted);
  }

  .none {
    padding: 8px;
    font-size: 14px;
    color: var(--text-muted);
  }

  .hints {
    display: flex;
    align-items: center;
    gap: 16px;
    height: 32px;
    padding: 0 16px;
    border-top: 1px solid var(--border);
    font-size: 12px;
    color: var(--text-muted);
    white-space: nowrap;
  }

  /* A touch screen: the close button sits over the query's row, so the query stops short of it; rows
     are a finger high; and the keys the hints name are not pressed there. */
  @media (pointer: coarse) {
    .head {
      padding-right: 56px;
    }

    .option {
      min-height: var(--target-size);
    }

    .hints {
      display: none;
    }
  }
</style>
