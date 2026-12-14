<script lang="ts">
  import type { PluginApproval } from '../api';

  let { approval }: { approval: PluginApproval } = $props();
</script>

<dl class="kv approval">
  <dt>Runs</dt>
  <dd>
    {#if approval.runtime === 'native'}
      As a program of its own on the computer Otake runs on, with the same rights as Otake
    {:else}
      In a sandbox: it reaches only what is listed here
    {/if}
  </dd>

  <dt>Internet</dt>
  <dd>
    {#if approval.network.length > 0}
      Only these addresses
      <ul class="hosts">
        {#each approval.network as host (host)}
          <li><code>{host}</code></li>
        {/each}
      </ul>
    {:else}
      None
    {/if}
  </dd>

  <dt>Files</dt>
  <dd>
    {#if approval.files}
      Only the folders a workspace hands to it
    {:else}
      None
    {/if}
  </dd>

  {#if approval.model}
    <dt>Chat model</dt>
    <dd>Asks the chat model of a workspace it is switched on in, with that workspace's key</dd>
  {/if}

  {#if approval.scopes.length > 0}
    <dt>Sign-in</dt>
    <dd>An account you sign in with, with access to: {approval.scopes.join(', ')}</dd>
  {/if}
</dl>

<style>
  .hosts {
    display: flex;
    flex-wrap: wrap;
    gap: 2px 8px;
    margin: 2px 0 0;
    padding: 0;
    list-style: none;
  }

  .hosts code {
    font-family: var(--font-mono);
    font-size: 12px;
  }
</style>
