<script lang="ts">
  import { pluginsStore } from '../stores/plugins.svelte';
  import { ui } from '../stores/ui.svelte';
  import Modal from '../ui/Modal.svelte';
  import { basename } from '../util';
  import PluginView from './PluginView.svelte';

  // A file view of a plugin, for the file its menu was opened on. It is shown in a dialog over the page.
  const current = $derived(ui.pluginFile);
  const title = $derived(current ? (pluginsStore.viewOf(current.plugin, current.view)?.title ?? 'Plugin') : '');
</script>

<Modal open={current !== null} {title} width="md" onclose={() => ui.closePluginFile()}>
  {#if current}
    <p class="file muted">{basename(current.path)}</p>
    {#key `${current.plugin}/${current.view}/${current.path}`}
      <PluginView plugin={current.plugin} view={current.view} path={current.path} showTitle={false} />
    {/key}
  {/if}
</Modal>

<style>
  .file {
    margin: 0 0 12px;
    font-size: 13px;
    overflow-wrap: anywhere;
  }
</style>
