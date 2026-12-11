<script lang="ts">
  import { workspacePlugins, type PluginFolder, type PluginLink, type WorkspacePlugin } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { errorMessage, formatTime } from '../util';
  import PluginFolderBrowser from './PluginFolderBrowser.svelte';

  // A connector keeps folders of the workspace in step with folders of the plugin's store.
  let { plugin, onchange }: { plugin: WorkspacePlugin; onchange: () => void } = $props();

  const folders = $derived(
    workspace.entries
      .filter((entry) => entry.kind === 'folder')
      .map((entry) => entry.path)
      .sort((a, b) => a.localeCompare(b)),
  );

  // The link being made: a folder of the workspace (typed; "" is all of it) and a folder of the store.
  let folder = $state('');
  let remote = $state<PluginFolder | null>(null);
  let browsing = $state(false);
  let linking = $state(false);
  let error = $state('');
  let busy = $state('');

  function folderLabel(path: string): string {
    return path === '' ? 'Whole workspace' : path;
  }

  /** What a link says now, in words. */
  function stateText(link: PluginLink): string {
    switch (link.state) {
      case 'idle':
        return link.last_sync ? `In step, last synced ${formatTime(link.last_sync)}` : 'In step, not synced yet';
      case 'syncing':
        // Before the two sides are compared nothing is known of what is left.
        return link.pending > 0 ? `Syncing, ${link.pending} to go` : 'Comparing the two sides';
      case 'failed':
        return link.message ?? 'The last sync failed';
      case 'elsewhere':
        return 'Synced by the server this workspace is linked to';
    }
  }

  async function sync(): Promise<void> {
    busy = 'sync';
    error = '';
    try {
      await workspacePlugins.sync(plugin.id);
      toasts.show('Sync started.', 'ok');
    } catch (err) {
      error = errorMessage(err);
    } finally {
      busy = '';
    }
  }

  async function unlink(link: PluginLink): Promise<void> {
    const yes = await prompts.confirm({
      title: 'Unlink folder?',
      message: 'The files stay on both sides, but they stop syncing.',
      okLabel: 'Unlink',
      danger: true,
    });
    if (!yes) return;
    busy = link.id;
    error = '';
    try {
      await workspacePlugins.unlink(plugin.id, link.id);
      onchange();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      busy = '';
    }
  }

  async function link(): Promise<void> {
    if (remote === null || linking) return;
    linking = true;
    error = '';
    try {
      await workspacePlugins.link(plugin.id, folder.trim(), remote);
      folder = '';
      remote = null;
      onchange();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      linking = false;
    }
  }
</script>

<div class="stack">
  <h4 class="sub-title">Folders</h4>

  {#if plugin.links.length > 0}
    <ul class="rows" aria-label="Linked folders of {plugin.name}">
      {#each plugin.links as item (item.id)}
        <li>
          <span class="link-text">
            <span class="link-name">{folderLabel(item.folder)} and {item.remote.name}</span>
            <span class="link-state" class:bad={item.state === 'failed'}>{stateText(item)}</span>
          </span>
          {#if item.state !== 'elsewhere'}
            <button type="button" class="btn btn-sm" disabled={busy !== '' || item.state === 'syncing'} onclick={() => void sync()}>
              Sync now
            </button>
          {/if}
          <button type="button" class="btn btn-sm btn-danger" disabled={busy !== ''} onclick={() => void unlink(item)}>
            Unlink
          </button>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="muted">No folder is linked yet.</p>
  {/if}

  <h4 class="sub-title">Link a folder</h4>
  <label class="field">
    <span>Folder of the workspace</span>
    <input
      class="input"
      bind:value={folder}
      list="folders-{plugin.id}"
      placeholder="Whole workspace"
      autocomplete="off"
      spellcheck="false"
      autocapitalize="off"
      aria-describedby="link-hint-{plugin.id}"
    />
  </label>
  <datalist id="folders-{plugin.id}">
    {#each folders as path (path)}
      <option value={path}></option>
    {/each}
  </datalist>
  <p id="link-hint-{plugin.id}" class="field-hint">
    A folder that does not exist yet is made. Empty: the whole workspace.
  </p>

  <div class="actions">
    <button type="button" class="btn" onclick={() => (browsing = true)}>
      {remote ? `Store folder: ${remote.name}` : 'Choose a folder of the store'}
    </button>
    <button type="button" class="btn btn-primary" disabled={remote === null || linking} aria-busy={linking} onclick={() => void link()}>
      Link folder
    </button>
  </div>

  {#if error}
    <p class="notice notice-error" role="alert">{error}</p>
  {/if}
</div>

<PluginFolderBrowser
  plugin={plugin.id}
  open={browsing}
  onclose={() => (browsing = false)}
  onchoose={(chosen) => (remote = chosen)}
/>

<style>
  .sub-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .link-text {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .link-name {
    font-size: 14px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .link-state {
    font-size: 12px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .link-state.bad {
    color: var(--danger);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
