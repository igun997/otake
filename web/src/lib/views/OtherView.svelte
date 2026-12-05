<script lang="ts">
  import { Download } from '@lucide/svelte';
  import { api } from '../api';
  import { vault } from '../stores/vault.svelte';
  import { basename, formatBytes } from '../util';
  import ViewHeader from './ViewHeader.svelte';

  let { path }: { path: string } = $props();

  const entry = $derived(vault.entry(path));
</script>

<div class="other-page">
  <ViewHeader>
    {#snippet title()}{basename(path)}{/snippet}
    {#snippet actions()}
      <span class="muted">File{entry ? ` · ${formatBytes(entry.size)}` : ''}</span>
    {/snippet}
  </ViewHeader>

  <div class="other">
    <p class="muted">{path}</p>
    <a class="btn btn-primary" href={api.rawUrl(path)} download={basename(path)}>
      <Download size={14} aria-hidden="true" /> Download
    </a>
  </div>
</div>

<style>
  .other-page {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .other {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 24px;
    text-align: center;
  }

  .other p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .other .btn {
    margin-top: 10px;
    text-decoration: none;
  }
</style>
