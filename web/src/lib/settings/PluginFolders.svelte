<script lang="ts">
  import { X } from '@lucide/svelte';
  import { workspacePlugins, type WorkspacePlugin } from '../api';
  import { workspace } from '../stores/workspace.svelte';
  import { errorMessage } from '../util';

  // The folders of the workspace a plugin is handed. "" is the whole workspace.
  let { plugin, onchange }: { plugin: WorkspacePlugin; onchange: () => void } = $props();

  const folders = $derived(
    workspace.entries
      .filter((entry) => entry.kind === 'folder')
      .map((entry) => entry.path)
      .sort((a, b) => a.localeCompare(b)),
  );

  let adding = $state('');
  let busy = $state(false);
  let error = $state('');

  function label(path: string): string {
    return path === '' ? 'Whole workspace' : path;
  }

  /** Saves the list of folders. */
  async function save(next: string[]): Promise<void> {
    busy = true;
    error = '';
    try {
      await workspacePlugins.save(plugin.id, { folders: next });
      onchange();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      busy = false;
    }
  }

  function add(): void {
    const path = adding.trim();
    if (busy || plugin.folders.includes(path)) return;
    adding = '';
    void save([...plugin.folders, path]);
  }
</script>

<div class="stack">
  <h4 class="sub-title">Folders it is handed</h4>
  <p class="field-hint">The files in these folders are handed to {plugin.name}. Empty: the whole workspace.</p>

  {#if plugin.folders.length > 0}
    <ul class="rows" aria-label="Folders handed to {plugin.name}">
      {#each plugin.folders as path (path)}
        <li>
          <span class="name">{label(path)}</span>
          <button
            type="button"
            class="icon-btn"
            aria-label="Stop handing {label(path)} to {plugin.name}"
            title="Remove"
            disabled={busy}
            onclick={() => void save(plugin.folders.filter((other) => other !== path))}
          >
            <X size={15} aria-hidden="true" />
          </button>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="muted">No folder is handed to it.</p>
  {/if}

  <form
    class="add"
    onsubmit={(e) => {
      e.preventDefault();
      add();
    }}
  >
    <label class="field">
      <span>Folder of the workspace</span>
      <input
        class="input"
        bind:value={adding}
        list="hand-{plugin.id}"
        placeholder="Whole workspace"
        autocomplete="off"
        spellcheck="false"
        autocapitalize="off"
      />
    </label>
    <datalist id="hand-{plugin.id}">
      {#each folders as path (path)}
        <option value={path}></option>
      {/each}
    </datalist>
    <button type="submit" class="btn" disabled={busy} aria-busy={busy}>Add folder</button>
  </form>

  {#if error}
    <p class="notice notice-error" role="alert">{error}</p>
  {/if}
</div>

<style>
  .sub-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .name {
    flex: 1 1 auto;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .add {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 8px;
  }

  .add .field {
    flex: 1 1 200px;
  }
</style>
