<script lang="ts">
  import { Cloud, Ellipsis, FolderOpen, Plus } from '@lucide/svelte';
  import { forgetWorkspace } from '../actions';
  import type { WorkspaceInfo } from '../api';
  import { menu } from '../stores/menu.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import Logo from '../ui/Logo.svelte';

  const app = $derived(session.app);
  const desktop = $derived(session.mode === 'desktop');

  function showMenu(event: MouseEvent, info: WorkspaceInfo): void {
    menu.openAt(event.currentTarget as HTMLElement, [
      { label: 'Forget…', danger: true, run: () => void forgetWorkspace(info) },
    ]);
  }
</script>

<main class="picker">
  <div class="picker-stack">
    <div class="brand" aria-labelledby="app-heading">
      <span class="mark"><Logo size={40} /></span>
      <h1 id="app-heading">Otake</h1>
      <p class="muted">Your notes, linked and searchable</p>
      <p class="faint version">Version {app?.version ?? ''}</p>
    </div>

    <section class="recent" aria-labelledby="workspaces-heading">
      <h2 id="workspaces-heading">Workspaces</h2>
      {#if app && app.workspaces.length > 0}
        <ul class="recent-list">
          {#each app.workspaces as info (info.id)}
            <li class="recent-item">
              <button class="recent-open" disabled={!info.exists} onclick={() => void session.switchTo(info.id)}>
                <span class="recent-name">{info.name}</span>
                <span class="recent-path">{info.path}</span>
                {#if !info.exists}
                  <span class="recent-missing">Folder not found</span>
                {:else if info.remote}
                  <span class="recent-link">Linked to {info.remote.name}</span>
                {/if}
              </button>
              {#if session.admin}
                <button
                  class="icon-btn"
                  aria-label="More actions for {info.name}"
                  aria-haspopup="menu"
                  onclick={(e) => showMenu(e, info)}
                >
                  <Ellipsis size={16} aria-hidden="true" />
                </button>
              {/if}
            </li>
          {/each}
        </ul>
      {:else}
        <p class="none muted">No workspaces yet.</p>
      {/if}
    </section>

    <ul class="actions" aria-label="Workspace actions">
      {#if session.canManage}
        <li>
          <button class="action" onclick={() => ui.openDialog('new-workspace')}>
            <Plus size={16} aria-hidden="true" />
            <span>New workspace</span>
          </button>
        </li>
      {/if}
      {#if desktop}
        <li>
          <button class="action" onclick={() => ui.openDialog('open-folder')}>
            <FolderOpen size={16} aria-hidden="true" />
            <span>Open folder as workspace</span>
          </button>
        </li>
        <li>
          <button class="action" onclick={() => ui.openDialog('clone')}>
            <Cloud size={16} aria-hidden="true" />
            <span>Clone from a server</span>
          </button>
        </li>
      {/if}
    </ul>

    {#if !desktop && app?.root && session.canManage}
      <p class="muted note">New workspaces are folders under {app.root}.</p>
    {/if}
  </div>
</main>

<style>
  /* Centred with auto margins: a list taller than the window (with the keyboard up) scrolls from its top. */
  .picker {
    height: 100%;
    display: flex;
    padding: max(24px, env(safe-area-inset-top)) max(24px, env(safe-area-inset-right))
      max(24px, env(safe-area-inset-bottom)) max(24px, env(safe-area-inset-left));
    overflow: auto;
  }

  .picker > * {
    margin: auto;
  }

  .picker-stack {
    width: min(440px, 100%);
    display: flex;
    flex-direction: column;
    gap: 28px;
  }

  .brand {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
  }

  .mark {
    display: flex;
    color: var(--text);
  }

  h1 {
    margin: 8px 0 0;
    font-size: 22px;
    font-weight: 600;
    line-height: 1.3;
  }

  p {
    margin: 0;
    font-size: 14px;
  }

  .version {
    font-size: 12px;
  }

  .recent h2 {
    margin: 0 0 6px;
    padding: 0 10px;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-muted);
  }

  .none {
    margin: 0;
    padding: 2px 10px;
  }

  .recent-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .recent-item {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .recent-open {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    padding: 8px 10px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
  }

  .recent-open:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .recent-open:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .recent-name {
    font-size: 14px;
    font-weight: 500;
  }

  .recent-path {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--text-muted);
  }

  .recent-missing {
    font-size: 12px;
    color: var(--warn);
  }

  .recent-link {
    font-size: 12px;
    color: var(--accent-strong);
  }

  .actions {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .action {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    height: 36px;
    padding: 0 10px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text);
    font-size: 14px;
    font-weight: 500;
    text-align: left;
  }

  /* A touch screen: each action is a row a finger can hit. */
  @media (pointer: coarse) {
    .action {
      height: var(--target-size);
    }
  }

  .action :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .action:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .note {
    font-size: 12px;
    overflow-wrap: anywhere;
  }
</style>
