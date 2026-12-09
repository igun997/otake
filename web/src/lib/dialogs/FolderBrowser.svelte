<script lang="ts">
  import { untrack } from 'svelte';
  import { ArrowUp, Folder } from '@lucide/svelte';
  import { api, type FsListing } from '../api';
  import Modal from '../ui/Modal.svelte';
  import { errorMessage } from '../util';

  let {
    open = $bindable(false),
    title,
    start,
    selectLabel,
    onselect,
  }: {
    open?: boolean;
    title: string;
    start?: string;
    selectLabel: string;
    onselect: (path: string) => void;
  } = $props();

  let listing = $state<FsListing | null>(null);
  let error = $state('');
  let loading = $state(false);
  let seq = 0;

  async function go(path?: string): Promise<void> {
    const id = ++seq;
    loading = true;
    error = '';
    try {
      const next = await api.fs(path);
      if (id === seq) listing = next;
    } catch (err) {
      if (id === seq) error = errorMessage(err);
    } finally {
      if (id === seq) loading = false;
    }
  }

  // Start at the requested folder (or the home folder) every time the browser opens.
  $effect(() => {
    if (open) untrack(() => void go(start));
  });

  /** Breadcrumb segments from the root to `path`. */
  function crumbsOf(path: string): { name: string; path: string }[] {
    const sep = path.includes('\\') ? '\\' : '/';
    const parts = path.split(/[\\/]/).filter((p) => p.length > 0);
    const crumbs: { name: string; path: string }[] = [];
    if (path.startsWith('/')) crumbs.push({ name: '/', path: '/' });
    let acc = '';
    parts.forEach((part, i) => {
      if (i === 0) acc = path.startsWith('/') ? `/${part}` : `${part}${sep}`;
      else acc = `${acc}${acc.endsWith(sep) ? '' : sep}${part}`;
      crumbs.push({ name: part, path: acc });
    });
    return crumbs;
  }

  const crumbs = $derived(listing ? crumbsOf(listing.path) : []);

  function select(): void {
    if (!listing) return;
    onselect(listing.path);
    open = false;
  }
</script>

<Modal bind:open {title} width="md">
  <div class="browser">
    <div class="toolbar">
      <button
        class="icon-btn"
        aria-label="Up one folder"
        title="Up one folder"
        disabled={!listing?.parent || loading}
        onclick={() => listing?.parent && go(listing.parent)}
      >
        <ArrowUp size={16} aria-hidden="true" />
      </button>
      <nav class="crumbs" aria-label="Current folder">
        {#each crumbs as crumb, i (crumb.path)}
          {#if i > 0 && crumb.name !== '/' && crumbs[i - 1]?.name !== '/'}<span class="sep" aria-hidden="true">/</span>{/if}
          <button
            class="crumb"
            aria-current={i === crumbs.length - 1 ? 'location' : undefined}
            onclick={() => go(crumb.path)}
          >
            {crumb.name}
          </button>
        {/each}
      </nav>
    </div>

    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {:else if loading && !listing}
      <p class="field-hint"><span class="spinner"></span> Loading…</p>
    {:else if listing}
      {#if listing.dirs.length === 0}
        <p class="field-hint">No folders here.</p>
      {:else}
        <ul class="dirs" aria-label="Folders">
          {#each listing.dirs as dir (dir.path)}
            <li>
              <button class="dir" onclick={() => go(dir.path)}>
                <Folder size={16} aria-hidden="true" />
                <span class="dir-name">{dir.name}</span>
                {#if dir.is_workspace}
                  <span class="chip chip-accent">Workspace</span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}

    <footer class="foot">
      <span class="current" title={listing?.path ?? ''}>{listing?.path ?? ''}</span>
      <div class="dialog-actions">
        <button class="btn" onclick={() => (open = false)}>Cancel</button>
        <button class="btn btn-primary" disabled={!listing} onclick={select}>{selectLabel}</button>
      </div>
    </footer>
  </div>
</Modal>

<style>
  .browser {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 340px;
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .crumbs {
    display: flex;
    flex: 1 1 auto;
    flex-wrap: wrap;
    align-items: center;
    gap: 0;
    min-width: 0;
  }

  .crumb {
    padding: 2px 6px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    font-size: 14px;
    color: var(--text-muted);
  }

  .crumb:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .crumb[aria-current='location'] {
    color: var(--text);
    font-weight: 500;
  }

  .sep {
    color: var(--text-faint);
    font-size: 14px;
  }

  .dirs {
    flex: 1 1 auto;
    min-height: 0;
    max-height: 340px;
    margin: 0;
    padding: 0;
    list-style: none;
    overflow: auto;
    border-top: 1px solid var(--border);
    border-bottom: 1px solid var(--border);
  }

  .dir {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 30px;
    padding: 0 8px;
    border: 0;
    background: transparent;
    font-size: 14px;
    text-align: left;
  }

  .dir :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .dir:hover {
    background: var(--bg-hover);
  }

  .dir-name {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: auto;
    padding-top: 8px;
  }

  .current {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--text-muted);
  }

  /* A touch screen: a folder row and a breadcrumb are a finger high. A phone: the footer's path and
     buttons stack when they do not fit one line. */
  @media (pointer: coarse) {
    .dir {
      height: var(--target-size);
    }

    .crumb {
      min-height: var(--target-size);
    }
  }

  @media (max-width: 767px) {
    .foot {
      flex-wrap: wrap;
    }
  }
</style>
