<script lang="ts">
  import { ApiError } from '../api';
  import { session } from '../stores/session.svelte';
  import { errorMessage } from '../util';
  import Logo from '../ui/Logo.svelte';

  let token = $state('');
  let busy = $state(false);
  let error = $state('');

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!token || busy) return;
    busy = true;
    error = '';
    try {
      await session.login(token);
    } catch (err) {
      error = err instanceof ApiError && err.status === 401 ? 'That access token is not correct.' : errorMessage(err);
    } finally {
      busy = false;
    }
  }
</script>

<main class="login">
  <form class="card" onsubmit={submit}>
    <span class="mark"><Logo size={44} /></span>
    <h1>Otake</h1>
    <p class="muted">Enter the access token of this server to continue.</p>
    <label class="field">
      <span>Access token</span>
      <!-- svelte-ignore a11y_autofocus: the token is the only input on this page -->
      <input class="input" type="password" bind:value={token} autocomplete="current-password" autofocus />
    </label>
    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}
    <button class="btn btn-primary" type="submit" disabled={busy || token === ''}>
      {#if busy}<span class="spinner"></span>{/if} Sign in
    </button>
  </form>
</main>

<style>
  .login {
    height: 100%;
    display: grid;
    place-items: center;
    padding: 16px;
  }

  .card {
    width: min(380px, 100%);
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 26px 26px 22px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--bg-elev);
    box-shadow: var(--shadow);
  }

  .card h1 {
    font-size: 22px;
  }

  .mark {
    display: flex;
    color: var(--accent);
  }

  .card .btn {
    align-self: flex-end;
    height: 32px;
    padding: 0 16px;
  }
</style>
