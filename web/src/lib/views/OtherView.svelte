<script lang="ts">
  import { Download, File } from '@lucide/svelte';
  import { api } from '../api';
  import { workspace } from '../stores/workspace.svelte';
  import { basename, formatBytes } from '../util';
  import ViewHeader from './ViewHeader.svelte';

  let { path }: { path: string } = $props();

  const entry = $derived(workspace.entry(path));
</script>

<div class="other-page">
  <ViewHeader>
    {#snippet title()}{basename(path)}{/snippet}
    {#snippet actions()}
      <span class="muted">File{entry ? ` · ${formatBytes(entry.size)}` : ''}</span>
    {/snippet}
  </ViewHeader>

  <div class="empty">
    <span class="empty-icon"><File size={40} aria-hidden="true" /></span>
    <p class="empty-title">No preview for this file</p>
    <p class="muted empty-path">{path}</p>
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

  .empty {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 24px;
    text-align: center;
  }

  .empty-icon {
    display: inline-flex;
    margin-bottom: 8px;
    color: var(--icon);
  }

  .empty-title {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
  }

  .empty-path {
    margin: 0 0 12px;
    max-width: 480px;
    font-size: 14px;
    overflow-wrap: anywhere;
  }

  .empty .btn {
    text-decoration: none;
  }
</style>
