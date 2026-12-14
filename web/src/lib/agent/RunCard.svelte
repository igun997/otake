<script lang="ts">
  // One request to the agent: what was asked, what it is doing, and what came of it: a view
  // drawn from blocks, and a plan a person applies. Nothing in a plan happens before Apply.
  import { CalendarClock, Check, ChevronRight, Pin, PinOff, Trash2 } from '@lucide/svelte';
  import { api, type Run } from '../api';
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import Blocks from './Blocks.svelte';
  import PlanFull from './PlanFull.svelte';

  // `view`: the card alone, as home shows a pinned view (no request, no steps, no plan).
  let { run, view = false }: { run: Run; view?: boolean } = $props();

  const fresh = $derived(agent.fresh.has(run.id));
  const running = $derived(run.state === 'running');
  /**
   * A plan with changes nobody applied yet: those rows can be unticked. A scheduled run may have
   * applied some by itself; they are done and stay as they are.
   */
  const open = $derived(!run.applying && run.plan.some((item) => item.state === 'proposed'));
  // Every change is ticked until a person unticks it.
  let unticked = $state<number[]>([]);
  const chosen = $derived(
    run.plan
      .map((item, index) => (item.state === 'proposed' ? index : -1))
      .filter((index) => index >= 0 && !unticked.includes(index)),
  );
  /** The pictures its browser took: the ones the agent took on purpose, or else the last pages it saw. */
  const shots = $derived.by(() => {
    const all = run.shots ?? [];
    const asked = all.filter((shot) => shot.asked);
    return asked.length > 0 ? asked : all.slice(-3);
  });
  let answering = $state(false);

  async function answer(allow: boolean): Promise<void> {
    if (answering) return;
    answering = true;
    try {
      await api.agentAnswer(run.id, allow);
    } catch (err) {
      toasts.error(err);
    } finally {
      answering = false;
    }
  }
  /** While a plan is applied: the row being worked on. */
  const working = $derived(run.applying ? run.plan.findIndex((item) => item.state === 'proposed') : -1);

  const outcome = $derived.by(() => {
    const count = (state: string): number => run.plan.filter((item) => item.state === state).length;
    const parts = [`${count('done')} ${count('done') === 1 ? 'change' : 'changes'} applied`];
    if (count('skipped') > 0) parts.push(`${count('skipped')} skipped`);
    if (count('failed') > 0) parts.push(`${count('failed')} failed`);
    return `${parts.join(', ')}.`;
  });

  /** Something was removed: the line under the plan says where it went. */
  const removed = $derived(run.plan.some((item) => item.state === 'done' && item.verb === 'Remove'));

  function toggle(index: number, on: boolean): void {
    unticked = on ? unticked.filter((i) => i !== index) : [...unticked, index];
  }
</script>

