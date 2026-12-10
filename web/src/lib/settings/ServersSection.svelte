<script lang="ts">
  import { onMount } from 'svelte';
  import { Pencil, Trash2 } from '@lucide/svelte';
  import { api, ApiError, team, type Connection } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { session } from '../stores/session.svelte';
  import { errorMessage } from '../util';

  // Other Otake servers this one can sync workspaces with.
  let connections = $state<Connection[]>([]);
  let connectionError = $state('');
  let newUrl = $state('');
  // How the new server is signed in to: with an email and password (the default), or with an access token.
  let via = $state<'password' | 'token'>('password');
  let newEmail = $state('');
  let newPassword = $state('');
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

  const ready = $derived(
    newUrl.trim() !== '' && (via === 'token' ? newToken !== '' : newEmail.trim() !== '' && newPassword !== ''),
  );

  async function addServer(): Promise<void> {
    if (adding || !ready) return;
    adding = true;
    addError = '';
    const url = newUrl.trim();
    const label = newName.trim() || undefined;
    try {
      if (via === 'token') await api.addConnection(url, newToken, label);
      else await team.addConnectionWithPassword(url, newEmail.trim(), newPassword, label);
      newUrl = '';
      newEmail = '';
      newPassword = '';
      newToken = '';
      newName = '';
      await loadConnections();
    } catch (err) {
      addError =
        err instanceof ApiError && err.status === 401 && via === 'password'
          ? 'Wrong email or password for that server.'
          : errorMessage(err);
    } finally {
      adding = false;
    }
  }

  // A server that moved (a new domain) keeps its links: only its address changes here.
  async function moveServer(connection: Connection): Promise<void> {
    const url = await prompts.text({
      title: 'Change address',
      label: `Where "${connection.name}" is reached now`,
      value: connection.url,
      okLabel: 'Change',
    });
    if (url === null || url.trim() === '' || url.trim() === connection.url) return;
    try {
      await api.moveConnection(connection.id, url.trim());
      await loadConnections();
    } catch (err) {
      connectionError = errorMessage(err);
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
    Other Otake servers this one can sync workspaces with. The sign-in is kept here and never shown again. When
    a server moves to another address, change the address here: linked workspaces go on syncing where they were.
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
            aria-label="Change the address of {connection.name}"
            title="Change address"
            onclick={() => moveServer(connection)}
          >
            <Pencil size={15} aria-hidden="true" />
          </button>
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

    {#if via === 'password'}
      <label class="field">
        <span>Email</span>
        <input class="input" type="email" bind:value={newEmail} autocomplete="username" spellcheck="false" autocapitalize="off" />
      </label>
      <label class="field">
        <span>Password</span>
        <input class="input" type="password" bind:value={newPassword} autocomplete="current-password" />
      </label>
      <p class="field-hint">Admins sign in with a token.</p>
      <div>
        <button type="button" class="link-btn" onclick={() => (via = 'token')}>Use an access token</button>
      </div>
    {:else}
      <label class="field">
        <span>Access token</span>
        <input class="input" type="password" autocomplete="off" bind:value={newToken} />
      </label>
      <div>
        <button type="button" class="link-btn" onclick={() => (via = 'password')}>Sign in with email and password</button>
      </div>
    {/if}

    <label class="field">
      <span>Name (optional)</span>
      <input class="input" bind:value={newName} />
    </label>
    {#if addError}
      <p class="notice notice-error" role="alert">{addError}</p>
    {/if}
    <div>
      <button type="button" class="btn" onclick={addServer} disabled={adding || !ready} aria-busy={adding}>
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

  .link-btn {
    padding: 2px 0;
    border: 0;
    background: transparent;
    color: var(--text);
    font: inherit;
    font-size: 13px;
    text-decoration: underline;
    text-decoration-color: var(--link-underline);
    text-underline-offset: 2px;
    cursor: pointer;
  }

  .link-btn:hover {
    text-decoration-color: var(--text);
  }

  .link-btn:focus-visible {
    border-radius: var(--radius-sm);
    box-shadow: var(--focus-ring);
    outline: none;
  }

  /* A touch screen: the sign-in switches are 44 px tall, not a line of text. */
  @media (pointer: coarse) {
    .link-btn {
      display: inline-flex;
      align-items: center;
      min-height: var(--target-size);
    }
  }
</style>
