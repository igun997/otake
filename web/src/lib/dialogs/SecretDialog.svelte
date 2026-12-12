<script lang="ts">
  // The form of a secret of the vault. Its values are written, never read: a field left empty
  // on a secret that exists keeps what it holds.
  import { api, type Secret, type SecretDraft } from '../api';
  import Modal from '../ui/Modal.svelte';
  import { errorMessage } from '../util';

  let { secret, onclose, onsaved }: { secret: Secret | null; onclose: () => void; onsaved: () => void } = $props();

  type Shape = 'login' | 'key';
  // svelte-ignore state_referenced_locally
  const had = new Set(secret?.fields ?? []);
  let shape = $state<Shape>(had.has('value') && !had.has('password') ? 'key' : 'login');
  // svelte-ignore state_referenced_locally
  let name = $state(secret?.name ?? '');
  // svelte-ignore state_referenced_locally
  let note = $state(secret?.note ?? '');
  // svelte-ignore state_referenced_locally
  let sites = $state((secret?.sites ?? []).join('\n'));
  // svelte-ignore state_referenced_locally
  let agents = $state<Secret['agents']>(secret?.agents ?? 'ask');
  let username = $state('');
  let password = $state('');
  let value = $state('');
  let saving = $state(false);
  let error = $state('');

  const kept = (field: string): string => (had.has(field) ? 'Saved. Leave empty to keep it.' : '');

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving) return;
    error = '';
    // Only what was typed is sent; the fields of the other shape are emptied.
    const fields: Record<string, string | null> = {};
    if (shape === 'login') {
      if (username !== '') fields.username = username;
      if (password !== '') fields.password = password;
      if (had.has('value')) fields.value = '';
    } else {
      if (value !== '') fields.value = value;
      if (had.has('username')) fields.username = '';
      if (had.has('password')) fields.password = '';
    }
    const draft: SecretDraft = {
      name: name.trim(),
      note: note.trim(),
      sites: sites
        .split(/[\n,]+/)
        .map((site) => site.trim())
        .filter((site) => site !== ''),
      agents,
      fields,
    };
    saving = true;
    try {
      if (secret) await api.secretUpdate(secret.id, draft);
      else await api.secretCreate(draft);
      onsaved();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      saving = false;
    }
  }
</script>

<Modal open title={secret ? `Change ${secret.name}` : 'Add a secret'} width="md" {onclose}>
  <!-- Not a sign-in of this page: the browser's own password manager is kept out of it. -->
  <form class="stack" autocomplete="off" onsubmit={save}>
    <label class="field">
      <span>Name</span>
      <input
        class="input"
        name="secret-name"
        required
        maxlength="60"
        bind:value={name}
        placeholder="Sales dashboard"
        autocomplete="off"
        aria-describedby="secret-name-hint"
      />
    </label>
    <p id="secret-name-hint" class="field-hint">How you and the agent call it: "sign in with Sales dashboard".</p>

    <div class="segmented" role="group" aria-label="What it holds">
      <label class="segment">
        <input type="radio" name="secret-shape" value="login" bind:group={shape} />
        User name and password
      </label>
      <label class="segment">
        <input type="radio" name="secret-shape" value="key" bind:group={shape} />
        Key or token
      </label>
    </div>

    {#if shape === 'login'}
      <label class="field">
        <span>User name</span>
        <input
          class="input"
          name="secret-user"
          bind:value={username}
          placeholder={kept('username')}
          required={!had.has('username')}
          autocomplete="off"
          autocapitalize="none"
          spellcheck="false"
        />
      </label>
      <label class="field">
        <span>Password</span>
        <input
          class="input"
          type="password"
          name="secret-password"
          bind:value={password}
          placeholder={kept('password')}
          required={!had.has('password')}
          autocomplete="new-password"
        />
      </label>
    {:else}
      <label class="field">
        <span>Key or token</span>
        <input
          class="input"
          type="password"
          name="secret-value"
          bind:value
          placeholder={kept('value')}
          required={!had.has('value')}
          autocomplete="new-password"
        />
      </label>
    {/if}

    <label class="field">
      <span>Sites it is for</span>
      <textarea
        class="input sites"
        name="secret-sites"
        rows="2"
        required
        bind:value={sites}
        placeholder="app.example.com"
        autocapitalize="none"
        autocomplete="off"
        spellcheck="false"
        aria-describedby="secret-sites-hint"
      ></textarea>
    </label>
    <p id="secret-sites-hint" class="field-hint">
      One site on a line. Otake types the secret only into pages of these sites, so a look-alike page cannot get it.
    </p>

    <fieldset class="group">
      <legend>When the agent wants to use it</legend>
      <label class="tick">
        <input type="radio" name="secret-agents" value="ask" bind:group={agents} />
        <span>
          <strong>Ask first</strong>
          <span class="field-hint">The request stops and an admin says yes or no, each time.</span>
        </span>
      </label>
      <label class="tick">
        <input type="radio" name="secret-agents" value="free" bind:group={agents} />
        <span>
          <strong>Use it without asking</strong>
          <span class="field-hint">For sign-ins the agent needs often. Anyone who may ask the agent can have it sign in.</span>
        </span>
      </label>
    </fieldset>

    <label class="field">
      <span>Note (optional)</span>
      <input class="input" name="secret-note" maxlength="200" bind:value={note} placeholder="Whose account it is, when it expires" />
    </label>

    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}

    <div class="dialog-actions">
      <button type="button" class="btn btn-ghost" onclick={onclose}>Cancel</button>
      <button type="submit" class="btn btn-primary" disabled={saving}>{secret ? 'Save changes' : 'Add to the vault'}</button>
    </div>
  </form>
</Modal>

<style>
  .sites {
    font-family: var(--font-mono);
    font-size: 13px;
    resize: vertical;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
    margin: 0;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .group legend {
    padding: 0 6px;
    font-size: 13px;
    font-weight: 600;
  }

  .tick {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    cursor: pointer;
  }

  .tick input {
    flex: none;
    margin-top: 4px;
  }

  .tick > span {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
</style>