{#snippet card()}
  <section class="card answer" aria-label={run.title || 'Answer'}>
    {#if run.title || run.blocks.length > 0}
      <header class="head">
        <h3 class="title">{run.title}</h3>
        {#if run.blocks.length > 0 && run.plan.length === 0 && session.canWrite}
          <button
            type="button"
            class="icon-btn"
            aria-label={run.pinned ? 'Unpin from home' : 'Pin to home'}
            title={run.pinned ? 'Unpin from home' : 'Pin to home'}
            aria-pressed={run.pinned}
            onclick={() => agent.pin(run.id, !run.pinned)}
          >
            {#if run.pinned}<PinOff size={16} aria-hidden="true" />{:else}<Pin size={16} aria-hidden="true" />{/if}
          </button>
        {/if}
        {#if !view && session.canWrite}
          <button
            type="button"
            class="icon-btn"
            aria-label="Remove this answer"
            title="Remove this answer"
            onclick={() => agent.remove(run.id)}
          >
            <Trash2 size={16} aria-hidden="true" />
          </button>
        {/if}
      </header>
    {/if}

    <Blocks blocks={run.blocks} {fresh} by={run.agent} />

    {#if !view && shots.length > 0}
      <ul class="shots" aria-label="Pictures of the pages the agent opened">
        {#each shots as shot (shot.file)}
          <li>
            <a href={api.agentShot(run.id, shot.file)} target="_blank" rel="noopener noreferrer" title={shot.url}>
              <img src={api.agentShot(run.id, shot.file)} alt="The page {shot.title || shot.url}" loading="lazy" decoding="async" />
              <span>{shot.title || shot.url}</span>
            </a>
          </li>
        {/each}
      </ul>
    {/if}

    {#if !view && run.plan.length > 0}
      <div class="plan">
        <h4 class="plan-title">Proposed changes</h4>
        <ul class="plan-list">
          {#each run.plan as item, index (index)}
            <li class="plan-item" class:skipped={item.state === 'skipped'}>
              <label class="pick">
                <input
                  type="checkbox"
                  checked={open && item.state === 'proposed' ? !unticked.includes(index) : item.state !== 'skipped'}
                  disabled={!open || item.state !== 'proposed' || !session.canWrite}
                  onchange={(event) => toggle(index, event.currentTarget.checked)}
                />
                <span class="plan-body">
                  <span class="plan-line"><span class="verb">{item.verb}</span> {item.what}</span>
                  {#if item.to}<span class="plan-sub">to {item.to}</span>{/if}
                  <span class="plan-sub">{item.why}</span>
                  {#if item.state === 'failed'}<span class="plan-error">{item.error || 'It did not work.'}</span>{/if}
                </span>
              </label>
              {#if item.state === 'done'}
                <span class="mark" role="img" aria-label="Done"><Check size={16} aria-hidden="true" /></span>
              {:else if index === working}
                <span class="mark"><span class="spinner" role="img" aria-label="Working"></span></span>
              {/if}
              {#if item.more}<PlanFull run={run.id} {index} />{/if}
            </li>
          {/each}
        </ul>
        {#if open}
          {#if session.canWrite}
            <button
              type="button"
              class="btn btn-primary apply"
              disabled={chosen.length === 0}
              onclick={() => agent.apply(run.id, chosen)}
            >
              Apply {chosen.length} {chosen.length === 1 ? 'change' : 'changes'}
            </button>
            {#if !run.dismissed}
              <button type="button" class="btn btn-ghost" onclick={() => agent.dismiss(run.id)}>Leave them</button>
            {/if}
          {/if}
        {:else if run.applying}
          <p class="plan-sub" role="status">Applying…</p>
        {:else}
          <p class="plan-sub" role="status">{outcome}{removed ? ' What was removed is in the trash.' : ''}</p>
        {/if}
      </div>
    {/if}
  </section>
{/snippet}

{#if view}
  {@render card()}
{:else}
  <li class="run" class:fresh id="run-{run.id}">
    {#if run.origin}
      <p class="origin"><CalendarClock size={14} aria-hidden="true" /> Started by the schedule {run.origin.title}</p>
    {/if}
    <p class="ask">{run.ask}</p>
    {#if run.attached.length > 0}
      <p class="attached">With {run.attached.map((path) => path.split('/').pop()).join(', ')}</p>
    {/if}

    <!-- Once a run has ended its steps fold into one line that opens. -->
    {#if !running && run.steps.length > 0}
      <details class="worked" open={run.state === 'failed'}>
        <summary>
          <Check size={14} aria-hidden="true" />
          <span>{run.steps.length} {run.steps.length === 1 ? 'step' : 'steps'}</span>
          <ChevronRight size={14} aria-hidden="true" class="chev" />
        </summary>
        <ol class="steps" aria-label="What the agent did">
          {#each run.steps as step, index (index)}
            <li class="step"><Check size={14} aria-hidden="true" /><span>{step}</span></li>
          {/each}
        </ol>
      </details>
    {:else if running}
      <ol class="steps" aria-label="What the agent is doing">
        {#each run.steps as step, index (index)}
          {@const now = running && index === run.steps.length - 1}
          <li class="step" class:now>
            {#if now}<span class="spinner" aria-hidden="true"></span>{:else}<Check size={14} aria-hidden="true" />{/if}
            <span>{step}</span>
          </li>
        {/each}
        {#if running && run.steps.length === 0}
          <li class="step now"><span class="spinner" aria-hidden="true"></span><span>Thinking</span></li>
        {/if}
      </ol>
    {/if}

    {#if run.waiting}
      <div class="question" role="alert">
        <p>{run.waiting.text}</p>
        {#if session.admin}
          <div class="failed-actions">
            <button type="button" class="btn btn-sm btn-primary" disabled={answering} onclick={() => void answer(true)}>
              Allow
            </button>
            <button type="button" class="btn btn-sm" disabled={answering} onclick={() => void answer(false)}>
              Do not allow
            </button>
          </div>
        {:else}
          <p class="plan-sub">An admin of this Otake has to answer.</p>
        {/if}
      </div>
    {/if}

    {#if run.state === 'failed'}
      <div class="failed" role="alert">
        <p>{run.error || 'The agent could not finish.'}</p>
        <div class="failed-actions">
          {#if !run.origin}
            <button type="button" class="btn btn-sm" disabled={agent.busy} onclick={() => agent.run(run.ask)}>
              Try again
            </button>
          {:else if !run.dismissed}
            <button type="button" class="btn btn-sm" onclick={() => agent.dismiss(run.id)}>I have seen it</button>
          {/if}
          <button type="button" class="btn btn-sm btn-ghost" onclick={() => agent.remove(run.id)}>Remove</button>
        </div>
      </div>
    {:else if run.state === 'done'}
      {@render card()}
    {/if}
  </li>
{/if}

<style>
  .run {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
  }

  .origin {
    display: inline-flex;
    align-items: center;
    align-self: flex-end;
    gap: 6px;
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .question {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px;
    border-radius: var(--radius);
    background: var(--warn-soft);
  }

  .question p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .shots {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 180px), 1fr));
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .shots a {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    color: var(--text-muted);
    font-size: 12px;
    text-decoration: none;
  }

  .shots img {
    display: block;
    width: 100%;
    aspect-ratio: 16 / 10;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-callout);
    object-fit: cover;
    object-position: top;
  }

  .shots span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .shots a:hover span {
    color: var(--text);
  }

  /* The request, on the side of the person who made it. */
  .attached {
    align-self: flex-end;
    max-width: 85%;
    margin: 0;
    font-size: 13px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .ask {
    align-self: flex-end;
    max-width: 85%;
    padding: 8px 12px;
    border-radius: var(--radius-xl) var(--radius-xl) 4px var(--radius-xl);
    background: var(--accent-soft);
    overflow-wrap: anywhere;
  }

  .worked > summary {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: 28px;
    padding: 2px 8px 2px 0;
    border-radius: var(--radius);
    color: var(--text-muted);
    font-size: 13px;
    list-style: none;
    cursor: pointer;
  }

  .worked > summary::-webkit-details-marker {
    display: none;
  }

  .worked > summary:hover {
    color: var(--text);
  }

  .worked > summary > :global(svg:first-child) {
    color: var(--accent-text);
  }

  .worked > summary > :global(.chev) {
    transition: rotate 150ms ease-out;
  }

  .worked[open] > summary > :global(.chev) {
    rotate: 90deg;
  }

  .worked > .steps {
    margin-top: 6px;
  }

  .steps {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 13px;
    color: var(--text-muted);
  }

  .step {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .step > span:last-child {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .step.now {
    color: var(--text);
  }

  .step > :global(svg) {
    flex: none;
    color: var(--accent-text);
  }

  /* The spinner takes the place of the check: the line does not shift when it turns into one. */
  .step > .spinner {
    margin-inline: 1px;
  }

  .fresh .step {
    animation: rise 180ms var(--ease) backwards;
  }

  .answer {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
    padding: 16px;
  }

  .fresh .answer {
    animation: rise var(--arrive) var(--ease) backwards;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 4px;
    min-height: 32px;
  }

  .title {
    flex: 1;
    min-width: 0;
    font-size: 16px;
    font-weight: 600;
    line-height: 1.3;
    overflow-wrap: anywhere;
  }

  .plan {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .plan-title {
    font-size: 16px;
    font-weight: 600;
  }

  .plan-list {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .plan-item {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: 0 8px;
    padding: 10px 0;
    border-bottom: 1px solid var(--border);
    transition: opacity 200ms ease-out;
  }

  .plan-item:last-child {
    border-bottom: 0;
  }

  .plan-item.skipped {
    opacity: 0.55;
  }

  .pick {
    display: flex;
    flex: 1;
    align-items: flex-start;
    gap: 12px;
    min-width: 0;
    min-height: var(--target-size);
  }

  .pick > input {
    width: 18px;
    height: 18px;
    flex: none;
    margin: 2px 0 0;
  }

  .plan-body {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    font-size: 14px;
  }

  .plan-line {
    overflow-wrap: anywhere;
  }

  .verb {
    font-weight: 600;
  }

  .plan-sub {
    font-size: 13px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .plan-error {
    font-size: 13px;
    color: var(--danger);
    overflow-wrap: anywhere;
  }

  .mark {
    display: inline-grid;
    place-items: center;
    width: 24px;
    height: 24px;
    flex: none;
    color: var(--accent-text);
  }

  .mark > :global(svg) {
    animation: pop 150ms ease-out backwards;
  }

  .apply {
    align-self: flex-start;
    margin-top: 8px;
  }

  .failed {
    display: flex;
    flex-direction: column;
    gap: 8px;
    color: var(--danger);
    overflow-wrap: anywhere;
  }

  .failed-actions {
    display: flex;
    gap: 8px;
  }

  @keyframes rise {
    from {
      opacity: 0;
      translate: 0 8px;
    }
  }

  @keyframes pop {
    from {
      opacity: 0;
      scale: 0.97;
    }
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .fresh .step,
    .fresh .answer,
    .mark > :global(svg) {
      animation-name: fade;
    }
  }
</style>
