<script lang="ts">
  import { untrack } from 'svelte';
  import AgentChat from '../agent/AgentChat.svelte';
  import PluginView from '../plugins/PluginView.svelte';
  import { agent } from '../stores/agent.svelte';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import ViewHeader from './ViewHeader.svelte';

  // A page view of a plugin, in the main area. It is the view of the sidebar entry that was opened.
  // A plugin that brings an agent has it beside its page: what the plugin shows on one side, the
  // talk with its agent on the other, so that a result is looked at and corrected in one place.
  const page = $derived(ui.pluginPage);
  const found = $derived(page ? pluginsStore.viewOf(page.plugin, page.view) : undefined);
  const helper = $derived(
    page && found ? agent.agents.find((known) => known.id.startsWith(`${page.plugin}:`))?.id : undefined,
  );

  /** How wide the page is: two columns need room. */
  let wide = $state(0);
  const beside = $derived(helper !== undefined && session.canWrite && !viewport.compact && wide >= 880);

  // While the agent is beside the page, requests go to it: from the chat here and from a drawing
  // on the view. Leaving the page hands the composer back to the agent it talked to before.
  $effect(() => {
    const mine = helper;
    if (mine === undefined) return;
    const before = untrack(() => agent.who);
    agent.who = mine;
    return () => {
      if (agent.who === mine) agent.who = before === mine ? '' : before;
    };
  });

  // The dock at the foot of the page is the same composer once more: it steps aside.
  $effect(() => {
    ui.agentBeside = beside;
    return () => {
      ui.agentBeside = false;
    };
  });
</script>

{#if page}
  <div class="plugin-page" class:beside bind:clientWidth={wide}>
    <div class="main">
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
    {#if beside}
      <aside class="side" aria-label="The agent of this page">
        <AgentChat layout="side" />
      </aside>
    {/if}
  </div>
{/if}

<style>
  .plugin-page {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .main {
    flex: 1;
    min-width: 0;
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

  /* The talk with the agent: a column of its own at the side, as wide as a phone. */
  .side {
    flex: none;
    inline-size: clamp(360px, 36%, 460px);
    min-height: 0;
    display: flex;
    border-inline-start: 1px solid var(--border);
  }
</style>
