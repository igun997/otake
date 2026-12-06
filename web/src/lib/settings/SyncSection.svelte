<script lang="ts">
  import { openPath } from '../actions';
  import { api, type Connection, type RemoteWorkspace } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { errorMessage, formatTime } from '../util';
  import { onMount } from 'svelte';

  const remote = $derived(workspace.remote);

  // Servers this workspace can be linked to, and the link being made.
  let connections = $state<Connection[]>([]);
  let linkConnection = $state('');
  let linkRemotes = $state<RemoteWorkspace[]>([]);
  let linkTarget = $state('');
  let linkBusy = $state(false);
  let linkError = $state('');

  onMount(() => {
    if (!remote?.linked) void loadConnections();
  });

  async function loadConnections(): Promise<void> {
    try {
      connections = await api.connections();
    } catch (err) {
      linkError = errorMessage(err);
    }
  }

  async function chooseLinkConnection(id: string): Promise<void> {
    linkConnection = id;
    linkRemotes = [];
    linkTarget = '';
    linkError = '';
    if (!id) return;
    try {
      linkRemotes = await api.remoteWorkspaces(id);
    } catch (err) {
      linkError = errorMessage(err);
    }
  }

  async function link(): Promise<void> {
    if (!linkConnection || linkBusy) return;
    linkBusy = true;
    linkError = '';
    try {
      await api.linkRemote(linkConnection, linkTarget || undefined);
      await workspace.loadRemote();
    } catch (err) {
      linkError = errorMessage(err);
    } finally {
      linkBusy = false;
    }
  }

  async function syncNow(): Promise<void> {
    try {
      await api.syncRemote();
      toasts.show('Sync started.', 'ok');
    } catch (err) {
      toasts.error(err);
    }
  }

  async function unlink(): Promise<void> {
    const ok = await prompts.confirm({
      title: 'Unlink workspace?',
      message: 'The files stay on both sides, but they stop syncing.',
      okLabel: 'Unlink',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.unlinkRemote();
      await workspace.loadRemote();
    } catch (err) {
      toasts.error(err);
    }
  }

  function openConflict(path: string): void {
    ui.closeDialog();
    openPath(path);
  }
</script>

{#if remote && remote.linked}
  <dl class="kv">
    <dt>Server</dt>
    <dd>{remote.connection?.name ?? ''} <span class="muted">{remote.connection?.url ?? ''}</span></dd>
    <dt>Workspace on the server</dt>
    <dd>{remote.workspace?.name ?? ''}</dd>
    <dt>State</dt>
    <dd><span class="state state-{remote.state}">{remote.state}</span> {remote.message}</dd>
    <dt>Last sync</dt>
    <dd>{remote.last_sync ? formatTime(remote.last_sync) : 'Not yet'}</dd>
    <dt>Pending</dt>
    <dd>{remote.pending} {remote.pending === 1 ? 'file' : 'files'}</dd>
  </dl>

  {#if remote.conflicts.length > 0}
    <div class="stack">
      <p class="field-hint">Conflict copies: the server's version, kept next to yours.</p>
      <ul class="rows" aria-label="Conflict copies">
        {#each remote.conflicts as path (path)}
          <li><button type="button" class="link" onclick={() => openConflict(path)}>{path}</button></li>
        {/each}
      </ul>
    </div>
  {/if}

  <div class="actions">
    <button type="button" class="btn" onclick={syncNow} disabled={remote.state === 'syncing'}>Sync now</button>
    {#if session.admin}
      <button type="button" class="btn btn-danger" onclick={unlink}>Unlink</button>
    {/if}
  </div>
{:else}
  <p class="field-hint">
    Keeps this workspace in step with a workspace on a server, both ways. Unlinking leaves the files where they are.
  </p>
  {#if connections.length === 0}
    <p class="muted">Add a server under Servers first.</p>
  {:else}
    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="link-server">Server</label>
      </div>
      <div class="setting-control">
        <select
          id="link-server"
          class="select"
          value={linkConnection}
          onchange={(e) => void chooseLinkConnection(e.currentTarget.value)}
        >
          <option value="">Choose a server…</option>
          {#each connections as connection (connection.id)}
            <option value={connection.id}>{connection.name}</option>
          {/each}
        </select>
      </div>
    </div>
    {#if linkConnection}
      <div class="setting">
        <div class="setting-text">
          <label class="setting-label" for="link-remote">Workspace on the server</label>
        </div>
        <div class="setting-control">
          <select id="link-remote" class="select" bind:value={linkTarget}>
            <option value="">Create a workspace on the server with this name</option>
            {#each linkRemotes as target (target.id)}
              <option value={target.id}>{target.name}</option>
            {/each}
          </select>
        </div>
      </div>
    {/if}
    {#if linkError}
      <p class="notice notice-error" role="alert">{linkError}</p>
    {/if}
    <div class="actions">
      <button
        type="button"
        class="btn btn-primary"
        onclick={link}
        disabled={!linkConnection || linkBusy || !session.admin}
        aria-busy={linkBusy}
      >
        Link workspace
      </button>
    </div>
  {/if}
{/if}

<style>
  .state {
    font-weight: 600;
    text-transform: capitalize;
  }

  .state-idle {
    color: var(--ok);
  }

  .state-syncing,
  .state-offline {
    color: var(--warn);
  }

  .state-error {
    color: var(--danger);
  }

  .link {
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--text);
    text-align: left;
    text-decoration: underline;
    text-decoration-color: var(--link-underline);
    text-underline-offset: 2px;
    overflow-wrap: anywhere;
  }

  .link:hover {
    text-decoration-color: var(--text);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 4px;
  }
</style>
