<script lang="ts">
  import { untrack } from 'svelte';
  import { api, type Connection, type RemoteWorkspace } from '../api';
  import { session } from '../stores/session.svelte';
  import Modal from '../ui/Modal.svelte';
  import { errorMessage } from '../util';
  import FolderBrowser from './FolderBrowser.svelte';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  let connections = $state<Connection[]>([]);
  let connectionId = $state('');
  let remotes = $state<RemoteWorkspace[]>([]);
  let remoteId = $state('');
  let parent = $state('');
  let loadingRemotes = $state(false);
  let busy = $state(false);
  let error = $state('');
  let browseOpen = $state(false);

  // Every opening starts over: the servers are read again and nothing is picked.
  $effect(() => {
    if (open) untrack(() => void reset());
  });

  async function reset(): Promise<void> {
    connectionId = '';
    remotes = [];
    remoteId = '';
    parent = session.app?.home ?? '';
    error = '';
    try {
      connections = await api.connections();
    } catch (err) {
      error = errorMessage(err);
    }
  }

  async function pickConnection(id: string): Promise<void> {
    connectionId = id;
    remotes = [];
    remoteId = '';
    error = '';
    if (!id) return;
    loadingRemotes = true;
    try {
      remotes = await api.remoteWorkspaces(id);
    } catch (err) {
      error = errorMessage(err);
    } finally {
      loadingRemotes = false;
    }
  }

  async function clone(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!connectionId || !remoteId || !parent || busy) return;
    busy = true;
    error = '';
    try {
      const info = await api.cloneWorkspace(connectionId, remoteId, parent);
      await session.openWorkspace(info.id);
      onclose();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      busy = false;
    }
  }
</script>

<Modal {open} title="Clone from a server" width="md" {onclose}>
  <form class="stack" onsubmit={clone}>
    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}

    {#if connections.length === 0}
      <p class="field-hint">No server is connected yet. Add one under Settings → Servers, then come back here.</p>
    {:else}
      <label class="field">
        <span>Server</span>
        <select class="select" value={connectionId} onchange={(e) => void pickConnection(e.currentTarget.value)}>
          <option value="">Choose a server…</option>
          {#each connections as connection (connection.id)}
            <option value={connection.id}>{connection.name}</option>
          {/each}
        </select>
      </label>
    {/if}

    {#if loadingRemotes}
      <p class="field-hint"><span class="spinner"></span> Reading the server's workspaces…</p>
    {:else if connectionId && remotes.length === 0 && !error}
      <p class="field-hint">The server has no workspaces.</p>
    {:else if remotes.length > 0}
      <ul class="remotes" aria-label="Workspaces on the server">
        {#each remotes as remote (remote.id)}
          <li>
            <button
              type="button"
              class="remote"
              aria-pressed={remoteId === remote.id}
              onclick={() => (remoteId = remote.id)}
            >
              {remote.name}
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    {#if remoteId}
      <div class="field">
        <span>Folder to create it in</span>
        <div class="location">
          <input class="input" bind:value={parent} autocomplete="off" aria-label="Folder to create it in" />
          <button type="button" class="btn" onclick={() => (browseOpen = true)}>Browse</button>
        </div>
        <span class="field-hint">A folder named after the workspace is created here and filled from the server.</span>
      </div>
    {/if}

    <div class="dialog-actions">
      <button type="button" class="btn" onclick={onclose}>Cancel</button>
      <button type="submit" class="btn btn-primary" disabled={busy || !remoteId || !parent} aria-busy={busy}>
        {#if busy}<span class="spinner"></span>{/if} Clone
      </button>
    </div>
  </form>
</Modal>

<FolderBrowser
  bind:open={browseOpen}
  title="Choose the parent folder"
  start={parent || undefined}
  selectLabel="Select this folder"
  onselect={(path) => (parent = path)}
/>

<style>
  .remotes {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    max-height: 220px;
    overflow: auto;
  }

  .remote {
    flex: 1 1 auto;
    min-width: 0;
    height: 30px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    font-size: 14px;
    text-align: left;
  }

  .remote:hover {
    background: var(--bg-hover);
  }

  .remote[aria-pressed='true'] {
    background: var(--bg-active);
    font-weight: 500;
  }

  .location {
    display: flex;
    gap: 6px;
  }

  .location .input {
    flex: 1;
    min-width: 0;
  }

  /* A touch screen: a remote is a finger high. */
  @media (pointer: coarse) {
    .remote {
      height: var(--target-size);
    }
  }
</style>
