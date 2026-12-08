<script lang="ts">
  import { onMount } from 'svelte';
  import { ExternalLink, RefreshCw } from '@lucide/svelte';
  import { api, updates, type UpdateInfo } from '../api';
  import { session } from '../stores/session.svelte';
  import { errorMessage } from '../util';
  import CopyBlock from './CopyBlock.svelte';

  // The image is the one the README runs; the commands pull it and create the container again.
  const IMAGE_COMMANDS = 'docker compose pull\ndocker compose up -d';
  const RELEASES = 'https://github.com/igun997/otake/releases/latest';
  const POLL_MS = 1000;
  // A restart that does not answer within this many polls is reported, not waited for forever.
  const RESTART_WAIT_TRIES = 120;

  let info = $state<UpdateInfo | null>(null);
  let error = $state('');
  // A request is on its way: the buttons wait for it.
  let busy = $state(false);
  let restarting = $state(false);

  const HOURS = Array.from({ length: 24 }, (_, hour) => hour);
  const clock = (hour: number): string => `${String(hour).padStart(2, '0')}:00`;

  const working = $derived(info !== null && (info.state === 'checking' || info.state === 'downloading'));

  const text = $derived.by(() => {
    if (info === null) return 'Checking…';
    switch (info.state) {
      case 'checking':
        return 'Checking…';
      case 'downloading':
        return info.progress === null ? 'Downloading…' : `Downloading ${Math.round(info.progress)}%`;
      case 'ready':
        return `Otake ${info.latest ?? info.current} is ready`;
      case 'failed':
        return info.message ?? 'The update failed.';
      case 'idle':
        if (info.available && info.latest) return `Otake ${info.latest} is available`;
        return info.checked === null ? 'Not checked yet' : 'Up to date';
    }
  });

  // While the server checks or downloads, its state is read again every second. The effect reads
  // `info`, so each answer schedules the next read, and a settled state ends the polling.
  $effect(() => {
    const current = info;
    if (current === null || (current.state !== 'checking' && current.state !== 'downloading')) return;
    const timer = setTimeout(() => {
      updates.check(false).then(
        (next) => {
          info = next;
        },
        (err: unknown) => {
          error = errorMessage(err);
        },
      );
    }, POLL_MS);
    return () => clearTimeout(timer);
  });

  /** Runs one request with the buttons waiting for it. A failure is shown below the buttons. */
  async function run(action: () => Promise<void>): Promise<void> {
    busy = true;
    error = '';
    try {
      await action();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      busy = false;
    }
  }

  function check(): Promise<void> {
    return run(async () => {
      info = await updates.check(true);
    });
  }

  function install(): Promise<void> {
    return run(async () => {
      await updates.start();
      info = await updates.check(false);
    });
  }

  async function restart(): Promise<void> {
    await run(() => updates.restart());
    if (error) return;
    restarting = true;
    // The server answers again once it runs the new version; then this page is loaded again.
    for (let tries = 0; tries < RESTART_WAIT_TRIES; tries++) {
      await new Promise((done) => setTimeout(done, POLL_MS));
      try {
        await api.session();
        location.reload();
        return;
      } catch {
        // No answer yet: the server is still restarting.
      }
    }
    restarting = false;
    error = 'Otake did not answer after the restart. Reload this page in a moment.';
  }

  /** Stores whether the server updates itself, and at which hour. */
  function setAuto(enabled: boolean, hour: number): Promise<void> {
    return run(async () => {
      info = await updates.setAuto(enabled, hour);
    });
  }

  onMount(() => {
    if (!session.admin) return;
    void run(async () => {
      info = await updates.check(false);
    });
  });
</script>

{#if session.admin}
  <section class="update" aria-labelledby="update-title">
    <h4 id="update-title" class="update-title">Updates</h4>

    <div class="update-row">
      <p class="update-text" aria-live={working || busy || restarting ? 'off' : 'polite'}>
        {#if working || busy || restarting}<span class="spinner"></span>{/if}
        {restarting ? 'Restarting Otake…' : text}
      </p>
      <button type="button" class="btn" disabled={busy || working || restarting} onclick={() => void check()}>
        <RefreshCw size={14} aria-hidden="true" /> Check for updates
      </button>
    </div>

    {#if info?.state === 'downloading'}
      <progress class="update-progress" max="100" value={info.progress ?? undefined}></progress>
    {/if}

    {#if info?.install === 'self' && info.available && (info.state === 'idle' || info.state === 'failed')}
      <div class="actions">
        <button type="button" class="btn btn-primary" disabled={busy} onclick={() => void install()}>Update</button>
      </div>
    {:else if info?.install === 'self' && info.state === 'ready'}
      <div class="actions">
        <button type="button" class="btn btn-primary" disabled={busy || restarting} onclick={() => void restart()}>
          Restart to update
        </button>
      </div>
    {/if}

    {#if info?.available && info.install === 'image'}
      <CopyBlock label="Update the container" text={IMAGE_COMMANDS} />
    {:else if info?.available && info.install === 'manual'}
      <p class="update-link">
        <a href={info.notes_url ?? RELEASES} target="_blank" rel="noopener noreferrer">
          Open the release <ExternalLink size={12} aria-hidden="true" />
        </a>
      </p>
    {/if}

    {#if info?.auto}
      {@const auto = info.auto}
      <div class="setting">
        <div class="setting-text">
          <label class="setting-label" for="update-auto">Update automatically</label>
          <span class="setting-desc">
            Once a day at the hour below, this server looks for a new release, installs it and restarts. People at
            work are cut off for a few seconds. A restart waits for files that are still being uploaded.
          </span>
        </div>
        <div class="setting-control">
          <span class="switch">
            <input
              id="update-auto"
              type="checkbox"
              role="switch"
              checked={auto.enabled}
              disabled={busy}
              onchange={(e) => void setAuto(e.currentTarget.checked, auto.hour)}
            />
          </span>
        </div>
      </div>
      {#if auto.enabled}
        <div class="setting">
          <div class="setting-text">
            <label class="setting-label" for="update-hour">Hour</label>
            <span class="setting-desc">In the server's own time (UTC{auto.zone}).</span>
          </div>
          <div class="setting-control">
            <select
              id="update-hour"
              class="select"
              value={auto.hour}
              disabled={busy}
              onchange={(e) => void setAuto(true, Number(e.currentTarget.value))}
            >
              {#each HOURS as hour (hour)}
                <option value={hour}>{clock(hour)}</option>
              {/each}
            </select>
          </div>
        </div>
      {/if}
    {/if}

    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}
  </section>
{/if}

<style>
  .update {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 20px;
    min-width: 0;
  }

  .update-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .update-row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .update-text {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    font-size: 14px;
  }

  .update-progress {
    width: 100%;
  }

  .actions {
    display: flex;
    gap: 8px;
  }

  .update-link {
    margin: 0;
    font-size: 14px;
  }

  .update-link a {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--accent-text);
  }
</style>
