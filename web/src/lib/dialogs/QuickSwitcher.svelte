<script lang="ts">
  import { createNoteAt, openPath } from '../actions';
  import KindIcon from '../ui/KindIcon.svelte';
  import Modal from '../ui/Modal.svelte';
  import { vault } from '../stores/vault.svelte';
  import { fuzzyScore, noteTitle, stripMd } from '../util';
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
    const files = vault.entries.filter((e) => e.kind !== 'folder');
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
    return [{ kind: 'create', key: `create:${path}`, path, label: q }];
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

<Modal {open} title="Quick switcher" width="md" align="top" {onclose}>
  <!-- svelte-ignore a11y_autofocus: the switcher's query field is the dialog's only control -->
  <input
    class="input switcher-input"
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

  <ul id="switcher-list" role="listbox" class="list" aria-label="Matching files">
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
          <KindIcon kind={item.fileKind} size={14} />
          <span class="label">{item.label}</span>
          {#if item.fileKind === 'note'}
            <span class="detail">{item.path}</span>
          {/if}
        {/if}
      </li>
    {:else}
      <li class="none muted">Type to search files.</li>
    {/each}
  </ul>
</Modal>

<style>
  .switcher-input {
    width: 100%;
    height: 32px;
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 52vh;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .option {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    padding: 6px 8px;
    border-radius: var(--radius);
    cursor: pointer;
  }

  .option.active {
    background: var(--bg-active);
  }

  .option :global(svg) {
    flex: none;
    color: var(--text-muted);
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
    color: var(--text-faint);
  }

  .none {
    padding: 8px;
  }
</style>
