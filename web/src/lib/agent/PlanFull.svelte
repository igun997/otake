<script lang="ts">
  // One change of a plan in full: the text of a note it writes, the code a plugin is sent. The
  // run carries a line per change; this is read from the server when a person opens it, so that
  // nothing is applied unseen.
  import { ChevronRight } from '@lucide/svelte';
  import { api, type PlanPart } from '../api';

  let { run, index }: { run: string; index: number } = $props();

  const uid = $props.id();
  let parts = $state<PlanPart[] | null>(null);
  let failed = $state('');
  let loading = $state(false);

  async function load(open: boolean): Promise<void> {
    if (!open || parts || loading) return;
    loading = true;
    failed = '';
    try {
      parts = (await api.agentPlanItem(run, index)).parts;
    } catch (err) {
      failed = err instanceof Error ? err.message : 'It could not be read.';
    } finally {
      loading = false;
    }
  }
</script>

<details class="full" ontoggle={(event) => load(event.currentTarget.open)}>
  <summary>
    <ChevronRight size={14} aria-hidden="true" class="chev" />
    <span>Show in full</span>
  </summary>
  {#if loading}
    <p class="note" role="status">Reading…</p>
  {:else if failed}
    <p class="note error" role="alert">{failed}</p>
  {:else if parts}
    {#each parts as part, at (at)}
      <figure class="part">
        <figcaption id="{uid}-{at}">{part.label}</figcaption>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex: a scrollable block is reached by keyboard -->
        <pre role="region" aria-labelledby="{uid}-{at}" tabindex="0"><code>{part.text}</code></pre>
      </figure>
    {/each}
  {/if}
</details>

<style>
  .full {
    flex: 1 0 100%;
    min-width: 0;
    padding-left: 30px;
  }

  .full > summary {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: max(28px, var(--target-size));
    padding: 2px 8px 2px 0;
    border-radius: var(--radius);
    color: var(--text-muted);
    font-size: 13px;
    list-style: none;
    cursor: pointer;
  }

  .full > summary::-webkit-details-marker {
    display: none;
  }

  .full > summary:hover {
    color: var(--text);
  }

  .full > summary > :global(.chev) {
    transition: rotate 150ms ease-out;
  }

  .full[open] > summary > :global(.chev) {
    rotate: 90deg;
  }

  .note {
    margin: 4px 0 0;
    font-size: 13px;
    color: var(--text-muted);
  }

  .note.error {
    color: var(--danger);
  }

  .part {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    margin: 8px 0 0;
  }

  .part > figcaption {
    font-size: 12px;
    font-weight: 600;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .part > pre {
    max-height: 360px;
    margin: 0;
    padding: 10px 12px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-code);
    font-family: var(--font-mono);
    /* Read sign by sign before it is applied: != stays two. */
    font-variant-ligatures: none;
    font-size: 12.5px;
    line-height: 1.5;
    tab-size: 4;
    white-space: pre;
  }

  @media (prefers-reduced-motion: reduce) {
    .full > summary > :global(.chev) {
      transition: none;
    }
  }
</style>
