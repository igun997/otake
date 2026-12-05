<script lang="ts">
  import { untrack } from 'svelte';
  import { createNote, openGraph } from '../actions';
  import QuickSwitcher from '../dialogs/QuickSwitcher.svelte';
  import CommandPalette from '../dialogs/CommandPalette.svelte';
  import SettingsDialog from '../dialogs/SettingsDialog.svelte';
  import LeftSidebar from '../panels/LeftSidebar.svelte';
  import RightSidebar from '../panels/RightSidebar.svelte';
  import Ribbon from '../panels/Ribbon.svelte';
  import StatusBar from '../panels/StatusBar.svelte';
  import { meta } from '../stores/meta.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { isMedia } from '../util';
  import GraphView from './GraphView.svelte';
  import MediaView from './MediaView.svelte';
  import NoteView from './NoteView.svelte';
  import OtherView from './OtherView.svelte';
  import TabBar from './TabBar.svelte';

  const active = $derived(tabs.active);
  const activeFile = $derived(active && active.kind !== 'graph' ? active.path : null);

  // The right sidebar and the media panel show the active file's meta.
  $effect(() => {
    const path = activeFile;
    untrack(() => void meta.show(path));
  });

  function onKey(event: KeyboardEvent): void {
    if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
    const key = event.key.toLowerCase();
    if (key === 'o' && !event.shiftKey) ui.openDialog('quick');
    else if (key === 'p' && !event.shiftKey) ui.openDialog('palette');
    else if (key === 'e' && !event.shiftKey) ui.toggleMode();
    else if (key === 'w' && !event.shiftKey) tabs.closeActive();
    else return;
    event.preventDefault();
  }

  function closeDialog(): void {
    ui.closeDialog();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="workspace">
  <div class="columns">
    <Ribbon />
    {#if ui.leftOpen}
      <LeftSidebar />
    {/if}

    <section class="center" aria-label="Editor">
      <TabBar />
      <div class="view">
        {#if active}
          {#key active.key}
            {#if active.kind === 'graph'}
              <GraphView />
            {:else if active.kind === 'note'}
              <NoteView path={active.path} />
            {:else if isMedia(active.kind)}
              <MediaView path={active.path} kind={active.kind} />
            {:else}
              <OtherView path={active.path} />
            {/if}
          {/key}
        {:else}
          <div class="empty">
            <p>No file open.</p>
            <p class="muted">Pick a file in the sidebar, or press Ctrl+O to open one.</p>
            <div class="empty-actions">
              <button class="btn" onclick={() => createNote('')}>New note</button>
              <button class="btn" onclick={openGraph}>Graph view</button>
            </div>
          </div>
        {/if}
      </div>
    </section>

    {#if ui.rightOpen}
      <RightSidebar />
    {/if}
  </div>

  <StatusBar />
</div>

<QuickSwitcher open={ui.dialog === 'quick'} onclose={closeDialog} />
<CommandPalette open={ui.dialog === 'palette'} onclose={closeDialog} />
<SettingsDialog open={ui.dialog === 'settings'} onclose={closeDialog} />

<style>
  .workspace {
    height: 100%;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .columns {
    flex: 1;
    display: flex;
    min-height: 0;
    min-width: 0;
  }

  .center {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    background: var(--bg);
  }

  .view {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    position: relative;
  }

  .empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 24px;
    text-align: center;
  }

  .empty p {
    margin: 0;
  }

  .empty-actions {
    display: flex;
    gap: 8px;
    margin-top: 8px;
  }
</style>
