<script lang="ts">
  // The command line: one field at the foot of every screen. What it starts shows in the
  // agent's room, which comes to the front.
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { basename } from '../util';

  let field = $state<HTMLInputElement>();

  // Ctrl+J, or "Ask about this folder", puts the cursor here.
  $effect(() => {
    if (agent.focusSeq > 0) field?.focus();
  });

  const hint = $derived(
    !agent.ready
      ? 'No chat model is set up'
      : agent.scope === ''
        ? 'Ask, or tell Otake what to do'
        : `Ask about ${basename(agent.scope)}`,
  );

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (agent.draft.trim() === '' || agent.busy) return;
    ui.showAgent();
    await agent.run();
  }
</script>

{#if session.canWrite}
  <form class="cmd" onsubmit={submit}>
    <span class="prompt" aria-hidden="true">›</span>
    <label class="sr-only" for="command-line">Tell the agent what to do</label>
    <input
      id="command-line"
      bind:this={field}
      bind:value={agent.draft}
      placeholder={hint}
      disabled={!agent.ready}
      autocomplete="off"
      autocapitalize="sentences"
      enterkeyhint="send"
      maxlength="2000"
    />
    <button type="submit" class="btn btn-primary run" disabled={agent.busy || !agent.ready || agent.draft.trim() === ''}>
      {#if agent.busy}<span class="spinner" aria-hidden="true"></span> Running{:else}Run{/if}
    </button>
  </form>
{/if}

<style>
  .cmd {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
    min-height: 52px;
    padding: 6px 8px 6px 16px;
    border-top: 1px solid var(--border);
    background: var(--bg);
  }

  /* The field has no ring of its own: the whole line shows where the cursor is. */
  .cmd:focus-within {
    border-top-color: var(--focus);
    box-shadow: inset 0 1px 0 var(--focus);
  }

  .prompt {
    flex: none;
    color: var(--accent-text);
    font-family: var(--font-mono);
    font-size: 16px;
  }

  /* 16px: a phone does not zoom into the field. */
  input {
    flex: 1;
    min-width: 0;
    height: 40px;
    padding: 0;
    border: 0;
    background: none;
    font-family: var(--font-mono);
    font-size: 16px;
  }

  input:focus-visible {
    outline: none;
  }

  input::placeholder {
    font-family: var(--font-ui);
    color: var(--text-faint);
  }

  .run {
    flex: none;
    min-height: 36px;
  }

  .run .spinner {
    border-color: color-mix(in oklab, currentColor 30%, transparent);
    border-top-color: currentColor;
  }

  @media (pointer: coarse) {
    .run {
      min-height: 40px;
      height: 40px;
    }
  }
</style>
