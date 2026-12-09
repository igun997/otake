<script lang="ts">
  import type { Snippet } from 'svelte';
  import { ChevronRight } from '@lucide/svelte';

  // `count` shows while the section is closed: open, the list says it.
  let { title, count, children }: { title: string; count?: number; children: Snippet } = $props();

  let open = $state(true);
</script>

<section class="section">
  <button class="head" aria-expanded={open} onclick={() => (open = !open)}>
    <span class="chev" class:open aria-hidden="true">
      <ChevronRight size={12} />
    </span>
    <span class="title">{title}</span>
    {#if count !== undefined && !open}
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
    display: flex;
    flex-direction: column;
    margin-bottom: 8px;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 4px;
    width: 100%;
    height: 30px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text-muted);
    font-size: 12px;
    font-weight: 500;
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
    font-size: 12px;
    font-weight: 400;
    color: var(--text-faint);
  }

  .content {
    padding: 0 4px 4px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 14px;
  }

  /* A finger: a section's header opens and closes it, so it is 44 px tall like the other rows. */
  @media (pointer: coarse) {
    .head {
      height: var(--target-size);
    }
  }
</style>
