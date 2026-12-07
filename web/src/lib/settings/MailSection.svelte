<script lang="ts">
  import { onMount } from 'svelte';
  import { team, type MailSave, type MailSecurity, type MailSettings } from '../api';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../util';

  const SECURITY: { value: MailSecurity; label: string }[] = [
    { value: 'starttls', label: 'STARTTLS' },
    { value: 'tls', label: 'TLS' },
    { value: 'none', label: 'None' },
  ];

  // The fields as typed. The password is written only when something is typed or the saved one is removed.
  let host = $state('');
  let port = $state(587);
  let security = $state<MailSecurity>('starttls');
  let username = $state('');
  let from = $state('');
  let fromName = $state('');
  let publicUrl = $state('');
  let passwordSaved = $state(false);
  let password = $state('');
  let removePassword = $state(false);
  let configured = $state(false);

  let loadError = $state('');
  let saving = $state(false);
  let saveError = $state('');
  let testTo = $state('');
  let testing = $state(false);
  let testError = $state('');

  onMount(() => {
    void load();
  });

  function show(settings: MailSettings): void {
    host = settings.host;
    port = settings.port;
    security = settings.security;
    username = settings.username;
    from = settings.from;
    fromName = settings.from_name;
    publicUrl = settings.public_url;
    passwordSaved = settings.password_set;
    configured = settings.configured;
    password = '';
    removePassword = false;
  }

  async function load(): Promise<void> {
    try {
      show(await team.mail());
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  async function save(): Promise<void> {
    if (saving) return;
    saving = true;
    saveError = '';
    const body: MailSave = {
      host: host.trim(),
      port: Number(port),
      security,
      username: username.trim(),
      from: from.trim(),
      from_name: fromName.trim(),
      public_url: publicUrl.trim(),
      // Absent keeps the saved password; "" removes it.
      password: removePassword ? '' : password === '' ? undefined : password,
    };
    try {
      show(await team.saveMail(body));
      toasts.show('Mail settings saved.', 'ok');
    } catch (err) {
      saveError = errorMessage(err);
    } finally {
      saving = false;
    }
  }

  async function sendTest(): Promise<void> {
    const to = testTo.trim();
    if (!to || testing) return;
    testing = true;
    testError = '';
    try {
      await team.testMail(to);
      toasts.show(`Test mail sent to ${to}.`, 'ok');
    } catch (err) {
      // The server passes on what the mail server answered: show that text as it is.
      testError = errorMessage(err);
    } finally {
      testing = false;
    }
  }
</script>

<div class="stack">
  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {/if}

  {#if !configured}
    <p class="field-hint">Without mail, invitations give you a link to pass on yourself.</p>
  {/if}

  <div class="grid">
    <label class="field">
      <span>SMTP host</span>
      <input class="input" bind:value={host} autocomplete="off" spellcheck="false" placeholder="smtp.example.com" />
    </label>
    <label class="field">
      <span>Port</span>
      <input class="input" type="number" min="1" max="65535" bind:value={port} />
    </label>
  </div>

  <label class="field">
    <span>Security</span>
    <select class="select" bind:value={security}>
      {#each SECURITY as option (option.value)}
        <option value={option.value}>{option.label}</option>
      {/each}
    </select>
  </label>

  <label class="field">
    <span>Username</span>
    <input class="input" bind:value={username} autocomplete="off" spellcheck="false" autocapitalize="off" />
  </label>

  <label class="field">
    <span>Password</span>
    <input
      class="input"
      type="password"
      bind:value={password}
      autocomplete="new-password"
      disabled={removePassword}
      placeholder={passwordSaved ? 'Saved. Leave empty to keep it.' : ''}
    />
  </label>
  {#if passwordSaved}
    <label class="check">
      <input type="checkbox" bind:checked={removePassword} />
      <span>Remove the saved password</span>
    </label>
  {/if}

  <label class="field">
    <span>From address</span>
    <input class="input" type="email" bind:value={from} autocomplete="off" spellcheck="false" autocapitalize="off" />
  </label>

  <label class="field">
    <span>From name</span>
    <input class="input" bind:value={fromName} autocomplete="off" />
  </label>

  <label class="field">
    <span>Public address</span>
    <input
      class="input"
      type="url"
      bind:value={publicUrl}
      autocomplete="off"
      spellcheck="false"
      placeholder="https://otake.example"
      aria-describedby="public-address-hint"
    />
    <span id="public-address-hint" class="field-hint">
      The address the links in mails use. Empty: the address of the request that caused the mail.
    </span>
  </label>

  {#if saveError}
    <p class="notice notice-error" role="alert">{saveError}</p>
  {/if}
  <div>
    <button type="button" class="btn btn-primary" onclick={save} disabled={saving} aria-busy={saving}>
      {#if saving}<span class="spinner"></span>{/if} Save mail settings
    </button>
  </div>

  <div class="test">
    <label class="field">
      <span>Send a test mail to</span>
      <input class="input" type="email" bind:value={testTo} autocomplete="off" spellcheck="false" autocapitalize="off" />
    </label>
    {#if testError}
      <p class="notice notice-error" role="alert">{testError}</p>
    {/if}
    <div>
      <button type="button" class="btn" onclick={sendTest} disabled={testing || testTo.trim() === ''} aria-busy={testing}>
        {#if testing}<span class="spinner"></span>{/if} Send test mail
      </button>
    </div>
  </div>
</div>

<style>
  .grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 120px;
    gap: 12px;
    min-width: 0;
  }

  .test {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 14px;
  }

  .check input {
    margin: 0;
    accent-color: var(--accent);
  }
</style>
