<script lang="ts">
  // The vault of the workspace: the passwords and keys the agent signs in with. A value is
  // written here and never shown again, to a person or to the agent: Otake types it into the
  // sites it is for.
  import { onMount } from 'svelte';
  import { KeyRound, Plus } from '@lucide/svelte';
  import { api, type Secret } from '../api';
  import SecretDialog from '../dialogs/SecretDialog.svelte';
  import { prompts } from '../stores/prompts.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage, relativeTime } from '../util';

  let secrets = $state<Secret[] | null>(null);
  let loadError = $state('');
  /** The secret whose form is open, `new` for a fresh one, or null. */
  let editing = $state<Secret | 'new' | null>(null);

  async function load(): Promise<void> {
    try {
      secrets = await api.vault();
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  onMount(() => {
    void load();
  });

  async function remove(secret: Secret): Promise<void> {
    const ok = await prompts.confirm({
      title: `Remove ${secret.name}?`,
      message: 'The agent can no longer sign in with it. Schedules that use it stop and wait for you.',
      okLabel: 'Remove',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.secretRemove(secret.id);
      await load();
    } catch (err) {
      toasts.error(err);
    }
  }

  /** What a secret holds, in words. */
  function holds(secret: Secret): string {
    const has = (field: string): boolean => secret.fields.includes(field);
    if (has('username') && has('password')) return 'User name and password';
    if (has('password')) return 'Password';
    if (has('value')) return 'Key';
    if (has('username')) return 'User name';
    return 'Empty';
  }
</script>

<div class="stack">
  <p class="field-hint">
    Passwords and keys the agent of this workspace signs in with. Each is kept sealed on this Otake and typed only
    into the sites you name. Nobody can read one back: not you, not the agent, not the chat model.
  </p>

  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {:else if secrets === null}
    <p class="field-hint"><span class="spinner"></span> Loading…</p>
  {:else}
    {#if secrets.length === 0}
      <div class="none">
        <KeyRound size={20} aria-hidden="true" />
        <p>The vault is empty.</p>
        <p class="field-hint">Add the sign-in of a site, and the agent can work there for you.</p>
      </div>
    {:else}
      <ul class="rows secrets">
        {#each secrets as secret (secret.id)}
          <li class="secret">
            <div class="secret-main">
              <span class="secret-name">{secret.name}</span>
              <span class="field-hint">
                {holds(secret)} for {secret.sites.join(', ')}
                {#if secret.used}· used {relativeTime(secret.used)}{/if}
              </span>
              {#if secret.note}<span class="field-hint">{secret.note}</span>{/if}
            </div>
            <span class="chip {secret.agents === 'free' ? 'chip-accent' : ''}">
              {secret.agents === 'free' ? 'Used without asking' : 'Asks first'}
            </span>
            <div class="secret-actions">
              <button type="button" class="btn btn-sm" onclick={() => (editing = secret)}>Change</button>
              <button type="button" class="btn btn-sm btn-ghost danger-text" onclick={() => remove(secret)}>Remove</button>
            </div>
          </li>
        {/each}
      </ul>
    {/if}
    <div>
      <button type="button" class="btn" onclick={() => (editing = 'new')}>
        <Plus size={16} aria-hidden="true" /> Add a secret
      </button>
    </div>
  {/if}
</div>

{#if editing !== null}
  {#key editing === 'new' ? 'new' : editing.id}
    <SecretDialog
      secret={editing === 'new' ? null : editing}
      onclose={() => (editing = null)}
      onsaved={() => {
        editing = null;
        void load();
      }}
    />
  {/key}
{/if}

<style>
  .secrets {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .secret {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    padding: 10px 12px;
  }

  .secret-main {
    display: flex;
    flex: 1 1 240px;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .secret-name {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .secret-actions {
    display: flex;
    gap: 6px;
  }

  .none {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    padding: 16px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius);
    color: var(--text-muted);
  }

  .none p {
    margin: 0;
  }

  .none p:first-of-type {
    color: var(--text);
  }
</style>
