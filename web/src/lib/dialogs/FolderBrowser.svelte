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
      <p class="muted"><span class="spinner"></span> Loading…</p>
    {:else if listing}
      {#if listing.dirs.length === 0}
        <p class="muted">No folders here.</p>
      {:else}
        <ul class="dirs" aria-label="Folders">
          {#each listing.dirs as dir (dir.path)}
            <li>
              <button class="dir" onclick={() => go(dir.path)}>
                <Folder size={15} aria-hidden="true" />
                <span class="dir-name">{dir.name}</span>
                {#if dir.is_vault}
                  <span class="badge">Vault</span>
                {/if}
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    {/if}

    <footer class="foot">
      <span class="current" title={listing?.path ?? ''}>{listing?.path ?? ''}</span>
      <div class="actions">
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
    gap: 10px;
    min-height: 320px;
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .crumbs {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    min-width: 0;
    font-size: 12px;
  }

  .crumb {
    padding: 2px 4px;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: var(--text-muted);
  }

  .crumb:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .crumb[aria-current='location'] {
    color: var(--text);
    font-weight: 600;
  }

  .dirs {
    list-style: none;
    margin: 0;
    padding: 0;
    flex: 1;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    max-height: 340px;
  }

  .dir {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 6px 10px;
    border: 0;
    background: transparent;
    text-align: left;
  }

  .dir:hover {
    background: var(--bg-hover);
  }

  .dir-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .badge {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent-strong);
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: auto;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }

  .current {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-muted);
    font-size: 12px;
  }

  .actions {
    display: flex;
    gap: 8px;
    flex: none;
  }
</style>
