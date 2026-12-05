<script lang="ts">
  import type { Snippet } from 'svelte';

  let { title, actions }: { title: Snippet; actions?: Snippet } = $props();
</script>

<header class="view-head">
  <div class="view-title">{@render title()}</div>
  {@render actions?.()}
</header>

<style>
  .view-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 16px;
    min-height: 44px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .view-title {
    min-width: 0;
    font-size: 16px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
