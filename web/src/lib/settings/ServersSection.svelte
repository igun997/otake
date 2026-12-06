<script lang="ts">
  import { onMount } from 'svelte';
  import { Trash2 } from '@lucide/svelte';
  import { api, type Connection } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { session } from '../stores/session.svelte';
  import { errorMessage } from '../util';

  // Other Otake servers this one can sync workspaces with.
  let connections = $state<Connection[]>([]);
  let connectionError = $state('');
  let newUrl = $state('');
  let newToken = $state('');
  let newName = $state('');
  let adding = $state(false);
  let addError = $state('');

  onMount(() => {
    void loadConnections();
  });

  async function loadConnections(): Promise<void> {
    try {
      connections = await api.connections();
      connectionError = '';
    } catch (err) {
      connectionError = errorMessage(err);
    }
  }

  async function addServer(): Promise<void> {
    if (adding || !newUrl.trim() || !newToken) return;
    adding = true;
    addError = '';
    try {
      await api.addConnection(newUrl.trim(), newToken, newName.trim() || undefined);
      newUrl = '';
      newToken = '';
      newName = '';
      await loadConnections();
    } catch (err) {
      addError = errorMessage(err);
    } finally {
      adding = false;
    }
  }

  async function removeServer(connection: Connection): Promise<void> {
    const ok = await prompts.confirm({
      title: 'Remove server?',
      message: `"${connection.name}" is removed. Workspaces linked through it must be unlinked first.`,
      okLabel: 'Remove',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.removeConnection(connection.id);
      await loadConnections();
    } catch (err) {
      connectionError = errorMessage(err);
    }
  }
</script>

<div class="stack">
  <p class="field-hint">
    Other Otake servers this one can sync workspaces with. The token is stored here and never shown again.
  </p>

  {#if connectionError}
    <p class="notice notice-error" role="alert">{connectionError}</p>
  {/if}

  <ul class="rows" aria-label="Servers">
    {#each connections as connection (connection.id)}
      <li>
        <span class="server">
          <span class="server-name">{connection.name}</span>
          <span class="server-url">{connection.url}</span>
        </span>
        {#if session.admin}
          <button
            type="button"
            class="icon-btn"
            aria-label="Remove {connection.name}"
            title="Remove"
            onclick={() => removeServer(connection)}
          >
            <Trash2 size={15} aria-hidden="true" />
          </button>
        {/if}
      </li>
    {:else}
      <li class="muted">No servers yet.</li>
    {/each}
  </ul>

  {#if session.admin}
    <label class="field">
      <span>Server URL</span>
      <input class="input" type="url" bind:value={newUrl} placeholder="https://otake.example" />
    </label>
    <label class="field">
      <span>Access token</span>
      <input class="input" type="password" autocomplete="off" bind:value={newToken} />
    </label>
    <label class="field">
      <span>Name (optional)</span>
      <input class="input" bind:value={newName} />
    </label>
    {#if addError}
      <p class="notice notice-error" role="alert">{addError}</p>
    {/if}
    <div>
      <button
        type="button"
        class="btn"
        onclick={addServer}
        disabled={adding || !newUrl.trim() || !newToken}
        aria-busy={adding}
      >
        Add server
      </button>
    </div>
  {/if}
</div>

<style>
  .server {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .server-name {
    font-size: 14px;
    font-weight: 500;
  }

  .server-url {
    font-size: 12px;
    color: var(--text-muted);
  }
</style>
