<script lang="ts">
  import { onMount } from 'svelte';
  import { Copy, Trash2, TriangleAlert } from '@lucide/svelte';
  import { copyText } from '../actions';
  import { api, type NewToken, type Token, type TokenRole } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage, formatTime } from '../util';

  let tokens = $state<Token[]>([]);
  let loadError = $state('');
  let name = $state('');
  let role = $state<TokenRole>('device');
  let creating = $state(false);
  let created = $state<NewToken | null>(null);

  // The UI names of the roles; a token's role is one of these.
  const ROLE_LABELS: Record<TokenRole, string> = { admin: 'Admin', device: 'Device', readonly: 'Read only' };

  async function load(): Promise<void> {
    try {
      tokens = await api.tokens();
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  onMount(() => {
    void load();
  });

  async function create(): Promise<void> {
    const trimmed = name.trim();
    if (!trimmed || creating) return;
    creating = true;
    try {
      created = await api.createToken(trimmed, role);
      name = '';
      await load();
    } catch (err) {
      toasts.error(err);
    } finally {
      creating = false;
    }
  }

  async function revoke(token: Token): Promise<void> {
    const ok = await prompts.confirm({
      title: 'Revoke token?',
      message: `"${token.name}" stops working at once. Anything that uses it has to be given a new token.`,
      okLabel: 'Revoke',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.deleteToken(token.id);
      await load();
    } catch (err) {
      toasts.error(err);
    }
  }

  /** Who a token belongs to: a member, or this Otake (a token the administrator made). */
  function ownerOf(token: Token): string {
    return token.owner ? `${token.owner.name} (${token.owner.email})` : 'This Otake';
  }
</script>

<div class="stack">
  <p class="field-hint">
    {#if session.admin}
      A token signs in to this server. <em>Admin</em> tokens also change settings and manage tokens;
      <em>device</em> tokens read and write workspaces only; <em>read only</em> tokens cannot change anything.
    {:else}
      A token signs in to this Otake as you, for the desktop app, sync and AI agents. <em>Device</em> tokens read and
      write your workspaces; <em>read only</em> tokens cannot change anything.
    {/if}
  </p>

  {#if created}
    <div class="notice notice-warn secret" role="status">
      <TriangleAlert size={14} aria-hidden="true" />
      <div class="stack secret-body">
        <p>
          <strong>Shown once.</strong> Copy this token now. Otake keeps only a hash of it, and it cannot be shown again.
        </p>
        <div class="secret-row">
          <code class="secret-value">{created.token}</code>
          <button type="button" class="btn btn-sm" onclick={() => copyText(created?.token ?? '', 'Token copied.')}>
            <Copy size={14} aria-hidden="true" /> Copy
          </button>
        </div>
        <div>
          <button type="button" class="btn btn-sm btn-ghost" onclick={() => (created = null)}>
            I have copied it
          </button>
        </div>
      </div>
    </div>
  {/if}

  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {:else}
    <ul class="rows" aria-label="Access tokens">
      {#each tokens as token (token.id)}
        <li>
          <div class="token">
            <div class="token-main">
              <span class="token-name">{token.name}</span>
              <span class="chip">{ROLE_LABELS[token.role]}</span>
              {#if token.oauth}<span class="chip">Connected app</span>{/if}
            </div>
            <span class="token-meta">
              {#if session.admin}Owner {ownerOf(token)} · {/if}
              Created {formatTime(token.created)} · {token.last_used ? `last used ${formatTime(token.last_used)}` : 'never used'}
            </span>
          </div>
          <button type="button" class="icon-btn" aria-label="Revoke {token.name}" title="Revoke" onclick={() => revoke(token)}>
            <Trash2 size={15} aria-hidden="true" />
          </button>
        </li>
      {:else}
        <li class="muted">No tokens yet.</li>
      {/each}
    </ul>
  {/if}

  <div class="stack">
    <label class="field">
      <span>New token name</span>
      <input class="input" bind:value={name} autocomplete="off" placeholder="e.g. laptop" />
    </label>
    <label class="field">
      <span>Role</span>
      <select class="select" bind:value={role}>
        <option value="readonly">Read only: can read and search. Cannot change anything.</option>
        <option value="device">Device: reads and writes workspaces</option>
        {#if session.admin}<option value="admin">Admin: everything</option>{/if}
      </select>
    </label>
    <div>
      <button type="button" class="btn btn-primary" onclick={create} disabled={creating || !name.trim()} aria-busy={creating}>
        Create token
      </button>
    </div>
  </div>
</div>

<style>
  .token {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .token-main {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .token-name {
    overflow: hidden;
    font-size: 14px;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .token-meta {
    font-size: 12px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .secret {
    align-items: flex-start;
  }

  .secret-body {
    flex: 1 1 auto;
    gap: 8px;
    min-width: 0;
  }

  .secret-body p {
    margin: 0;
  }

  .secret-row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .secret-value {
    flex: 1 1 auto;
    min-width: 0;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    background: var(--bg);
    font-family: var(--font-mono);
    font-size: 12px;
    overflow-wrap: anywhere;
  }
</style>
