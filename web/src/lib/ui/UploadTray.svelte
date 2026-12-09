<script lang="ts">
  import { X } from '@lucide/svelte';
  import { uploads } from '../stores/uploads.svelte';
  import { formatBytes } from '../util';

  const anyDone = $derived(uploads.items.some((item) => item.state === 'done'));

  // The toasts stand over the tray on a phone: the tray tells them how tall it is.
  let tray = $state<HTMLElement>();
  $effect(() => {
    const el = tray;
    if (!el) return;
    const report = (): void => {
      document.documentElement.style.setProperty('--upload-tray-h', `${el.offsetHeight + 8}px`);
    };
    report();
    const observer = new ResizeObserver(report);
    observer.observe(el);
    return () => {
      observer.disconnect();
      document.documentElement.style.removeProperty('--upload-tray-h');
    };
  });
</script>

{#if uploads.items.length > 0}
  <section class="tray" aria-label="Uploads" bind:this={tray}>
    <header class="head">
      <span class="title">Uploads</span>
      {#if anyDone}
        <button type="button" class="btn btn-sm btn-ghost" onclick={() => uploads.clearDone()}>Clear done</button>
      {/if}
    </header>

    <ul class="list">
      {#each uploads.items as item (item.id)}
        <li class="item" data-state={item.state}>
          <div class="row">
            <span class="name" title={item.name}>{item.name}</span>
            {#if item.state === 'queued' || item.state === 'uploading'}
              <button
                type="button"
                class="btn btn-sm btn-ghost"
                aria-label="Cancel upload of {item.name}"
                onclick={() => uploads.cancel(item.id)}
              >
                Cancel
              </button>
            {:else}
              {#if item.state === 'failed'}
                <button
                  type="button"
                  class="btn btn-sm"
                  aria-label="Try again: {item.name}"
                  onclick={() => uploads.retry(item.id)}
                >
                  Try again
                </button>
              {/if}
              <button
                type="button"
                class="icon-btn"
                aria-label="Dismiss {item.name}"
                title="Dismiss"
                onclick={() => uploads.dismiss(item.id)}
              >
                <X size={14} aria-hidden="true" />
              </button>
            {/if}
          </div>

          {#if item.state === 'uploading'}
            <progress
              class="bar"
              max={item.size || 1}
              value={item.sent}
              aria-label="Progress of {item.name}"
            ></progress>
            <span class="meta">
              {formatBytes(item.sent)} of {formatBytes(item.size)}{item.mode === 'server' ? ', through the server' : ''}
            </span>
          {:else if item.state === 'queued'}
            <span class="meta">Waiting</span>
          {:else if item.state === 'done'}
            <span class="meta">Saved as {item.path}</span>
          {:else}
            <span class="meta">{item.error}</span>
          {/if}
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .tray {
    position: fixed;
    right: 16px;
    bottom: calc(16px + var(--foot-h));
    z-index: var(--z-drawer);
    display: flex;
    flex-direction: column;
    width: min(340px, calc(100vw - 32px));
    max-height: min(50vh, 420px);
    border-radius: var(--radius-lg);
    background: var(--bg-elev);
    color: var(--text);
    font-size: 13px;
    box-shadow: var(--shadow);
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 10px 8px 6px 14px;
  }

  .title {
    font-weight: 600;
  }

  .list {
    margin: 0;
    padding: 0 6px 8px;
    overflow: auto;
    list-style: none;
  }

  .item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 8px;
    border-radius: var(--radius);
  }

  .item + .item {
    border-top: 1px solid var(--border);
  }

  .row {
    display: flex;
    align-items: center;
    gap: 4px;
    min-width: 0;
  }

  .name {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .meta {
    color: var(--text-muted);
    font-size: 12px;
    overflow-wrap: anywhere;
  }

  .item[data-state='failed'] .meta {
    color: var(--danger);
  }

  /* The bar is styled by hand: a border-radius or background on a progress needs appearance: none first. */
  .bar {
    appearance: none;
    display: block;
    width: 100%;
    height: 4px;
    margin: 0;
    border: 0 solid;
    border-radius: 2px;
    overflow: clip;
    background: var(--bg-hover);
  }

  .bar::-webkit-progress-bar {
    background: transparent;
  }

  .bar::-webkit-progress-value {
    border-radius: 2px;
    background: var(--accent);
    transition: inline-size 0.3s;
  }

  .bar::-moz-progress-bar {
    border-radius: 2px;
    background: var(--accent);
    transition: inline-size 0.3s;
  }

  /* A phone: the tray spans the window's width above the bottom edge, clear of the home bar. */
  @media (max-width: 767px) {
    .tray {
      right: 8px;
      bottom: calc(8px + var(--foot-h) + env(safe-area-inset-bottom));
      left: 8px;
      width: auto;
      max-height: min(45dvh, 360px);
    }
  }

  /* A finger needs 44 px buttons; the icon buttons already are. */
  @media (pointer: coarse) {
    .tray .btn-sm {
      height: var(--target-size);
    }
  }
</style>
