<script lang="ts">
  // The dock: the agent's prompt at the foot of every page, as one row. What is sent from it
  // opens the agent's sheet. While the agent works with the sheet closed, the line above the
  // prompt says what it is doing; after that, that it answered.
  import { Maximize2 } from '@lucide/svelte';
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import Composer from './Composer.svelte';

  const last = $derived(agent.runs.at(-1));
  const doing = $derived(
    agent.busy ? (last?.steps.at(-1) ?? 'Thinking') : agent.news ? `Answered: ${last?.title || last?.ask || ''}` : '',
  );
</script>

{#if session.canWrite}
  <div class="dock">
    {#if doing !== ''}
      <button type="button" class="doing" onclick={() => ui.openAgent()}>
        {#if agent.busy}<span class="spinner" aria-hidden="true"></span>{/if}
        <span class="what">{doing}</span>
        <span class="show">Show</span>
      </button>
    {/if}
    <div class="row">
      <Composer id="composer-dock" pill onsent={(byKey) => ui.openAgent(byKey)} />
      <!-- A phone has the agent in its bar of places, right under the dock. -->
      {#if !viewport.compact}
        <button type="button" class="icon-btn open" aria-label="Open the agent" title="Open the agent" onclick={() => ui.openAgent()}>
          <Maximize2 size={16} aria-hidden="true" />
        </button>
      {/if}
    </div>
  </div>
{/if}

<style>
  .dock {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    width: min(680px, 100%);
    margin-inline: auto;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
  }

  .open {
    flex: none;
  }

  .doing {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    max-width: 100%;
    min-height: 32px;
    padding: 4px 12px;
    border: 0;
    border-radius: 999px;
    background: var(--bg);
    box-shadow: var(--shadow-card);
    color: var(--text-muted);
    font-size: 13px;
    animation: dock-rise 180ms var(--ease) backwards;
  }

  .what {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .show {
    flex: none;
    color: var(--accent-text);
    font-weight: 500;
  }

  @keyframes dock-rise {
    from {
      opacity: 0;
      translate: 0 6px;
    }
  }

  @media (pointer: coarse) {
    .doing {
      min-height: 44px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .doing {
      animation: none;
    }
  }
</style>
