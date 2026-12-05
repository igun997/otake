<script lang="ts">
  import { Ellipsis, FolderOpen, Plus, X } from '@lucide/svelte';
  import { api, type RecentVault } from '../api';
  import FolderBrowser from '../dialogs/FolderBrowser.svelte';
  import { menu } from '../stores/menu.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import Logo from '../ui/Logo.svelte';

  const app = $derived(session.app);

  let busy = $state(false);
  let creating = $state(false);
  let newName = $state('My Vault');
  let location = $state('');
  let browseOpen = $state(false);
  let browseMode = $state<'parent' | 'open'>('open');
  let openFolderOpen = $state(false);

  async function run(action: () => Promise<unknown>): Promise<void> {
    busy = true;
    try {
      await action();
      await session.boot();
    } catch (err) {
      toasts.error(err);
    } finally {
      busy = false;
    }
  }

  function openVault(vault: RecentVault): void {
    void run(() => api.openVault(vault.path));
  }

  function removeRecent(vault: RecentVault): void {
    void run(() => api.removeRecent(vault.path));
  }

  function showRecentMenu(event: MouseEvent, vault: RecentVault): void {
    menu.openAt(event.currentTarget as HTMLElement, [
      { label: 'Remove from list', danger: true, run: () => removeRecent(vault) },
    ]);
  }

  function startCreate(): void {
    creating = !creating;
    if (creating && location === '') location = app?.home ?? '';
  }

  function submitCreate(event: SubmitEvent): void {
    event.preventDefault();
    const name = newName.trim();
    if (!name || !location) return;
    void run(() => api.createVault(location, name));
  }

  function browse(mode: 'parent' | 'open'): void {
    browseMode = mode;
    if (mode === 'parent') browseOpen = true;
    else openFolderOpen = true;
  }
</script>

<main class="picker">
  <section class="recent" aria-labelledby="recent-heading">
    <h2 id="recent-heading">Recent vaults</h2>
    {#if app && app.recent.length > 0}
      <ul class="recent-list">
        {#each app.recent as vault (vault.path)}
          <li class="recent-item">
            <button class="recent-open" disabled={!vault.exists || busy} onclick={() => openVault(vault)}>
              <span class="recent-name">{vault.name}</span>
              <span class="recent-path">{vault.path}</span>
              {#if !vault.exists}
                <span class="recent-missing">Folder not found</span>
              {/if}
            </button>
            <button
              class="icon-btn"
              aria-label="More actions for {vault.name}"
              aria-haspopup="menu"
              onclick={(e) => showRecentMenu(e, vault)}
            >
              <Ellipsis size={16} aria-hidden="true" />
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted">No recent vaults yet.</p>
    {/if}
  </section>

  <section class="launcher" aria-labelledby="app-heading">
    <div class="brand">
      <span class="mark"><Logo size={52} /></span>
      <h1 id="app-heading">Otake</h1>
      <p class="tagline">Your notes, linked and searchable</p>
      <p class="muted">Version {app?.version ?? ''}</p>
    </div>

    <ul class="actions">
      <li>
        <button class="action" aria-expanded={creating} disabled={busy} onclick={startCreate}>
          <Plus size={16} aria-hidden="true" />
          <span>Create new vault</span>
        </button>
        {#if creating}
          <form class="create" onsubmit={submitCreate}>
            <label class="field">
              <span>Name</span>
              <input class="input" bind:value={newName} autocomplete="off" />
            </label>
            <div class="field">
              <label for="vault-location">Location</label>
              <div class="location">
                <input id="vault-location" class="input" bind:value={location} autocomplete="off" />
                <button type="button" class="btn" onclick={() => browse('parent')}>Browse</button>
              </div>
            </div>
            <div class="create-actions">
              <button type="button" class="btn btn-ghost" onclick={() => (creating = false)}>
                <X size={14} aria-hidden="true" /> Cancel
              </button>
              <button type="submit" class="btn btn-primary" disabled={busy || !newName.trim() || !location}>
                Create vault
              </button>
            </div>
          </form>
        {/if}
      </li>
      <li>
        <button class="action" disabled={busy} onclick={() => browse('open')}>
          <FolderOpen size={16} aria-hidden="true" />
          <span>Open folder as vault</span>
        </button>
      </li>
    </ul>
  </section>
</main>

<FolderBrowser
  bind:open={browseOpen}
  title="Choose the location"
  start={location || undefined}
  selectLabel="Select this folder"
  onselect={(path) => (location = path)}
/>
<FolderBrowser
  bind:open={openFolderOpen}
  title="Open folder as vault"
  selectLabel="Open as vault"
  onselect={(path) => void run(() => api.openVault(path))}
/>

<style>
  .picker {
    /* A card in the middle of the window, as tall as its content. */
    position: absolute;
    inset: 0;
    height: fit-content;
    max-height: calc(100% - 32px);
    display: grid;
    grid-template-columns: 320px minmax(0, 1fr);
    gap: 0;
    width: min(760px, calc(100% - 32px));
    margin: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--bg-elev);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .recent,
  .launcher {
    padding: 24px;
    min-height: 360px;
  }

  .recent {
    border-right: 1px solid var(--border);
    background: var(--bg-sidebar);
  }

  .recent h2 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--text-muted);
    margin-bottom: 12px;
  }

  .recent-list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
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
    font-weight: 600;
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

  .launcher {
    display: flex;
    flex-direction: column;
    gap: 28px;
  }

  .brand h1 {
    font-size: 28px;
  }

  .brand {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
  }

  .mark {
    display: flex;
    margin-left: -6px;
    color: var(--accent);
  }

  .tagline {
    margin: 0;
    color: var(--text-muted);
  }

  .actions {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .action {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    padding: 9px 10px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
    font-size: 14px;
  }

  .action:hover:not(:disabled) {
    background: var(--bg-hover);
  }

  .create {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin: 8px 0 0 10px;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .location {
    display: flex;
    gap: 6px;
  }

  .location .input {
    flex: 1;
    min-width: 0;
  }

  .field label {
    font-weight: 600;
    font-size: 12px;
    color: var(--text-muted);
  }

  .create-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
