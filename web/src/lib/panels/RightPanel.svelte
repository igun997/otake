<script lang="ts">
  // The right panel of a wide window: the details of the file in front.
  import { X } from '@lucide/svelte';
  import { ui } from '../stores/ui.svelte';
  import RightSidebar from './RightSidebar.svelte';
</script>

<aside class="panel" aria-label="Details">
  <header class="panel-head">
    <h2 class="panel-title">Details</h2>
    <button type="button" class="icon-btn close" aria-label="Close details" title="Close details" onclick={() => ui.toggleRight()}>
      <X size={16} aria-hidden="true" />
    </button>
  </header>
  <RightSidebar />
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

  .panel-title {
    padding-inline-start: 6px;
    font-size: 14px;
    font-weight: 600;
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
