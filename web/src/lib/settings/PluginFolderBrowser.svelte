<script lang="ts">
  import { untrack } from 'svelte';
  import { workspacePlugins, type PluginFolder } from '../api';
  import Modal from '../ui/Modal.svelte';
  import { errorMessage } from '../util';

  // Walks the folders of a plugin's store, from the top: a row opens its folders, and "Use" chooses the row.
  let {
    plugin,
    open,
    onclose,
    onchoose,
  }: {
    plugin: string;
    open: boolean;
    onclose: () => void;
    onchoose: (folder: PluginFolder) => void;
  } = $props();

  /** The folders opened so far, from the top of the store. Empty: the top itself. */
  let trail = $state<PluginFolder[]>([]);
  let folders = $state<PluginFolder[]>([]);
  let loading = $state(false);
  let error = $state('');
  let seq = 0;

  async function read(): Promise<void> {
    const id = ++seq;
    loading = true;
    error = '';
    try {
      const page = await workspacePlugins.browse(plugin, trail.at(-1)?.id);
      if (id === seq) folders = page.folders;
    } catch (err) {
      if (id === seq) error = errorMessage(err);
    } finally {
      if (id === seq) loading = false;
    }
  }

  // Each time the dialog opens it starts at the top of the store.
  $effect(() => {
    if (!open) return;
    untrack(() => {
      trail = [];
      folders = [];
      void read();
    });
  });

  function enter(folder: PluginFolder): void {
    trail = [...trail, folder];
    void read();
  }

  /** Goes back to a place in the trail: 0 is the top. */
  function jump(depth: number): void {
    trail = trail.slice(0, depth);
    void read();
  }

  function choose(folder: PluginFolder): void {
    onchoose(folder);
    onclose();
  }
</script>

<Modal {open} title="Choose a folder of the store" width="md" {onclose}>
  <div class="stack">
    <nav class="where" aria-label="Where you are">
      <button type="button" class="link" aria-current={trail.length === 0 ? 'location' : undefined} onclick={() => jump(0)}>
        Top of the store
      </button>
      {#each trail as folder, at (folder.id)}
        <span class="sep" aria-hidden="true">/</span>
        <button
          type="button"
          class="link"
          aria-current={at === trail.length - 1 ? 'location' : undefined}
          onclick={() => jump(at + 1)}
        >
          {folder.name}
        </button>
      {/each}
    </nav>

    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}

    {#if loading && folders.length === 0}
      <p class="muted"><span class="spinner"></span> Loading…</p>
    {:else if folders.length === 0}
      <p class="muted">No folders here.</p>
    {:else}
      <ul class="rows" aria-label="Folders of the store">
        {#each folders as folder (folder.id)}
          <li>
            <span class="name">{folder.name}</span>
            <button type="button" class="btn btn-sm" onclick={() => enter(folder)} aria-label="Open {folder.name}">
              Open
            </button>
            <button type="button" class="btn btn-sm btn-primary" onclick={() => choose(folder)} aria-label="Use {folder.name}">
              Use
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</Modal>

<style>
  .where {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
    font-size: 14px;
  }

  .sep {
    color: var(--text-faint);
  }

  .link {
    padding: 2px 0;
    border: 0;
    background: transparent;
    color: var(--text);
    font: inherit;
    text-decoration: underline;
    text-decoration-color: var(--link-underline);
    text-underline-offset: 2px;
    cursor: pointer;
  }

  .link[aria-current='location'] {
    font-weight: 600;
    text-decoration: none;
  }

  .name {
    flex: 1 1 auto;
    min-width: 0;
    overflow-wrap: anywhere;
  }
</style>
