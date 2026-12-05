<script lang="ts">
  import type { Snippet } from 'svelte';
  import { ChevronRight } from '@lucide/svelte';

  let { title, count, children }: { title: string; count?: number; children: Snippet } = $props();

  let open = $state(true);
</script>

<section class="section">
  <button class="head" aria-expanded={open} onclick={() => (open = !open)}>
    <span class="chev" class:open aria-hidden="true">
      <ChevronRight size={12} />
    </span>
    <span class="title">{title}</span>
    {#if count !== undefined}
      <span class="count">{count}</span>
    {/if}
  </button>
  {#if open}
    <div class="content">
      {@render children()}
    </div>
  {/if}
</section>

<style>
  .section {
    border-bottom: 1px solid var(--border);
  }

  .head {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    height: 30px;
    padding: 0 10px;
    border: 0;
    background: transparent;
    color: var(--text-muted);
    font-size: 12px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    text-align: left;
  }

  .head:hover {
    color: var(--text);
  }

  .chev {
    display: inline-flex;
    transition: transform var(--transition);
  }

  .chev.open {
    transform: rotate(90deg);
  }

  .title {
    flex: 1;
  }

  .count {
    font-size: 11px;
    font-weight: 400;
    color: var(--text-faint);
  }

  .content {
    padding: 2px 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
  }
</style>
