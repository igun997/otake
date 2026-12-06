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
  <form class="form" onsubmit={submit}>
    <span class="mark"><Logo size={40} /></span>
    <h1>Otake</h1>
    {#if session.mode === 'server'}
      <p class="muted">
        This Otake runs as a server. Sign in with an access token, not a password: the admin token made with
        <code>otake server init</code>, or a token an administrator created for you under Settings.
      </p>
    {:else}
      <p class="muted">Enter the access token of this Otake to continue.</p>
    {/if}
    <label class="field">
      <span>Access token</span>
      <!-- svelte-ignore a11y_autofocus: the token is the only input on this page -->
      <input class="input" type="password" bind:value={token} autocomplete="off" autofocus />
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
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    overflow: auto;
  }

  .form {
    width: min(320px, 100%);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .mark {
    display: flex;
    color: var(--text);
  }

  h1 {
    margin: 4px 0 0;
    font-size: 22px;
    font-weight: 600;
    line-height: 1.3;
  }

  p {
    margin: 0;
    font-size: 14px;
  }

  code {
    font-family: var(--font-mono);
    font-size: 85%;
  }

  .form .input {
    width: 100%;
    height: 36px;
  }

  .form .btn {
    width: 100%;
    height: 36px;
    margin-top: 4px;
  }
</style>
