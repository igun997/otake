<script lang="ts">
  import type { PluginApproval } from '../api';

  let { approval }: { approval: PluginApproval } = $props();
</script>

<dl class="kv approval">
  <dt>Runs</dt>
  <dd>
    {#if approval.runtime === 'native'}
      Runs as a program of its own, outside the sandbox, with your rights
    {:else}
      Runs in the sandbox
    {/if}
  </dd>

  <dt>Reaches</dt>
  <dd>
    {#if approval.network.length > 0}
      <ul class="hosts">
        {#each approval.network as host (host)}
          <li><code>{host}</code></li>
        {/each}
      </ul>
    {:else}
      No hosts
    {/if}
  </dd>

  {#if approval.files}
    <dt>Files</dt>
    <dd>The folders a workspace hands to it</dd>
  {/if}

  {#if approval.scopes.length > 0}
    <dt>Sign-in</dt>
    <dd>An account of yours, with access to: {approval.scopes.join(', ')}</dd>
  {/if}
</dl>

<style>
  .hosts {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .hosts code {
    font-family: var(--font-mono);
    font-size: 12px;
  }
</style>
