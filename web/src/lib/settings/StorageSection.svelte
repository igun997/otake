<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type StorageKind, type StorageSave, type StorageSettings } from '../api';
  import { toasts } from '../stores/toasts.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { errorMessage, formatBytes } from '../util';
  import CopyBlock from './CopyBlock.svelte';

  const KINDS: { value: StorageKind; label: string }[] = [
    { value: 'local', label: 'Local' },
    { value: 's3', label: 'S3 compatible' },
  ];

  // The fields as typed. The secret key is written only when something is typed.
  let kind = $state<StorageKind>('local');
  let endpoint = $state('');
  let region = $state('auto');
  let bucket = $state('');
  let prefix = $state('');
  let pathStyle = $state(true);
  let accessKey = $state('');
  let secret = $state('');
  let secretSaved = $state(false);
  let corsRule = $state('');
  let maxUpload = $state(0);

  let loadError = $state('');
  // Until the settings are read, the form holds defaults: saving them would overwrite the server's settings.
  let loaded = $state(false);
  let saving = $state(false);
  let saveError = $state('');
  let testing = $state(false);
  let testError = $state('');
  let corsBusy = $state(false);
  let corsNote = $state<{ ok: boolean; text: string } | null>(null);

  onMount(() => {
    void load();
  });

  function show(settings: StorageSettings): void {
    kind = settings.kind;
    endpoint = settings.endpoint;
    region = settings.region;
    bucket = settings.bucket;
    prefix = settings.prefix;
    pathStyle = settings.path_style;
    accessKey = settings.access_key;
    secretSaved = settings.secret_set;
    secret = '';
    corsRule = settings.cors_rule;
    maxUpload = settings.max_upload;
  }

  async function load(): Promise<void> {
    try {
      show(await api.storage());
      loaded = true;
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  function body(): StorageSave {
    return {
      kind,
      endpoint: endpoint.trim(),
      region: region.trim() || 'auto',
      bucket: bucket.trim(),
      prefix: prefix.trim(),
      path_style: pathStyle,
      access_key: accessKey.trim(),
      // Absent keeps the stored secret.
      secret_key: secret === '' ? undefined : secret,
    };
  }

  async function save(): Promise<void> {
    if (saving) return;
    saving = true;
    saveError = '';
    try {
      show(await api.saveStorage(body()));
      // The footer shows the sync state of the workspace: read it again, it may have changed with the kind.
      void workspace.loadStatus().catch((err) => toasts.error(err));
      toasts.show('Storage settings saved.', 'ok');
    } catch (err) {
      // Switching to S3 checks the bucket first: the server passes on what the bucket answered.
      saveError = errorMessage(err);
    } finally {
      saving = false;
    }
  }

  async function test(): Promise<void> {
    if (testing) return;
    testing = true;
    testError = '';
    try {
      await api.testStorage(body());
      toasts.show('Connection works. A test file was written, read back and deleted.', 'ok');
    } catch (err) {
      testError = errorMessage(err);
    } finally {
      testing = false;
    }
  }

  async function setCors(): Promise<void> {
    if (corsBusy) return;
    corsBusy = true;
    corsNote = null;
    try {
      const result = await api.setStorageCors();
      corsNote = result.applied
        ? { ok: true, text: 'The CORS rule is set on the bucket.' }
        : { ok: false, text: result.message ?? 'The bucket did not take the rule. Paste it into its CORS settings.' };
    } catch (err) {
      corsNote = { ok: false, text: errorMessage(err) };
    } finally {
      corsBusy = false;
    }
  }
</script>

<div class="stack">
  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {/if}

  <label class="field">
    <span>Where the files are kept</span>
    <select class="select" bind:value={kind} aria-describedby="storage-kind-hint">
      {#each KINDS as option (option.value)}
        <option value={option.value}>{option.label}</option>
      {/each}
    </select>
  </label>
  <p id="storage-kind-hint" class="field-hint">
    {#if kind === 'local'}
      Files stay in the workspace folders on this server.
    {:else}
      The bucket holds the same files as the workspace folders. Changes are synced both ways.
    {/if}
    {#if maxUpload > 0}
      A file may be up to {formatBytes(maxUpload)}.
    {/if}
  </p>

  {#if kind === 's3'}
    <label class="field">
      <span>Endpoint</span>
      <input
        class="input"
        type="url"
        bind:value={endpoint}
        autocomplete="off"
        spellcheck="false"
        autocapitalize="off"
        placeholder="https://<account id>.r2.cloudflarestorage.com"
        aria-describedby="endpoint-hint"
      />
    </label>
    <p id="endpoint-hint" class="field-hint">
      For Cloudflare R2, use https://&lt;account id&gt;.r2.cloudflarestorage.com with region auto and path-style
      addresses on. Any S3-compatible store works the same way.
    </p>

    <div class="pair">
      <label class="field">
        <span>Region</span>
        <input
          class="input"
          bind:value={region}
          autocomplete="off"
          spellcheck="false"
          autocapitalize="off"
          placeholder="auto"
        />
      </label>
      <label class="field">
        <span>Bucket</span>
        <input class="input" bind:value={bucket} autocomplete="off" spellcheck="false" autocapitalize="off" />
      </label>
    </div>

    <label class="field">
      <span>Prefix</span>
      <input
        class="input"
        bind:value={prefix}
        autocomplete="off"
        spellcheck="false"
        autocapitalize="off"
        placeholder="Optional"
        aria-describedby="prefix-hint"
      />
    </label>
    <p id="prefix-hint" class="field-hint">
      Files go under this folder in the bucket, then the workspace id. Empty: the root of the bucket.
    </p>

    <div class="pair">
      <label class="field">
        <span>Access key ID</span>
        <input class="input" bind:value={accessKey} autocomplete="off" spellcheck="false" autocapitalize="off" />
      </label>
      <label class="field">
        <span>Secret access key</span>
        <input
          class="input"
          type="password"
          bind:value={secret}
          autocomplete="new-password"
          placeholder={secretSaved ? 'Saved. Leave empty to keep it.' : ''}
        />
      </label>
    </div>

    <label class="check">
      <input type="checkbox" bind:checked={pathStyle} />
      <span>Path-style addresses</span>
    </label>
    <p class="field-hint">Keep this on for Cloudflare R2 and MinIO.</p>
  {/if}

  {#if saveError}
    <p class="notice notice-error" role="alert">{saveError}</p>
  {/if}
  <div>
    <button type="button" class="btn btn-primary" onclick={save} disabled={saving || !loaded} aria-busy={saving}>
      {#if saving}<span class="spinner"></span>{/if} Save storage settings
    </button>
  </div>

  {#if kind === 's3'}
    <div class="block">
      {#if testError}
        <p class="notice notice-error" role="alert">{testError}</p>
      {/if}
      <div>
        <button type="button" class="btn" onclick={test} disabled={testing || !loaded} aria-busy={testing}>
          {#if testing}<span class="spinner"></span>{/if} Test connection
        </button>
      </div>
    </div>

    <div class="block">
      <h4 class="sub-title">Browser uploads</h4>
      <p class="field-hint">
        Uploads go straight from the browser to the bucket, so the bucket must accept them from this address. Paste this
        rule into its CORS settings, or let Otake set it. It uses the saved settings.
      </p>
      {#if corsRule}
        <CopyBlock label="CORS rule" text={corsRule} />
      {/if}
      {#if corsNote}
        <p class="notice {corsNote.ok ? 'notice-ok' : 'notice-warn'}" role="status">{corsNote.text}</p>
      {/if}
      <div>
        <button type="button" class="btn" onclick={setCors} disabled={corsBusy} aria-busy={corsBusy}>
          {#if corsBusy}<span class="spinner"></span>{/if} Set it on the bucket
        </button>
      </div>
    </div>
  {/if}
</div>

<style>
  .pair {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
    min-width: 0;
  }

  .block {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-top: 12px;
    border-top: 1px solid var(--border);
  }

  .sub-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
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
