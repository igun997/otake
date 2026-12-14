<script lang="ts">
  // The agent as a conversation: a head, the runs oldest first in one column, and the composer
  // at the foot. The agent's page and its sheet both show this; with no runs yet the greeting,
  // the composer and the suggestions stand in the middle.
  import { tick, type Snippet } from 'svelte';
  import { Brain, PanelLeft } from '@lucide/svelte';
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import Logo from '../ui/Logo.svelte';
  import Composer from './Composer.svelte';
  import MemoryDialog from './MemoryDialog.svelte';
  import RunCard from './RunCard.svelte';

  let {
    layout,
    autofocus = false,
    actions,
  }: {
    /** `side`: beside the page of a plugin, in a narrow column. */
    layout: 'page' | 'sheet' | 'side';
    autofocus?: boolean;
    /** Buttons at the end of the head: open as a page, close. */
    actions?: Snippet;
  } = $props();

  let remembering = $state(false);
  let scroller = $state<HTMLDivElement>();

  // A scope whose folder went away falls back to the whole workspace.
  $effect(() => {
    if (agent.scope !== '' && workspace.loaded && !workspace.entry(agent.scope)) agent.scope = '';
  });

  const last = $derived(agent.thread.at(-1));
  // What grows at the foot of the thread stays in sight.
  $effect(() => {
    void agent.thread.length;
    void last?.steps.length;
    void last?.state;
    void tick().then(() => {
      // A run opened from the tasks comes into sight; otherwise the foot of the thread does.
      const spot = agent.spot === null ? null : document.getElementById(`run-${agent.spot}`);
      agent.spot = null;
      if (spot) spot.scrollIntoView({ block: 'start' });
      else scroller?.scrollTo({ top: scroller.scrollHeight });
    });
  });

  const usable = $derived(agent.loaded && agent.error === '' && agent.ready);
  const empty = $derived(usable && agent.thread.length === 0);
</script>

<section class="chat chat-{layout}" class:empty aria-label="Agent">
  <header class="head">
    {#if layout === 'page' && !viewport.compact && !ui.leftOpen}
      <button type="button" class="icon-btn" aria-label="Open sidebar" title="Open sidebar" onclick={() => ui.toggleLeft()}>
        <PanelLeft size={18} aria-hidden="true" />
      </button>
    {/if}
    <span class="mark"><Logo size={18} /></span>
    <h2>{agent.guest?.name ?? 'Agent'}</h2>
    <button
      type="button"
      class="icon-btn"
      aria-label="What the agent remembers"
      title="What the agent remembers"
      onclick={() => (remembering = true)}
    >
      <Brain size={16} aria-hidden="true" />
    </button>
    {@render actions?.()}
  </header>

  <div class="thread" bind:this={scroller}>
    <div class="col">
      {#if !agent.loaded}
        <p class="muted quiet"><span class="spinner"></span> Loading…</p>
      {:else if agent.error !== ''}
        <div class="quiet">
          <p class="danger-text">{agent.error}</p>
          <button type="button" class="btn btn-sm" onclick={() => agent.load()}>Try again</button>
        </div>
      {:else if !agent.ready}
        <div class="quiet">
          <p>No chat model is set up.</p>
          <p class="muted">The agent needs one to read this workspace and answer.</p>
          {#if session.canManage}
            <button type="button" class="btn" onclick={() => ui.openSettings('sec-chat')}>Set up a model</button>
          {/if}
        </div>
      {:else if empty}
        <div class="hello">
          <span class="mark big"><Logo size={30} /></span>
          {#if agent.guest}
            <h3>{agent.guest.name}</h3>
            <p class="muted">{agent.guest.description || `An agent of ${agent.guest.plugin}.`}</p>
          {:else}
            <h3>What should we look at in {workspace.name || 'this workspace'}?</h3>
            <p class="muted">Ask about the files, or hand over a job. Every change comes as a plan you apply.</p>
          {/if}
        </div>
      {:else}
        <ol class="runs">
          {#each agent.thread as run (run.id)}
            <RunCard {run} />
          {/each}
        </ol>
      {/if}
    </div>
  </div>

  {#if usable}
    <div class="foot">
      <div class="col">
        <Composer id="composer-{layout}" large={empty} {autofocus} />
        {#if empty && session.canWrite}
          <ul class="picks">
            {#each agent.picks as suggestion (suggestion)}
              <li>
                <button type="button" class="pick" disabled={agent.busy} onclick={() => agent.run(suggestion)}>
                  {suggestion}
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    </div>
  {/if}
</section>

<MemoryDialog open={remembering} onclose={() => (remembering = false)} />

<style>
  .chat {
    position: relative;
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
    padding: 12px 16px;
  }

  .mark {
    display: inline-grid;
    place-items: center;
    width: 32px;
    height: 32px;
    flex: none;
    border-radius: 10px;
    background: var(--accent);
    color: var(--accent-contrast);
  }

  .mark.big {
    width: 56px;
    height: 56px;
    border-radius: 18px;
  }

  .head h2 {
    flex: none;
    margin-inline-end: auto;
    font-size: 16px;
  }

  /* One column for the thread and the composer, so the text under the answers lines up. */
  .col {
    width: 100%;
    max-width: 760px;
    margin-inline: auto;
  }

  .thread {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    padding: 8px 24px 28px;
    /* The thread fades out towards the composer instead of being cut by it. */
    mask-image: linear-gradient(to bottom, #000 calc(100% - 24px), transparent);
  }

  .foot {
    flex: none;
    padding: 0 24px 20px;
  }

  /* Beside a page the column is narrow: less air at its sides. */
  .chat-side .thread {
    padding-inline: 14px;
  }

  .chat-side .foot {
    padding: 0 14px 14px;
  }

  .chat-side .head {
    padding-inline: 14px;
  }

  /* Nothing asked yet: the greeting, the composer and the suggestions stand together in the
     middle of the page, a little above its centre. */
  .empty .thread {
    flex: 0 1 auto;
    overflow: visible;
    padding-bottom: 20px;
    mask-image: none;
  }

  .empty {
    justify-content: center;
    padding-bottom: 8vh;
  }

  .empty .head {
    position: absolute;
    inset: 0 0 auto;
  }

  .hello {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    text-align: center;
  }

  .hello h3 {
    margin-top: 6px;
    font-size: 22px;
    font-weight: 600;
    letter-spacing: -0.01em;
    text-wrap: balance;
  }

  .hello p {
    max-width: 44ch;
    text-wrap: pretty;
  }

  .runs {
    display: flex;
    flex-direction: column;
    gap: 28px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .quiet {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding-top: 8px;
  }

  /* The suggestions: chips under the composer, in a row that wraps. */
  .picks {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin: 14px 0 0;
    padding: 0;
    list-style: none;
  }

  .pick {
    min-height: 36px;
    padding: 6px 14px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--bg);
    color: var(--text);
    font-size: 14px;
    transition:
      background-color var(--transition),
      border-color var(--transition),
      scale 150ms ease-out;
  }

  .pick:hover:not(:disabled) {
    border-color: var(--border-strong);
    background: var(--bg-hover);
  }

  .pick:active:not(:disabled) {
    scale: 0.97;
  }

  @media (pointer: coarse) {
    .pick {
      min-height: 44px;
    }
  }

  @media (max-width: 767px) {
    .thread {
      padding-inline: 16px;
    }

    .foot {
      padding: 0 12px 12px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .pick:active:not(:disabled) {
      scale: 1;
    }
  }
</style>
