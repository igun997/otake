<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type McpInfo } from '../api';
  import { errorMessage } from '../util';
  import CopyBlock from './CopyBlock.svelte';

  // The snippets an agent needs to reach this Otake.
  let mcp = $state<McpInfo | null>(null);
  let mcpError = $state('');
  const stdioConfig = $derived(
    mcp ? JSON.stringify({ mcpServers: { otake: { command: mcp.stdio.command, args: mcp.stdio.args } } }, null, 2) : '',
  );
  const httpConfig = $derived(
    mcp
      ? JSON.stringify(
          { mcpServers: { otake: { type: 'http', url: mcp.http_url, headers: { Authorization: 'Bearer <token>' } } } },
          null,
          2,
        )
      : '',
  );
  const claudeCommand = $derived(
    mcp ? `claude mcp add --transport http otake ${mcp.http_url} --header "Authorization: Bearer <token>"` : '',
  );

  onMount(() => {
    void loadMcp();
  });

  async function loadMcp(): Promise<void> {
    try {
      mcp = await api.mcpInfo();
    } catch (err) {
      mcpError = errorMessage(err);
    }
  }
</script>

<div class="stack">
  <p class="field-hint">
    Lets an agent such as Claude Code search and write in this Otake. The stdio command talks to the Otake on this
    computer; the HTTP address needs an access token.
  </p>

  {#if mcpError}
    <p class="notice notice-error" role="alert">{mcpError}</p>
  {:else if mcp}
    <CopyBlock label="Local (stdio) configuration" text={stdioConfig} />
    {#if mcp.oauth}
      <p class="field-hint">
        Apps that sign in with OAuth (Claude, ChatGPT, Cursor and others) need only this address. They open a page here
        that asks which access to give.
      </p>
      <CopyBlock label="OAuth address" text={mcp.http_url} />
    {/if}
    <CopyBlock label="Remote (HTTP) configuration" text={httpConfig} />
    <CopyBlock label="Claude Code command" text={claudeCommand} />
    <p class="field-hint">Replace <code>&lt;token&gt;</code> with an access token of this server.</p>

    <details class="tools">
      <summary>Tools ({mcp.tools.length})</summary>
      <ul class="rows">
        {#each mcp.tools as tool (tool.name)}
          <li class="tool">
            <code>{tool.name}</code>
            <span class="field-hint">{tool.description}</span>
          </li>
        {/each}
      </ul>
    </details>
  {:else}
    <p class="field-hint"><span class="spinner"></span> Reading the MCP settings…</p>
  {/if}
</div>

<style>
  .tools summary {
    cursor: pointer;
    font-size: 14px;
    font-weight: 500;
  }

  .tools .rows {
    margin-top: 8px;
  }

  .tool {
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
  }

  .tool code {
    font-family: var(--font-mono);
    font-size: 85%;
  }
</style>
