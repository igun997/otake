<script lang="ts">
  import { Download } from '@lucide/svelte';
  import { api } from '../api';
  import { vault } from '../stores/vault.svelte';
  import { basename, formatBytes } from '../util';

  let { path }: { path: string } = $props();

  const entry = $derived(vault.entry(path));
</script>

<div class="other">
  <h2>{basename(path)}</h2>
  <p class="muted">{path}</p>
  {#if entry}
    <p class="muted">{formatBytes(entry.size)}</p>
  {/if}
  <a class="btn btn-primary" href={api.rawUrl(path)} download={basename(path)}>
    <Download size={14} aria-hidden="true" /> Download
  </a>
</div>

<style>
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

  .other h2 {
    font-size: 16px;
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
