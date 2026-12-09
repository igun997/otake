<script lang="ts">
  // The agent's room: the runs of this workspace, oldest first, and the folder it is asked
  // about. What is typed into the command line at the foot of the page shows up here.
  import { tick } from 'svelte';
  import { Brain, X } from '@lucide/svelte';
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import Logo from '../ui/Logo.svelte';
  import MemoryDialog from './MemoryDialog.svelte';
  import RunCard from './RunCard.svelte';

  let remembering = $state(false);

  const folders = $derived(workspace.entries.filter((entry) => entry.kind === 'folder' && !entry.path.includes('/')));
  // A scope whose folder went away falls back to the whole workspace.
  $effect(() => {
    if (agent.scope !== '' && workspace.loaded && !workspace.entry(agent.scope)) agent.scope = '';
  });

  let scroller = $state<HTMLDivElement>();
  // `onclose`: the room is a panel that can be put away (a wide window), and has the button for it.
  let { onclose }: { onclose?: () => void } = $props();

  const last = $derived(agent.runs.at(-1));
  // What grows at the foot of the thread stays in sight.
  $effect(() => {
    void agent.runs.length;
    void last?.steps.length;
    void last?.state;
    void tick().then(() => scroller?.scrollTo({ top: scroller.scrollHeight }));
  });
</script>

<section class="room" aria-label="Agent">
  <header class="head">
    <span class="mark"><Logo size={18} /></span>
    <h2>Agent</h2>
    <button
      type="button"
      class="icon-btn"
      aria-label="What the agent remembers"
      title="What the agent remembers"
      onclick={() => (remembering = true)}
    >
      <Brain size={16} aria-hidden="true" />
    </button>
    <label class="sr-only" for="agent-scope">What the agent looks at</label>
    <select id="agent-scope" class="select" bind:value={agent.scope}>
      <option value="">Whole workspace</option>
      {#each folders as folder (folder.path)}
        <option value={folder.path}>{folder.name}</option>
      {/each}
      {#if agent.scope !== '' && !folders.some((folder) => folder.path === agent.scope)}
        <option value={agent.scope}>{agent.scope}</option>
      {/if}
    </select>
    {#if onclose}
      <button type="button" class="icon-btn" aria-label="Close panel" title="Close panel" onclick={onclose}>
        <X size={16} aria-hidden="true" />
      </button>
    {/if}
  </header>

  <div class="thread" bind:this={scroller}>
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
    {:else if agent.runs.length === 0}
      <div class="quiet">
        <p>Ask about this workspace, or hand it a job.</p>
        {#if session.canWrite}
          <ul class="picks">
            {#each agent.suggestions as suggestion (suggestion)}
              <li>
                <button type="button" class="pick" disabled={agent.busy} onclick={() => agent.run(suggestion)}>
                  {suggestion}
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>
    {:else}
      <ol class="runs">
        {#each agent.runs as run (run.id)}
          <RunCard {run} />
        {/each}
      </ol>
    {/if}
  </div>
</section>

<MemoryDialog open={remembering} onclose={() => (remembering = false)} />

<style>
  .room {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  .head {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 16px;
    flex: none;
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

  .head h2 {
    flex: none;
    margin-inline-end: auto;
    font-size: 16px;
  }

  .head .select {
    flex: 0 1 200px;
    min-width: 0;
  }

  .thread {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 4px 16px 20px;
    overscroll-behavior: contain;
  }

  .runs {
    display: flex;
    flex-direction: column;
    gap: 24px;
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

  .picks {
    display: flex;
    flex-direction: column;
    gap: 6px;
    width: 100%;
    margin: 4px 0 0;
    padding: 0;
    list-style: none;
  }

  .pick {
    width: 100%;
    min-height: 44px;
    padding: 8px 12px;
    border: 0;
    border-radius: var(--radius);
    background: var(--accent-tint);
    color: var(--accent-text);
    font-weight: 500;
    text-align: start;
    transition:
      background-color var(--transition),
      scale 150ms ease-out;
  }

  .pick:hover:not(:disabled) {
    background: var(--accent-soft);
  }

  .pick:active:not(:disabled) {
    scale: 0.97;
  }

  @media (prefers-reduced-motion: reduce) {
    .pick:active:not(:disabled) {
      scale: 1;
    }
  }
</style>
