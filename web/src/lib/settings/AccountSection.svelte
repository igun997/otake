<script lang="ts">
  import { onMount } from 'svelte';
  import { ApiError, team, type Account, type MemberRole } from '../api';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../util';

  const ROLE_LABELS: Record<MemberRole, string> = { editor: 'Editor', viewer: 'Viewer' };

  let account = $state<Account | null>(null);
  let loadError = $state('');

  let name = $state('');
  let savingName = $state(false);
  let nameError = $state('');

  let current = $state('');
  let next = $state('');
  let savingPassword = $state(false);
  let passwordError = $state('');

  onMount(() => {
    void load();
  });

  async function load(): Promise<void> {
    try {
      const fresh = await team.account();
      account = fresh;
      name = fresh.user.name;
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  async function saveName(): Promise<void> {
    const trimmed = name.trim();
    if (!trimmed || savingName) return;
    savingName = true;
    nameError = '';
    try {
      const me = await team.saveAccount({ name: trimmed });
      session.user = me;
      await load();
      toasts.show('Name saved.', 'ok');
    } catch (err) {
      nameError = errorMessage(err);
    } finally {
      savingName = false;
    }
  }

  async function savePassword(): Promise<void> {
    if (savingPassword || current === '' || next.length < 10) return;
    savingPassword = true;
    passwordError = '';
    try {
      await team.saveAccount({ password: { current, new: next } });
      current = '';
      next = '';
      toasts.show('Password changed.', 'ok');
    } catch (err) {
      // A wrong current password is 401: the server's text says so.
      passwordError = err instanceof ApiError && err.status === 401 ? 'The current password is not correct.' : errorMessage(err);
    } finally {
      savingPassword = false;
    }
  }

  async function setNotify(workspace: string, notify: boolean): Promise<void> {
    try {
      await team.setNotify(workspace, notify);
      await load();
    } catch (err) {
      toasts.error(err);
      await load();
    }
  }
</script>

<div class="stack">
  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {/if}

  {#if account}
    <dl class="kv">
      <dt>Signed in as</dt>
      <dd>{account.user.email}</dd>
    </dl>

    <div class="block">
      <div class="row">
        <label class="field grow">
          <span>Name</span>
          <input class="input" bind:value={name} autocomplete="name" />
        </label>
        <button type="button" class="btn" onclick={saveName} disabled={savingName || name.trim() === ''} aria-busy={savingName}>
          Save name
        </button>
      </div>
      {#if nameError}
        <p class="notice notice-error" role="alert">{nameError}</p>
      {/if}
    </div>

    <div class="block">
      <h4 class="block-title" id="account-password">Change password</h4>
      <label class="field">
        <span>Current password</span>
        <input class="input" type="password" bind:value={current} autocomplete="current-password" />
      </label>
      <label class="field">
        <span>New password</span>
        <input
          class="input"
          type="password"
          bind:value={next}
          autocomplete="new-password"
          minlength="10"
          maxlength="200"
          aria-describedby="new-password-hint"
        />
        <span id="new-password-hint" class="field-hint">At least 10 characters.</span>
      </label>
      {#if passwordError}
        <p class="notice notice-error" role="alert">{passwordError}</p>
      {/if}
      <div>
        <button
          type="button"
          class="btn"
          onclick={savePassword}
          disabled={savingPassword || current === '' || next.length < 10}
          aria-busy={savingPassword}
        >
          Change password
        </button>
      </div>
    </div>

    <div class="block">
      <h4 class="block-title" id="account-workspaces">Workspaces</h4>
      <ul class="rows" aria-labelledby="account-workspaces">
        {#each account.workspaces as item (item.id)}
          <li class="ws">
            <span class="who">
              <span class="name">{item.name}</span>
              <span class="meta">{ROLE_LABELS[item.role]}</span>
            </span>
            <label class="notify">
              <span class="notify-text">Mail me a summary of changes</span>
              <span class="switch">
                <input
                  type="checkbox"
                  role="switch"
                  aria-label="Mail me a summary of changes in {item.name}"
                  checked={item.notify}
                  onchange={(e) => void setNotify(item.id, e.currentTarget.checked)}
                />
              </span>
            </label>
          </li>
        {:else}
          <li class="muted">You are in no workspace yet.</li>
        {/each}
      </ul>
    </div>
  {:else if !loadError}
    <p class="field-hint"><span class="spinner"></span> Loading your account…</p>
  {/if}
</div>

<style>
  .block {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .block-title {
    margin: 0;
    font-size: 14px;
    font-weight: 500;
    color: var(--text-muted);
  }

  .row {
    display: flex;
    align-items: flex-end;
    gap: 8px;
  }

  .grow {
    flex: 1 1 auto;
  }

  .ws {
    flex-wrap: wrap;
  }

  .who {
    display: flex;
    flex: 1 1 160px;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .name {
    font-size: 14px;
    font-weight: 500;
  }

  .meta {
    font-size: 12px;
    color: var(--text-muted);
  }

  .notify {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 14px;
  }

  .notify-text {
    color: var(--text-muted);
    white-space: nowrap;
  }
</style>
