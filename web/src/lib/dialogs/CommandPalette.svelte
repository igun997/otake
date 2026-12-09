<script lang="ts">
  import { Search } from '@lucide/svelte';
  import { copyPath, createFolder, createNote, openDaily, openGraph, openHome, reindex } from '../actions';
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { theme } from '../stores/theme.svelte';
  import { ui } from '../stores/ui.svelte';
  import Modal from '../ui/Modal.svelte';
  import { dirname, fuzzyScore } from '../util';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  let query = $state('');
  let index = $state(0);

  type Command = { id: string; label: string; shortcut?: string; run: () => void };

  /** Folder for "New note": the open folder's page, the folder of the open file, else the workspace root. */
  function currentFolder(): string {
    const active = tabs.active;
    if (!active || active.kind === 'graph') return '';
    return active.kind === 'folder' ? active.path : dirname(active.path);
  }

  const commands = $derived.by<Command[]>(() => {
    const list: Command[] = [
      ...(session.canWrite
        ? [
            { id: 'new-note', label: 'New note', run: () => createNote(currentFolder()) },
            { id: 'new-folder', label: 'New folder', run: () => createFolder(currentFolder()) },
            { id: 'daily', label: 'Open today’s daily note', run: () => void openDaily() },
          ]
        : []),
      { id: 'home', label: 'Go home', run: openHome },
      ...(session.canWrite
        ? [{ id: 'ask', label: 'Ask the agent', shortcut: 'Ctrl+J', run: () => void agent.focusSeq++ }]
        : []),
      { id: 'agent', label: 'Open the agent', run: () => ui.go('agent') },
      { id: 'left', label: 'Toggle left sidebar', run: () => ui.toggleLeft() },
      { id: 'right', label: 'Toggle details', run: () => ui.toggleRight() },
      { id: 'mode', label: 'Toggle editing and reading', shortcut: 'Ctrl+E', run: () => ui.toggleMode() },
      { id: 'graph', label: 'Open graph view', run: openGraph },
      { id: 'search', label: 'Search the workspace', shortcut: 'Ctrl+K', run: () => ui.focusSearch() },
      { id: 'settings', label: 'Open settings', run: () => ui.openDialog('settings') },
      { id: 'reindex', label: 'Re-index workspace', run: () => void reindex(false) },
      { id: 'reindex-full', label: 'Full re-index', run: () => void reindex(true) },
      { id: 'theme', label: 'Toggle theme', run: () => theme.toggle() },
      { id: 'close-tab', label: 'Close tab', shortcut: 'Ctrl+W', run: () => tabs.closeActive() },
      { id: 'copy-path', label: 'Copy path of the open file', run: () => copyActivePath() },
    ];
    list.push({ id: 'switch', label: 'Switch workspace', run: () => ui.openDialog('workspaces') });
    list.push({ id: 'new-workspace', label: 'New workspace', run: () => ui.openDialog('new-workspace') });
    if (session.mode === 'desktop') {
      list.push({ id: 'open-folder', label: 'Open folder as workspace', run: () => ui.openDialog('open-folder') });
      list.push({ id: 'clone', label: 'Clone workspace from a server', run: () => ui.openDialog('clone') });
    }
    return list;
  });

  function copyActivePath(): void {
    const active = tabs.active;
    if (active && active.kind !== 'graph') void copyPath(active.path);
  }

  const matches = $derived(
    commands
      .map((c) => ({ command: c, score: fuzzyScore(query.trim(), c.label) }))
      .filter((m) => m.score >= 0)
      .sort((a, b) => b.score - a.score)
      .map((m) => m.command),
  );

  $effect(() => {
    if (open) {
      query = '';
      index = 0;
    }
  });

  function choose(i: number): void {
    const command = matches[i];
    if (!command) return;
    onclose();
    command.run();
  }

  function onKey(event: KeyboardEvent): void {
    const count = matches.length;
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

<Modal {open} title="Command palette" width="search" align="top" closable={false} bare {onclose}>
  <div class="search">
    <div class="head">
      <Search size={18} aria-hidden="true" />
      <!-- svelte-ignore a11y_autofocus: the palette's query field is the dialog's only control -->
      <input
        class="query"
        role="combobox"
        aria-expanded="true"
        aria-controls="palette-list"
        aria-autocomplete="list"
        aria-activedescendant={matches.length > 0 ? `palette-opt-${index}` : undefined}
        aria-label="Search commands"
        placeholder="Type a command…"
        autocomplete="off"
        autofocus
        bind:value={query}
        oninput={() => (index = 0)}
        onkeydown={onKey}
      />
    </div>

    <ul id="palette-list" role="listbox" class="results" aria-label="Commands">
      {#each matches as command, i (command.id)}
        <!-- svelte-ignore a11y_click_events_have_key_events: keyboard selection runs from the combobox input -->
        <li
          id="palette-opt-{i}"
          role="option"
          aria-selected={i === index}
          class="option"
          class:active={i === index}
          onclick={() => choose(i)}
          onmouseenter={() => (index = i)}
        >
          <span class="label">{command.label}</span>
          {#if command.shortcut}<span class="shortcut">{command.shortcut}</span>{/if}
        </li>
      {:else}
        <li class="none">No command matches.</li>
      {/each}
    </ul>

    <div class="hints" aria-hidden="true">
      <span>↑↓ Select</span>
      <span>↵ Run</span>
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

  .label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .shortcut {
    margin-left: auto;
    flex: none;
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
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

  /* A touch screen: the close button of the palette sits over the query's row, so the query stops short
     of it; rows are a finger high; and the keys it names are not pressed there. */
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
