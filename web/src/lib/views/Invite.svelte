<script lang="ts">
  import { onMount } from 'svelte';
  import { ApiError, team, type InvitePreview } from '../api';
  import { session } from '../stores/session.svelte';
  import { errorMessage } from '../util';
  import Logo from '../ui/Logo.svelte';

  let { code }: { code: string } = $props();

  const ROLE_TEXT = { editor: 'Editor: can read and change', viewer: 'Viewer: can read' } as const;
  const GONE = 'This invitation is no longer valid. Ask for a new one.';

  let invite = $state<InvitePreview | null>(null);
  let loadError = $state('');
  let name = $state('');
  let password = $state('');
  // True from the submit until the app takes the page: no second join.
  let busy = $state(false);
  let error = $state('');

  onMount(() => {
    void load();
  });

  async function load(): Promise<void> {
    try {
      invite = await team.invitePreview(code);
    } catch (err) {
      loadError = err instanceof ApiError && err.status === 404 ? GONE : errorMessage(err);
    }
  }

  async function join(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (!invite || busy) return;
    busy = true;
    error = '';
    try {
      await team.acceptInvite(code, invite.known ? {} : { name: name.trim(), password });
      await session.joined(invite.workspace_id);
    } catch (err) {
      error = err instanceof ApiError && err.status === 404 ? GONE : errorMessage(err);
      busy = false;
    }
  }
</script>

<main class="invite">
  {#if invite}
    <form class="form" aria-labelledby="invite-title" aria-busy={busy} onsubmit={join}>
      <span class="mark"><Logo size={40} /></span>
      <h1 id="invite-title">You are invited to {invite.workspace}</h1>
      <dl class="kv">
        <dt>Email</dt>
        <dd>{invite.email}</dd>
        <dt>Role</dt>
        <dd>{ROLE_TEXT[invite.role]}</dd>
      </dl>

      {#if !invite.known}
        <label class="field">
          <span>Name</span>
          <input
            class="input"
            name="name"
            autocomplete="name"
            enterkeyhint="next"
            required
            bind:value={name}
          />
        </label>
        <input
          class="sr-only"
          type="email"
          name="email"
          autocomplete="username"
          value={invite.email}
          readonly
          tabindex="-1"
          aria-hidden="true"
        />
        <label class="field">
          <span>Password</span>
          <input
            class="input"
            type="password"
            name="new-password"
            autocomplete="new-password"
            minlength="10"
            maxlength="200"
            required
            aria-describedby="invite-password-hint"
            bind:value={password}
            enterkeyhint="done"
          />
          <span id="invite-password-hint" class="hint">At least 10 characters.</span>
        </label>
      {/if}

      {#if error}
        <p class="notice notice-error" role="alert">{error}</p>
      {/if}

      <button
        class="btn btn-primary"
        type="submit"
        disabled={busy || (!invite.known && (name.trim() === '' || password.length < 10))}
        aria-busy={busy}
      >
        {#if busy}<span class="spinner"></span>{/if}
        {invite.known ? `Join ${invite.workspace}` : 'Join'}
      </button>
    </form>
  {:else if loadError}
    <div class="form">
      <span class="mark"><Logo size={40} /></span>
      <h1>Otake</h1>
      <p class="notice notice-error" role="alert">{loadError}</p>
    </div>
  {:else}
    <p class="muted"><span class="spinner"></span> Reading the invitation…</p>
  {/if}
</main>

<style>
  /* Centred with auto margins: a page taller than the window (with the keyboard up) scrolls from its top. */
  .invite {
    height: 100%;
    display: flex;
    padding: max(24px, env(safe-area-inset-top)) max(24px, env(safe-area-inset-right))
      max(24px, env(safe-area-inset-bottom)) max(24px, env(safe-area-inset-left));
    overflow: auto;
  }

  .invite > * {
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
    overflow-wrap: anywhere;
  }

  p {
    margin: 0;
    font-size: 14px;
  }

  .kv {
    font-size: 14px;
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
