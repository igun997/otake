<script lang="ts">
  // The right panel of a wide window: the agent's room, or the details of the file in front.
  import { X } from '@lucide/svelte';
  import AgentRoom from '../agent/AgentRoom.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { ui, type RightMode } from '../stores/ui.svelte';
  import RightSidebar from './RightSidebar.svelte';

  /** Details are of a file: without one in front there is only the agent. */
  const hasFile = $derived(ui.place === 'view' && tabs.activeFile !== null);
  const mode = $derived<RightMode>(hasFile ? ui.rightMode : 'agent');
  const close = (): void => ui.toggleRight();
</script>

<aside class="panel" aria-label="Agent and details">
  {#if hasFile}
    <header class="panel-head">
      <div class="segmented" role="radiogroup" aria-label="What this panel shows">
        <label class="segment">
          <input type="radio" name="right-mode" checked={mode === 'agent'} onchange={() => ui.setRightMode('agent')} />
          Agent
        </label>
        <label class="segment">
          <input type="radio" name="right-mode" checked={mode === 'details'} onchange={() => ui.setRightMode('details')} />
          Details
        </label>
      </div>
      <button type="button" class="icon-btn close" aria-label="Close panel" title="Close panel" onclick={close}>
        <X size={16} aria-hidden="true" />
      </button>
    </header>
  {/if}
  {#if mode === 'agent'}
    <!-- With no file in front the room's own head carries the way to put the panel away. -->
    <AgentRoom onclose={hasFile ? undefined : close} />
  {:else}
    <RightSidebar />
  {/if}
</aside>

<style>
  .panel {
    width: var(--right-w);
    flex: none;
    display: flex;
    flex-direction: column;
    min-height: 0;
    margin: 8px 8px 8px 0;
    border-radius: var(--radius-xl);
    background: var(--bg);
    box-shadow: var(--shadow-card);
    overflow: hidden;
  }

  .panel-head {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
    padding: 10px 12px 0;
  }

  .close {
    margin-left: auto;
  }

  /* The details, as a part of this panel rather than a panel of their own. */
  .panel > :global(aside.right.right) {
    position: static;
    width: auto;
    max-width: none;
    flex: 1;
    min-height: 0;
    border-left: 0;
    box-shadow: none;
  }

  .panel > :global(aside.right.right > .close) {
    display: none;
  }

  /* In a narrow window the panel lies over the page instead of squeezing it. */
  @media (max-width: 1100px) {
    .panel {
      position: absolute;
      inset: 0 0 0 auto;
      z-index: var(--z-panel);
      max-width: calc(100% - 48px);
      box-shadow: var(--shadow);
    }
  }
</style>
