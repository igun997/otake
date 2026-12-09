<script lang="ts">
  // What the agent remembers about this workspace: each fact, the files it rests on, and the
  // way to make it forget one. The memory lives in the knowledge engine.
  import { openPath } from '../actions';
  import { api, type Memory } from '../api';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import Modal from '../ui/Modal.svelte';
  import { basename, errorMessage, noteTitle } from '../util';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  let items = $state.raw<Memory[] | null>(null);
  let error = $state('');

  async function load(): Promise<void> {
    try {
      items = await api.memories();
      error = '';
    } catch (err) {
      error = errorMessage(err);
    }
  }

  $effect(() => {
    if (open) void load();
  });

  async function forget(memory: Memory): Promise<void> {
    try {
      await api.forgetMemory(memory.id);
      items = (items ?? []).filter((item) => item.id !== memory.id);
    } catch (err) {
      toasts.error(err);
    }
  }

  function name(path: string): string {
    return path.toLowerCase().endsWith('.md') ? noteTitle(path) : basename(path);
  }

  function show(path: string): void {
    onclose();
    openPath(path);
  }
</script>

<Modal {open} title="What the agent remembers" width="md" {onclose}>
  {#if error !== ''}
    <p class="notice notice-error" role="alert">{error}</p>
  {:else if items === null}
    <p class="muted"><span class="spinner"></span> Loading…</p>
  {:else if items.length === 0}
    <p class="muted">Nothing yet. The agent keeps what it learns about this workspace while it works.</p>
  {:else}
    <ul class="memories">
      {#each items as memory (memory.id)}
        <li>
          <div class="memory">
            <p class="fact">{memory.fact}</p>
            {#if memory.sources.length > 0}
              <p class="sources">
                From
                {#each memory.sources as source, at (source)}{at > 0 ? ', ' : ' '}{#if workspace.entry(source)}<button
                      type="button"
                      class="source"
                      onclick={() => show(source)}>{name(source)}</button
                    >{:else}{name(source)}{/if}{/each}
              </p>
            {/if}
          </div>
          {#if session.canWrite}
            <button type="button" class="btn btn-sm" onclick={() => forget(memory)}>Forget</button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</Modal>

<style>
  .memories {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .memories > li {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 12px 0;
    border-bottom: 1px solid var(--border);
  }

  .memories > li:last-child {
    border-bottom: 0;
  }

  .memory {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .fact {
    overflow-wrap: anywhere;
    text-wrap: pretty;
  }

  .sources {
    font-size: 13px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .source {
    display: inline;
    padding: 0;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    text-align: start;
    text-decoration: underline;
    text-decoration-color: var(--link-underline);
    text-underline-offset: 2px;
  }
</style>
