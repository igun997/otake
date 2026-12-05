<script lang="ts">
  import { copyPath, createFolder, createNote, openDaily, openGraph, reindex, switchVault } from '../actions';
  import { session } from '../stores/session.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { theme } from '../stores/theme.svelte';
  import { ui } from '../stores/ui.svelte';
  import Modal from '../ui/Modal.svelte';
  import { dirname, fuzzyScore } from '../util';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  let query = $state('');
  let index = $state(0);

  type Command = { id: string; label: string; run: () => void };

  /** Folder for "New note": the folder of the open file, else the vault root. */
  function currentFolder(): string {
    const active = tabs.active;
    return active && active.kind !== 'graph' ? dirname(active.path) : '';
  }

  const commands = $derived.by<Command[]>(() => {
    const list: Command[] = [
      { id: 'new-note', label: 'New note', run: () => createNote(currentFolder()) },
      { id: 'new-folder', label: 'New folder', run: () => createFolder(currentFolder()) },
      { id: 'daily', label: 'Open today’s daily note', run: () => void openDaily() },
      { id: 'left', label: 'Toggle left sidebar', run: () => ui.toggleLeft() },
      { id: 'right', label: 'Toggle right sidebar', run: () => ui.toggleRight() },
      { id: 'mode', label: 'Toggle editing and reading', run: () => ui.toggleMode() },
      { id: 'graph', label: 'Open graph view', run: openGraph },
      { id: 'search', label: 'Focus search', run: () => ui.focusSearch() },
      { id: 'settings', label: 'Open settings', run: () => ui.openDialog('settings') },
      { id: 'reindex', label: 'Re-index vault', run: () => void reindex(false) },
      { id: 'reindex-full', label: 'Full re-index', run: () => void reindex(true) },
      { id: 'theme', label: 'Toggle theme', run: () => theme.toggle() },
      { id: 'close-tab', label: 'Close tab', run: () => tabs.closeActive() },
      { id: 'copy-path', label: 'Copy path of the open file', run: () => copyActivePath() },
    ];
    if (session.app && !session.app.vault_locked) {
      list.push({ id: 'switch', label: 'Switch vault', run: () => void switchVault() });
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

<Modal {open} title="Command palette" width="md" align="top" {onclose}>
  <!-- svelte-ignore a11y_autofocus: the palette's query field is the dialog's only control -->
  <input
    class="input palette-input"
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

  <ul id="palette-list" role="listbox" class="list" aria-label="Commands">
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
        {command.label}
      </li>
    {:else}
      <li class="none muted">No command matches.</li>
    {/each}
  </ul>
</Modal>

<style>
  .palette-input {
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
    padding: 6px 8px;
    border-radius: var(--radius);
    cursor: pointer;
  }

  .option.active {
    background: var(--bg-active);
  }

  .none {
    padding: 8px;
  }
</style>
