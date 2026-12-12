<script lang="ts">
  import { onMount } from 'svelte';
  import { workspacePlugins, type WorkspacePlugin } from '../api';
  import PluginView from '../plugins/PluginView.svelte';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../util';
  import PluginAuth from './PluginAuth.svelte';
  import PluginConnector from './PluginConnector.svelte';
  import PluginFolders from './PluginFolders.svelte';

  // The plugins of this workspace. Everyone reads them; only an administrator changes them (the dialog
  // disables the section for anyone else).
  let loaded = $state(false);
  let loadError = $state('');
  let switching = $state('');

  onMount(() => {
    void pluginsStore
      .load()
      .then(() => {
        loadError = '';
      })
      .catch((err: unknown) => {
        loadError = errorMessage(err);
      })
      .finally(() => {
        loaded = true;
      });
  });

  /** Reads the plugins again after a change made in one of the parts. */
  function refresh(): void {
    pluginsStore.load().catch((err) => toasts.error(err));
  }

  async function setEnabled(plugin: WorkspacePlugin, on: boolean, input: HTMLInputElement): Promise<void> {
    switching = plugin.id;
    try {
      await workspacePlugins.save(plugin.id, { enabled: on });
      refresh();
    } catch (err) {
      input.checked = plugin.enabled;
      toasts.error(err);
    } finally {
      switching = '';
    }
  }
</script>

<div class="stack">
  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {/if}

  {#if loaded && pluginsStore.items.length === 0}
    <p class="muted">
      No plugins are installed on this Otake.{session.admin ? ' Install one under Plugin marketplace.' : ''}
    </p>
  {/if}

  {#each pluginsStore.items as plugin (plugin.id)}
    <section class="plugin" aria-labelledby="wp-{plugin.id}">
      <header class="names">
        <h4 id="wp-{plugin.id}" class="title">{plugin.name} <span class="muted">{plugin.version}</span></h4>
        <p class="field-hint">{plugin.description}</p>
      </header>

      <div class="setting">
        <div class="setting-text">
          <label class="setting-label" for="wp-on-{plugin.id}">On in this workspace</label>
          <span class="setting-desc">A plugin that is on runs here: its links, its views and its tools.</span>
        </div>
        <div class="setting-control">
          <span class="switch">
            <input
              id="wp-on-{plugin.id}"
              type="checkbox"
              role="switch"
              checked={plugin.enabled}
              disabled={!session.admin || switching === plugin.id}
              onchange={(e) => void setEnabled(plugin, e.currentTarget.checked, e.currentTarget)}
            />
          </span>
        </div>
      </div>

      {#if plugin.problem}
        <p class="notice notice-warn" role="status">{plugin.problem}</p>
      {/if}

      {#if plugin.enabled}
        {#if plugin.auth}
          <PluginAuth {plugin} onchange={refresh} />
        {/if}

        {#if plugin.provides.connector}
          <PluginConnector {plugin} onchange={refresh} />
        {/if}
        <!-- Linked folders are handed over by the link; these are the ones its tools and views get besides. -->
        {#if plugin.permissions.files}
          <PluginFolders {plugin} onchange={refresh} />
        {/if}

        {#each plugin.views.filter((view) => view.place === 'settings') as view (view.id)}
          <PluginView plugin={plugin.id} view={view.id} />
        {/each}
      {/if}
    </section>
  {/each}
</div>

<style>
  .plugin {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }

  .plugin:first-child {
    border-top: 0;
    padding-top: 0;
  }

  .names {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .title {
    margin: 0;
    font-size: 16px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }
</style>
