<script lang="ts">
  import { ApiError, team } from '../api';
  import { session } from '../stores/session.svelte';
  import { errorMessage } from '../util';
  import Logo from '../ui/Logo.svelte';

  // A server with members signs in with email and password first; a server without them, and the
  // desktop app, show the access token first. Each form links to the other.
  const serverMode = session.mode === 'server';
  let method = $state<'token' | 'email'>(serverMode && session.accounts ? 'email' : 'token');
  let forgot = $state(false);

  let token = $state('');
  let email = $state('');
  let password = $state('');
  let forgotEmail = $state('');
  let forgotSent = $state(false);
  let busy = $state(false);
  let error = $state('');

  /** The text for a failed sign-in: a wrong password is 401, too many tries are 429. */
  function failureText(err: unknown, wrong: string): string {
    if (err instanceof ApiError && err.status === 401) return wrong;
    if (err instanceof ApiError && err.status === 429) return 'Too many attempts. Wait a few minutes, then try again.';
    return errorMessage(err);
  }

  function showMethod(next: 'token' | 'email'): void {
    method = next;
    forgot = false;
    error = '';
  }

  async function submitToken(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!token || busy) return;
    busy = true;
    error = '';
    try {
      await session.login(token);
    } catch (err) {
      error = failureText(err, 'That access token is not correct.');
    } finally {
      busy = false;
    }
  }

  async function submitEmail(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!email || !password || busy) return;
    busy = true;
    error = '';
    try {
      await session.signIn(email.trim(), password);
    } catch (err) {
      error = failureText(err, 'Wrong email or password.');
    } finally {
      busy = false;
    }
  }

  async function sendReset(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!forgotEmail.trim() || busy) return;
    busy = true;
    error = '';
    try {
      await team.forgotPassword(forgotEmail.trim());
      forgotSent = true;
    } catch (err) {
      error = failureText(err, '');
    } finally {
      busy = false;
    }
  }
</script>

<main class="login">
  <div class="form">
    <span class="mark"><Logo size={40} /></span>
    <h1>Otake</h1>

    {#if session.notice}
      <p class="notice notice-ok" role="status">{session.notice}</p>
    {/if}

    {#if forgot}
      <form class="stack" aria-labelledby="forgot-title" onsubmit={sendReset}>
        <h2 id="forgot-title" class="sub-title">Reset your password</h2>
        <p class="muted">Enter the email of your account. A link to choose a new password is mailed to it.</p>
        <label class="field">
          <span>Email</span>
          <input
            class="input"
            type="email"
            name="email"
            autocomplete="username"
            autocapitalize="off"
            spellcheck="false"
            required
            bind:value={forgotEmail}
          />
        </label>
        {#if forgotSent}
          <p class="notice" role="status">If that address has an account, a mail with a link is on its way.</p>
        {/if}
        {#if error}
          <p class="notice notice-error" role="alert">{error}</p>
        {/if}
        <button class="btn btn-primary" type="submit" disabled={busy || forgotEmail.trim() === ''} aria-busy={busy}>
          {#if busy}<span class="spinner"></span>{/if} Send link
        </button>
        <button class="link-btn" type="button" onclick={() => showMethod('email')}>Back to sign in</button>
      </form>
    {:else if method === 'email'}
      <form class="stack" aria-label="Sign in" onsubmit={submitEmail}>
        <p class="muted">Sign in with the email and password of your account.</p>
        <label class="field">
          <span>Email</span>
          <input
            class="input"
            type="email"
            name="email"
            autocomplete="username"
            autocapitalize="off"
            spellcheck="false"
            required
            bind:value={email}
          />
        </label>
        <label class="field">
          <span>Password</span>
          <input class="input" type="password" name="password" autocomplete="current-password" required bind:value={password} />
        </label>
        {#if error}
          <p class="notice notice-error" role="alert">{error}</p>
        {/if}
        <button class="btn btn-primary" type="submit" disabled={busy || email === '' || password === ''} aria-busy={busy}>
          {#if busy}<span class="spinner"></span>{/if} Sign in
        </button>
        <div class="links">
          <button
            class="link-btn"
            type="button"
            onclick={() => {
              forgot = true;
              forgotEmail = email;
              forgotSent = false;
              error = '';
            }}
          >
            Forgot password?
          </button>
          <button class="link-btn" type="button" onclick={() => showMethod('token')}>Use an access token instead</button>
        </div>
      </form>
    {:else}
      <form class="stack" aria-label="Sign in" onsubmit={submitToken}>
        {#if serverMode}
          <p class="muted">
            This Otake runs as a server. Sign in with an access token: the admin token made with
            <code>otake server init</code>, or a token an administrator created for you under Settings.
          </p>
        {:else}
          <p class="muted">Enter the access token of this Otake to continue.</p>
        {/if}
        <label class="field">
          <span>Access token</span>
          <input class="input" type="password" bind:value={token} autocomplete="off" />
        </label>
        {#if error}
          <p class="notice notice-error" role="alert">{error}</p>
        {/if}
        <button class="btn btn-primary" type="submit" disabled={busy || token === ''} aria-busy={busy}>
          {#if busy}<span class="spinner"></span>{/if} Sign in
        </button>
        {#if serverMode}
          <div class="links">
            <button class="link-btn" type="button" onclick={() => showMethod('email')}>Sign in with email</button>
          </div>
        {/if}
      </form>
    {/if}
  </div>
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

  .stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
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

  .sub-title {
    margin: 0;
    font-size: 16px;
    font-weight: 500;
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

  .stack .input {
    width: 100%;
    height: 36px;
  }

  .stack .btn {
    width: 100%;
    height: 36px;
    margin-top: 4px;
  }

  .links {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 8px 16px;
    font-size: 13px;
  }

  .link-btn {
    padding: 2px 0;
    border: 0;
    background: transparent;
    color: var(--text);
    font: inherit;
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
</style>
