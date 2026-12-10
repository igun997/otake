<script lang="ts">
  import { api } from '../api';
  import { session } from '../stores/session.svelte';
  import PluginStatusLine from '../plugins/PluginStatusLine.svelte';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { basename, formatTime } from '../util';

  // A line shows only when it has something to say: an engine that is ready and an index that
  // is complete are the normal state, and say nothing.
  const adapter = $derived(workspace.status?.adapter ?? null);
  const engineDown = $derived(adapter !== null && adapter.state !== 'ready');
  const engineLabel = $derived(
    adapter?.state === 'starting' ? 'Knowledge engine starting' : 'Knowledge engine stopped',
  );
  const index = $derived(workspace.status?.index ?? null);
  const indexBehind = $derived(
    index !== null && (index.running || index.failed > 0 || index.indexed < index.total),
  );
  const mediaBusy = $derived(
    Boolean(workspace.status && (workspace.status.media.queued > 0 || workspace.status.media.processing)),
  );

  const remote = $derived(workspace.remote);
  const syncDot = $derived(
    remote?.state === 'error' ? 'unavailable' : remote?.state === 'idle' && remote.pending === 0 ? 'ready' : 'starting',
  );
  const syncLabel = $derived.by(() => {
    if (!remote) return '';
    if (remote.state === 'error') return 'Sync error';
    if (remote.state === 'offline') return 'Offline';
    if (remote.state === 'syncing') return `Syncing${remote.pending ? ` · ${remote.pending} left` : ''}`;
    return remote.pending > 0 ? `${remote.pending} to sync` : 'Synced';
  });

  const media = $derived(workspace.status?.media ?? null);
  /** The file being worked on, the stage it is in, and how far the job is. */
  const mediaProgress = $derived.by(() => {
    if (!media?.processing) return '';
    const stage = media.stage === null ? undefined : media.stages?.[media.stage];
    const percent = media.progress === null ? '' : ` ${Math.round(media.progress)}%`;
    return `${basename(media.processing)}${stage ? ` · ${stage}` : ''}${percent}`;
  });

  const storage = $derived(workspace.status?.storage);
  const storageLabel = $derived.by(() => {
    if (!storage) return '';
    if (storage.state === 'failed') return 'Storage sync failed';
    if (storage.state === 'syncing') return `Storage syncing${storage.pending ? ` · ${storage.pending} left` : ''}`;
    return storage.pending > 0 ? `${storage.pending} to store` : 'Storage synced';
  });
  const storageDot = $derived(
    storage?.state === 'failed'
      ? 'unavailable'
      : storage?.state === 'idle' && storage.pending === 0
        ? 'ready'
        : 'starting',
  );
  const storageTitle = $derived(
    storage?.message ?? (storage?.last_sync ? `Last synced ${formatTime(storage.last_sync)}` : 'Not synced yet.'),
  );

  async function syncStorage(): Promise<void> {
    try {
      await api.syncStorage();
      toasts.show('Storage sync started.', 'ok');
    } catch (err) {
      toasts.error(err);
    }
  }
</script>

{#if engineDown || remote?.linked || storage?.kind === 's3' || indexBehind || mediaBusy || pluginsStore.inPlace('status').length > 0}
  <footer class="status">
    {#if engineDown}
      <button
        class="line"
        title={adapter?.message ?? ''}
        onclick={() => ui.openSettings()}
        aria-label="{engineLabel}. {adapter?.message ?? ''}"
      >
        <span class="dot dot-{adapter?.state ?? 'starting'}" aria-hidden="true"></span>
        <span class="label">{engineLabel}</span>
      </button>
    {/if}

    {#if remote?.linked}
      <button
        class="line"
        title={remote.message}
        onclick={() => ui.openSettings('sec-sync')}
        aria-label="Sync with {remote.connection?.name ?? 'the server'}: {syncLabel}. {remote.message}"
      >
        <span class="dot dot-{syncDot}" aria-hidden="true"></span>
        <span class="label">{syncLabel}</span>
      </button>
    {/if}

    {#if storage?.kind === 's3'}
      <button
        class="line"
        title={storageTitle}
        disabled={!session.canWrite}
        onclick={() => void syncStorage()}
        aria-label="Storage: {storageLabel}. {storageTitle}"
      >
        <span class="dot dot-{storageDot}" aria-hidden="true"></span>
        <span class="label">{storageLabel}</span>
      </button>
    {/if}
    {#if index && indexBehind}
      <div class="line">
        {#if index.running}<span class="spinner" aria-hidden="true"></span>{/if}
        <span class="label">Indexed {index.indexed} of {index.total}</span>
        {#if index.failed > 0}<span class="warn-text">· {index.failed} failed</span>{/if}
      </div>
    {/if}
    {#if mediaBusy && workspace.status}
      <div class="line">
        <span class="label">
          {mediaProgress ? `Working on ${mediaProgress}` : `${workspace.status.media.queued} files waiting`}
        </span>
      </div>
    {/if}
    {#each pluginsStore.inPlace('status') as item (`${item.plugin.id}/${item.view.id}`)}
      <PluginStatusLine plugin={item.plugin.id} view={item.view.id} />
    {/each}
  </footer>
{/if}

<style>
  .status {
    display: flex;
    flex-direction: column;
    gap: 1px;
    flex: none;
    padding: 6px 8px 8px;
    border-top: 1px solid var(--border);
    font-size: 12px;
    color: var(--text-muted);
  }

  .line {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    min-width: 0;
    height: 22px;
    padding: 0 6px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
  }

  button.line:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dot {
    width: 7px;
    height: 7px;
    flex: none;
    border-radius: 50%;
    background: var(--text-faint);
  }

  .dot-ready {
    background: var(--ok);
  }

  .dot-starting {
    background: var(--warn);
  }

  .dot-unavailable {
    background: var(--danger);
  }

  /* A finger: the status rows that open settings or start a sync are 44 px tall. */
  @media (pointer: coarse) {
    button.line {
      height: var(--target-size);
    }
  }
</style>
