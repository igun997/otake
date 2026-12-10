<script lang="ts">
  import PluginView from '../plugins/PluginView.svelte';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { ui } from '../stores/ui.svelte';
  import ViewHeader from './ViewHeader.svelte';

  // A page view of a plugin, in the main area. It is the view of the sidebar entry that was opened.
  const page = $derived(ui.pluginPage);
  const found = $derived(page ? pluginsStore.viewOf(page.plugin, page.view) : undefined);
</script>

{#if page}
  <div class="plugin-page">
    <ViewHeader>
      {#snippet title()}{found?.title ?? 'Plugin'}{/snippet}
    </ViewHeader>
    <div class="body">
      {#if found}
        {#key `${page.plugin}/${page.view}`}
          <PluginView plugin={page.plugin} view={page.view} live showTitle={false} />
        {/key}
      {:else}
        <p class="notice" role="note">This view is not on in this workspace.</p>
      {/if}
    </div>
  </div>
{/if}

<style>
  .plugin-page {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 24px;
  }

  .body > :global(*) {
    max-width: 760px;
  }
</style>
