<script lang="ts">
  import type { PluginOffer } from '../api';
  import Modal from '../ui/Modal.svelte';
  import PluginApprovalList from './PluginApprovalList.svelte';

  // The offer a plugin is installed from: what it asks is shown, and Install sends back exactly that approval.
  let {
    offer,
    busy,
    error,
    oninstall,
    onclose,
  }: {
    offer: PluginOffer | null;
    busy: boolean;
    error: string;
    oninstall: (offer: PluginOffer) => void;
    onclose: () => void;
  } = $props();
</script>

<Modal open={offer !== null} title={offer ? `Install ${offer.manifest.name}` : 'Install plugin'} width="md" {onclose}>
  {#if offer}
    <div class="stack">
      <p>Version {offer.manifest.version} of {offer.manifest.name}, from <code>{offer.manifest.repository}</code>.</p>
      <p class="field-hint">{offer.manifest.description}</p>

      {#if !offer.listed}
        <p class="notice notice-warn" role="note">Nobody reviewed this plugin. Install it only if you trust who made it.</p>
      {/if}
      {#if offer.notes}
        <p class="field-hint">{offer.notes}</p>
      {/if}

      <h4 class="sub-title">It asks for</h4>
      <PluginApprovalList approval={offer.approval} />

      {#if error}
        <p class="notice notice-error" role="alert">{error}</p>
      {/if}

      <div class="dialog-actions">
        <button type="button" class="btn" onclick={onclose}>Cancel</button>
        <button
          type="button"
          class="btn btn-primary"
          disabled={busy}
          aria-busy={busy}
          onclick={() => oninstall(offer)}
        >
          {#if busy}<span class="spinner"></span>{/if} Install
        </button>
      </div>
    </div>
  {/if}
</Modal>

<style>
  .sub-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  code {
    font-family: var(--font-mono);
    font-size: 13px;
    overflow-wrap: anywhere;
  }
</style>
