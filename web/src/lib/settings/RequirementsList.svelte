<script lang="ts">
  import { onMount } from 'svelte';
  import { requirements } from '../stores/requirements.svelte';
  import RequirementCard from './RequirementCard.svelte';

  onMount(() => {
    void requirements.load();
  });
</script>

<div class="req-list" aria-label="Requirements">
  {#if !requirements.loaded}
    <p class="field-hint"><span class="spinner"></span> Checking what is installed…</p>
  {:else if requirements.error}
    <p class="notice notice-error" role="alert">{requirements.error}</p>
  {:else}
    {#each requirements.list as req (req.id)}
      <RequirementCard {req} />
    {/each}
  {/if}
</div>

<style>
  .req-list {
    min-width: 0;
  }
</style>
