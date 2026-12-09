<script lang="ts">
  import { untrack } from 'svelte';
  import { createNote, openGraph } from '../actions';
  import { session } from '../stores/session.svelte';
  import CommandPalette from '../dialogs/CommandPalette.svelte';
  import QuickSwitcher from '../dialogs/QuickSwitcher.svelte';
  import SearchDialog from '../dialogs/SearchDialog.svelte';
  import SettingsDialog from '../dialogs/SettingsDialog.svelte';
  import TagsDialog from '../dialogs/TagsDialog.svelte';
  import WorkspaceSwitcher from '../dialogs/WorkspaceSwitcher.svelte';
  import LeftSidebar from '../panels/LeftSidebar.svelte';
  import RightSidebar from '../panels/RightSidebar.svelte';
  import { meta } from '../stores/meta.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import Drawer from '../ui/Drawer.svelte';
  import Logo from '../ui/Logo.svelte';
  import { isMedia } from '../util';
  import GraphView from './GraphView.svelte';
  import MediaView from './MediaView.svelte';
  import NoteView from './NoteView.svelte';
  import OtherView from './OtherView.svelte';
  import TabBar from './TabBar.svelte';
  import ViewHeader from './ViewHeader.svelte';

  const active = $derived(tabs.active);
  const activeFile = $derived(active && active.kind !== 'graph' ? active.path : null);

  // The right sidebar and the media panel show the active file's meta.
  $effect(() => {
    const path = activeFile;
    untrack(() => void meta.show(path));
  });

  // A phone-sized window shows one thing at a time: opening a file puts the drawer away.
  $effect(() => {
    void tabs.activeKey;
    untrack(() => ui.closeDrawer());
  });

  // A drawer left open does not come back when the window narrows again.
  $effect(() => {
    if (!viewport.compact) untrack(() => ui.closeDrawer());
  });

  function onKey(event: KeyboardEvent): void {
    if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
    const key = event.key.toLowerCase();
    if (key === 'o' && !event.shiftKey) ui.openDialog('quick');
    else if (key === 'p' && !event.shiftKey) ui.openDialog('palette');
    else if (key === 'k' && !event.shiftKey) ui.focusSearch();
    else if (key === 'e' && !event.shiftKey) ui.toggleMode();
    else if (key === 'w' && !event.shiftKey) tabs.closeActive();
    else return;
    event.preventDefault();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="workspace">
  {#if viewport.compact}
    <Drawer side="left" label="Menu" trigger=".top .open-side" open={ui.drawer === 'left'} onclose={() => ui.closeDrawer('left')}>
      <LeftSidebar />
    </Drawer>
  {:else if ui.leftOpen}
    <LeftSidebar />
  {/if}

  <!-- Under an open drawer the page takes no input: the drawer is all there is to use. -->
  <section class="center" aria-label="Editor" inert={viewport.compact && ui.drawer !== null}>
    <TabBar />
    <div class="view">
      {#if active}
        {#key active.key}
          {#if active.kind === 'graph'}
            <ViewHeader>
              {#snippet title()}Graph view{/snippet}
            </ViewHeader>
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
        <ViewHeader />
        <div class="empty">
          <span class="mark"><Logo size={40} /></span>
          <h1>No file open.</h1>
          <p class="muted">
            {#if viewport.compact}Pick a file from the menu.{:else}Pick a file in the sidebar, or press Ctrl+O to open one.{/if}
          </p>
          <div class="empty-actions">
            {#if session.canWrite}<button class="btn" onclick={() => createNote('')}>New note</button>{/if}
            <button class="btn" onclick={openGraph}>Graph view</button>
          </div>
        </div>
      {/if}
    </div>
  </section>

  {#if viewport.compact}
    <Drawer side="right" label="Details" trigger=".top .open-details" open={ui.drawer === 'right'} onclose={() => ui.closeDrawer('right')}>
      <RightSidebar />
    </Drawer>
  {:else if ui.rightOpen}
    <RightSidebar />
  {/if}
</div>

<WorkspaceSwitcher open={ui.dialog === 'workspaces'} onclose={() => ui.closeDialog()} />
<QuickSwitcher open={ui.dialog === 'quick'} onclose={() => ui.closeDialog()} />
<CommandPalette open={ui.dialog === 'palette'} onclose={() => ui.closeDialog()} />
<SearchDialog open={ui.dialog === 'search'} onclose={() => ui.closeDialog()} />
<TagsDialog open={ui.dialog === 'tags'} onclose={() => ui.closeDialog()} />
<SettingsDialog open={ui.dialog === 'settings'} onclose={() => ui.closeDialog()} />

<style>
  .workspace {
    position: relative;
    height: 100%;
    display: flex;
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
    gap: 10px;
    padding: 24px;
    text-align: center;
  }

  .mark {
    display: flex;
    color: var(--icon);
  }

  .empty h1 {
    margin: 8px 0 0;
    font-size: 22px;
    font-weight: 600;
    line-height: 1.3;
  }

  .empty p {
    margin: 0;
  }

  .empty-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 12px;
  }

  .empty .btn {
    height: 36px;
    padding: 0 14px;
  }
</style>
