<script lang="ts">
  import { onMount } from 'svelte';
  import { ApiError, team } from '../api';
  import { session } from '../stores/session.svelte';
  import { errorMessage } from '../util';
  import Logo from '../ui/Logo.svelte';

  let { code }: { code: string } = $props();

  const GONE = 'This link is no longer valid. Ask for a new one.';

  let email = $state<string | null>(null);
  let loadError = $state('');
  let password = $state('');
  let busy = $state(false);
  let error = $state('');

  onMount(() => {
    void load();
  });

  async function load(): Promise<void> {
    try {
      email = (await team.resetPreview(code)).email;
    } catch (err) {
      loadError = err instanceof ApiError && err.status === 404 ? GONE : errorMessage(err);
    }
  }

  async function change(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = '';
    try {
      await team.resetPassword(code, password);
      session.passwordChanged();
    } catch (err) {
      error = err instanceof ApiError && err.status === 404 ? GONE : errorMessage(err);
      busy = false;
    }
  }
</script>

<main class="reset">
  {#if email !== null}
    <form class="form" aria-labelledby="reset-title" aria-busy={busy} onsubmit={change}>
      <span class="mark"><Logo size={40} /></span>
      <h1 id="reset-title">Choose a new password</h1>
      <p class="muted">For the account <strong>{email}</strong>.</p>

      <input
        class="sr-only"
        type="email"
        name="email"
        autocomplete="username"
        value={email}
        readonly
        tabindex="-1"
        aria-hidden="true"
      />
      <label class="field">
        <span>New password</span>
        <input
          class="input"
          type="password"
          name="new-password"
          autocomplete="new-password"
          minlength="10"
          maxlength="200"
          required
          aria-describedby="reset-password-hint"
          bind:value={password}
          enterkeyhint="done"
        />
        <span id="reset-password-hint" class="hint">At least 10 characters.</span>
      </label>

      {#if error}
        <p class="notice notice-error" role="alert">{error}</p>
      {/if}

      <button class="btn btn-primary" type="submit" disabled={busy || password.length < 10} aria-busy={busy}>
        {#if busy}<span class="spinner"></span>{/if} Change password
      </button>
    </form>
  {:else if loadError}
    <div class="form">
      <span class="mark"><Logo size={40} /></span>
      <h1>Otake</h1>
      <p class="notice notice-error" role="alert">{loadError}</p>
    </div>
  {:else}
    <p class="muted"><span class="spinner"></span> Reading the link…</p>
  {/if}
</main>

<style>
  /* Centred with auto margins: a page taller than the window (with the keyboard up) scrolls from its top. */
  .reset {
    height: 100%;
    display: flex;
    padding: max(24px, env(safe-area-inset-top)) max(24px, env(safe-area-inset-right))
      max(24px, env(safe-area-inset-bottom)) max(24px, env(safe-area-inset-left));
    overflow: auto;
  }

  .reset > * {
    margin: auto;
  }

  .form {
    width: min(360px, 100%);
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
    overflow-wrap: anywhere;
  }

  .hint {
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-muted);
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

  /* A touch screen: the fields and the button are as tall as a fingertip needs. */
  @media (pointer: coarse) {
    .form .input,
    .form .btn {
      height: var(--target-size);
    }
  }
</style>
