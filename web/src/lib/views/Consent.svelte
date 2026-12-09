<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type OAuthAccess, type OAuthRequest } from '../api';
  import { errorMessage } from '../util';
  import Logo from '../ui/Logo.svelte';

  // The access levels an app can be given, lowest first.
  const LEVELS: { value: OAuthAccess; label: string; help: string }[] = [
    { value: 'read', label: 'Read only', help: 'Search and read notes and files.' },
    { value: 'write', label: 'Read and write', help: 'Also create, edit, move and delete notes and files, and create workspaces.' },
    { value: 'admin', label: 'Full', help: 'Also change settings.' },
  ];
  const RANK: Record<OAuthAccess, number> = { read: 0, write: 1, admin: 2 };

  // The raw query string of the address, exactly as the app sent it: the server checks it.
  const query = window.location.search.slice(1);

  let app = $state<OAuthRequest | null>(null);
  let loadError = $state('');
  let access = $state<OAuthAccess>('read');
  // True while a decision is sent and until the browser leaves for the app: no second post.
  let busy = $state(false);
  let error = $state('');

  const choices = $derived.by(() => {
    const max = app?.max;
    return max ? LEVELS.filter((level) => RANK[level.value] <= RANK[max]) : [];
  });

  onMount(() => {
    void load();
  });

  async function load(): Promise<void> {
    try {
      const answer = await api.oauthRequest(query);
      if ('redirect' in answer) {
        busy = true;
        location.assign(answer.redirect);
        return;
      }
      // Preselect what the app asked for, capped at the most it may have.
      access = RANK[answer.requested] <= RANK[answer.max] ? answer.requested : answer.max;
      app = answer;
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  async function decide(approve: boolean): Promise<void> {
    if (busy) return;
    busy = true;
    error = '';
    try {
      const answer = await api.oauthDecision(query, approve, access);
      location.assign(answer.redirect);
    } catch (err) {
      error = errorMessage(err);
      busy = false;
    }
  }

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    void decide(true);
  }
</script>

<main class="consent">
  {#if app}
    <form class="form" aria-labelledby="consent-title" aria-busy={busy} onsubmit={submit}>
      <span class="mark"><Logo size={40} /></span>
      <h1 id="consent-title">Connect {app.client_name} to Otake?</h1>
      <p class="muted">After you allow it, your browser goes back to <strong>{app.redirect_host}</strong>.</p>
      {#if app.loopback}
        <p class="notice notice-warn">
          That address is a program on this computer. Allow only if you started this yourself.
        </p>
      {/if}

      <fieldset class="access" disabled={busy}>
        <legend>Access</legend>
        {#each choices as level (level.value)}
          <label class="choice">
            <input type="radio" name="access" value={level.value} bind:group={access} />
            <span class="choice-text">
              <span class="choice-label">{level.label}</span>
              <span class="choice-help">{level.help}</span>
            </span>
          </label>
        {/each}
      </fieldset>

      <p class="muted">You can disconnect it later in Settings, Tokens.</p>
      {#if error}
        <p class="notice notice-error" role="alert">{error}</p>
      {/if}
      <div class="actions">
        <button class="btn" type="button" disabled={busy} onclick={() => void decide(false)}>Deny</button>
        <button class="btn btn-primary" type="submit" disabled={busy}>
          {#if busy}<span class="spinner"></span>{/if} Allow
        </button>
      </div>
    </form>
  {:else if loadError}
    <div class="form">
      <span class="mark"><Logo size={40} /></span>
      <h1>Otake</h1>
      <p class="notice notice-error" role="alert">{loadError}</p>
    </div>
  {:else}
    <p class="muted"><span class="spinner"></span> Reading the request…</p>
  {/if}
</main>

<style>
  /* Centred with auto margins: a page taller than the window (with the keyboard up) scrolls from its top. */
  .consent {
    height: 100%;
    display: flex;
    padding: max(24px, env(safe-area-inset-top)) max(24px, env(safe-area-inset-right))
      max(24px, env(safe-area-inset-bottom)) max(24px, env(safe-area-inset-left));
    overflow: auto;
  }

  .consent > * {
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
    overflow-wrap: anywhere;
  }

  .access {
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  legend {
    margin-bottom: 4px;
    padding: 0;
    font-size: 12px;
    font-weight: 500;
    color: var(--text-muted);
  }

  .choice {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    cursor: pointer;
    transition: background var(--transition);
  }

  .choice:hover {
    background: var(--bg-hover);
  }

  .choice:has(input:checked) {
    background: var(--bg-active);
  }

  .choice:has(input:focus-visible) {
    box-shadow: var(--focus-ring);
  }

  .choice input {
    flex: none;
    margin: 3px 0 0;
    accent-color: var(--accent);
  }

  .choice-text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .choice-label {
    font-size: 14px;
    font-weight: 500;
  }

  .choice-help {
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .access:disabled .choice {
    cursor: default;
    opacity: 0.6;
  }

  .actions {
    display: flex;
    gap: 8px;
    margin-top: 4px;
  }

  .actions .btn {
    flex: 1 1 0;
    height: 36px;
  }

  /* A touch screen: Deny and Allow are as tall as a fingertip needs. */
  @media (pointer: coarse) {
    .actions .btn {
      height: var(--target-size);
    }
  }
</style>
