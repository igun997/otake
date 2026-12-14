<script lang="ts">
  import { untrack } from 'svelte';
  import AgentChat from '../agent/AgentChat.svelte';
  import AgentDock from '../agent/AgentDock.svelte';
  import AgentSheet from '../agent/AgentSheet.svelte';
  import CommandPalette from '../dialogs/CommandPalette.svelte';
  import QuickSwitcher from '../dialogs/QuickSwitcher.svelte';
  import SearchDialog from '../dialogs/SearchDialog.svelte';
  import SettingsDialog from '../dialogs/SettingsDialog.svelte';
  import TagsDialog from '../dialogs/TagsDialog.svelte';
  import WorkspaceSwitcher from '../dialogs/WorkspaceSwitcher.svelte';
  import LeftSidebar from '../panels/LeftSidebar.svelte';
  import RightPanel from '../panels/RightPanel.svelte';
  import RightSidebar from '../panels/RightSidebar.svelte';
  import { agent } from '../stores/agent.svelte';
  import { meta } from '../stores/meta.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import Drawer from '../ui/Drawer.svelte';
  import FilesScreen from './FilesScreen.svelte';
  import FolderView from './FolderView.svelte';
  import GraphView from './GraphView.svelte';
  import HomeView from './HomeView.svelte';
  import SchedulesView from './SchedulesView.svelte';
  import TasksView from './TasksView.svelte';
  import MediaView from './MediaView.svelte';
  import NoteView from './NoteView.svelte';
  import PluginFileDialog from '../plugins/PluginFileDialog.svelte';
  import PlaceBar from './PlaceBar.svelte';
  import TabBar from './TabBar.svelte';
  import ViewHeader from './ViewHeader.svelte';
  import YouScreen from './YouScreen.svelte';
  import PluginPage from './PluginPage.svelte';

  const active = $derived(tabs.active);
  /**
   * What the page column shows. A wide window has the open tab, the agent's page or home; a
   * phone-sized one has a screen for each place of its bar.
   */
  const showing = $derived.by(() => {
    if (ui.place === 'plugin') return 'plugin';
    if (ui.place === 'view' && active) return 'view';
    if (ui.place === 'agent' || ui.place === 'tasks' || ui.place === 'schedules') return ui.place;
    if (!viewport.compact) return 'home';
    return ui.place === 'view' ? 'files' : ui.place;
  });

  /** The details of the open file, beside it. */
  const detailsShown = $derived(ui.rightOpen && showing === 'view' && tabs.activeFile !== null);

  // The details panel and the media view show the meta of the file in front.
  $effect(() => {
    const path = showing === 'view' ? tabs.activeFile : null;
    untrack(() => void meta.show(path));
  });

  // A tab brought to the front is what the page shows; on a phone that is a step deeper.
  let seen = tabs.shown;
  $effect(() => {
    const now = tabs.shown;
    if (now === seen) return;
    seen = now;
    untrack(() => ui.entered(tabs.activeKey));
  });

  // The system's back ended on a file or folder: bring it to the front again. A folder's page
  // may have given its tab to a deeper folder since, and is opened anew.
  $effect(() => {
    const request = ui.backKey;
    if (!request) return;
    untrack(() => {
      const entry = workspace.entry(request.key);
      if (tabs.items.some((tab) => tab.key === request.key)) tabs.activate(request.key);
      else if (entry) tabs.openFile(entry.path, entry.kind);
    });
  });

  // A drawer left open does not come back when the window narrows again.
  $effect(() => {
    if (!viewport.compact) untrack(() => ui.closeDrawer());
  });

  // A phone-sized window has the agent as a screen, not as a sheet.
  $effect(() => {
    if (viewport.compact) untrack(() => ui.closeAgent());
  });

  // The dock tells of an answer only until the conversation is looked at.
  $effect(() => {
    if (ui.agentShown) untrack(() => (agent.news = false));
  });

  function onKey(event: KeyboardEvent): void {
    if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
    const key = event.key.toLowerCase();
    if (key === 'o' && !event.shiftKey) ui.openDialog('quick');
    else if (key === 'p' && !event.shiftKey) ui.openDialog('palette');
    else if (key === 'k' && !event.shiftKey) ui.focusSearch();
    else if (key === 'j' && !event.shiftKey) agent.focusSeq++;
    else if (key === 'e' && !event.shiftKey) ui.toggleMode();
    else if (key === 'w' && !event.shiftKey) tabs.closeActive();
    else return;
    event.preventDefault();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="workspace" class:compact={viewport.compact}>
  {#if ui.sidebarShown}
    <LeftSidebar />
  {/if}

  <!-- Under an open drawer the page takes no input: the drawer is all there is to use. -->
  <main class="center" inert={viewport.compact && ui.drawer !== null}>
    {#if !viewport.compact}<TabBar />{/if}
    <div class="view" class:file={showing === 'view' && tabs.activeFile !== null}>
      {#if showing === 'view' && active}
        {#key active.key}
          {#if active.kind === 'graph'}
            <ViewHeader>
              {#snippet title()}Graph view{/snippet}
            </ViewHeader>
            <GraphView />
          {:else if active.kind === 'folder'}
            <FolderView path={active.path} />
          {:else if active.kind === 'note'}
            <NoteView path={active.path} />
          {:else}
            <MediaView path={active.path} kind={active.kind} />
          {/if}
        {/key}
      {:else if showing === 'plugin'}
        <PluginPage />
      {:else if showing === 'files'}
        <FilesScreen />
      {:else if showing === 'agent'}
        <AgentChat layout="page" />
      {:else if showing === 'tasks'}
        <TasksView />
      {:else if showing === 'schedules'}
        <SchedulesView />
      {:else if showing === 'you'}
        <YouScreen />
      {:else}
        {#if !viewport.compact}<ViewHeader />{/if}
        <HomeView />
      {/if}
    </div>
    <!-- The agent's own page has its composer, and the person's screen is not about the files. -->
    {#if showing !== 'you' && showing !== 'agent' && !(showing === 'plugin' && ui.agentBeside)}
      <div class="foot"><AgentDock /></div>
    {/if}
  </main>

  {#if viewport.compact}
    <PlaceBar />
    <Drawer side="right" label="Details" trigger=".top .open-details" open={ui.drawer === 'right'} onclose={() => ui.closeDrawer()}>
      <RightSidebar />
    </Drawer>
  {:else if detailsShown}
    <RightPanel />
  {/if}
</div>

{#if !viewport.compact}<AgentSheet />{/if}
<WorkspaceSwitcher open={ui.dialog === 'workspaces'} onclose={() => ui.closeDialog()} />
<QuickSwitcher open={ui.dialog === 'quick'} onclose={() => ui.closeDialog()} />
<CommandPalette open={ui.dialog === 'palette'} onclose={() => ui.closeDialog()} />
<SearchDialog open={ui.dialog === 'search'} onclose={() => ui.closeDialog()} />
<TagsDialog open={ui.dialog === 'tags'} onclose={() => ui.closeDialog()} />
<SettingsDialog open={ui.dialog === 'settings'} onclose={() => ui.closeDialog()} />
<PluginFileDialog />

<style>
  .workspace {
    position: relative;
    height: 100%;
    display: flex;
    min-width: 0;
    background: var(--bg-page);
  }

  /* A phone: the page above the bar of places. */
  .workspace.compact {
    flex-direction: column;
  }

  .center {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  .view {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    position: relative;
  }

  /* An open file is a sheet on the page. */
  .view.file {
    background: var(--bg);
  }

  /* The dock, on the page's own ground. */
  .foot {
    flex: none;
    padding: 6px 24px 14px;
  }

  .view.file + .foot {
    background: var(--bg);
  }

  .compact .foot {
    padding: 6px 12px 8px;
  }
</style>
