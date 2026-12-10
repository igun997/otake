<script lang="ts">
  import { workspacePlugins, type PluginViewData } from '../api';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { errorMessage } from '../util';

  // One line of a `status` view: its first text block. Read again when the plugins are. A view with no text
  // says nothing; one that cannot be read says why.
  let { plugin, view }: { plugin: string; view: string } = $props();

  let line = $state<{ text: string; failed: boolean } | null>(null);
  let seq = 0;

  function first(data: PluginViewData): string | null {
    const block = data.blocks.find((item) => item.type === 'text');
    return block?.type === 'text' ? block.text : null;
  }

  $effect(() => {
    void pluginsStore.stamp;
    const id = ++seq;
    workspacePlugins.view(plugin, view).then(
      (data) => {
        if (id !== seq) return;
        const text = first(data);
        line = text === null ? null : { text, failed: false };
      },
      (err: unknown) => {
        if (id === seq) line = { text: errorMessage(err), failed: true };
      },
    );
  });
</script>

{#if line}
  <div class="line" class:failed={line.failed}>
    <span class="label">{line.text}</span>
  </div>
{/if}

<style>
  .line {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    min-width: 0;
    height: 22px;
    padding: 0 6px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .failed {
    color: var(--danger);
  }
</style>
