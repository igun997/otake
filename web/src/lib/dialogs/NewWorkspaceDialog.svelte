<script lang="ts">
  import { untrack } from 'svelte';
  import { createWorkspace } from '../actions';
  import { session } from '../stores/session.svelte';
  import Modal from '../ui/Modal.svelte';
  import FolderBrowser from './FolderBrowser.svelte';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  let name = $state('');
  let location = $state('');
  let busy = $state(false);
  let browseOpen = $state(false);
  const desktop = $derived(session.mode === 'desktop');

  // Every opening starts empty; on the desktop the location starts in the home folder.
  $effect(() => {
    if (open) {
      name = '';
      location = untrack(() => session.app?.home ?? '');
    }
  });

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const trimmed = name.trim();
    if (!trimmed || busy || (desktop && !location)) return;
    busy = true;
    const created = await createWorkspace(trimmed, desktop ? location : undefined);
    busy = false;
    if (created) onclose();
  }
</script>

<Modal {open} title="New workspace" width="md" {onclose}>
  <form class="stack" onsubmit={submit}>
    <label class="field">
      <span>Name</span>
      <input class="input" bind:value={name} autocomplete="off" required />
    </label>

    {#if desktop}
      <div class="field">
        <span>Location</span>
        <div class="location">
          <input class="input" bind:value={location} autocomplete="off" aria-label="Location" />
          <button type="button" class="btn" onclick={() => (browseOpen = true)}>Browse</button>
        </div>
        <span class="field-hint">The workspace is a new folder with this name inside the location.</span>
      </div>
    {:else}
      <p class="field-hint">The workspace is created under {session.app?.root ?? 'the server folder'}.</p>
    {/if}

    <div class="dialog-actions">
      <button type="button" class="btn" onclick={onclose}>Cancel</button>
      <button
        type="submit"
        class="btn btn-primary"
        disabled={busy || !name.trim() || (desktop && !location)}
        aria-busy={busy}
      >
        {#if busy}<span class="spinner"></span>{/if} Create workspace
      </button>
    </div>
  </form>
</Modal>

<FolderBrowser
  bind:open={browseOpen}
  title="Choose the location"
  start={location || undefined}
  selectLabel="Select this folder"
  onselect={(path) => (location = path)}
/>

<style>
  .location {
    display: flex;
    gap: 6px;
  }

  .location .input {
    flex: 1;
    min-width: 0;
  }
</style>
