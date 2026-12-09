<script lang="ts">
  import { X } from '@lucide/svelte';
  import { toasts } from '../stores/toasts.svelte';

  // The messages on show, each with its way to dismiss it. Drawn by the toast box of the page
  // (ui/Toasts.svelte) and, while a dialog is open, by that dialog (ui/Modal.svelte).
</script>

{#each toasts.items as toast (toast.id)}
  <div class="toast" role={toast.kind === 'error' ? 'alert' : undefined}>
    <span class="dot dot-{toast.kind}" aria-hidden="true"></span>
    <span class="toast-text">{toast.message}</span>
    <button type="button" class="dismiss" aria-label="Dismiss" onclick={() => toasts.dismiss(toast.id)}>
      <X size={14} aria-hidden="true" />
    </button>
  </div>
{/each}

<style>
  .toast {
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: 100%;
    padding: 8px 6px 8px 12px;
    border-radius: var(--radius);
    background: var(--bg-toast);
    color: var(--text-toast);
    font-size: 14px;
    box-shadow: var(--shadow);
    pointer-events: auto;
  }

  .dot {
    width: 7px;
    height: 7px;
    flex: none;
    border-radius: 50%;
    background: var(--text-faint);
  }

  .dot-ok {
    background: var(--ok);
  }

  .dot-error {
    background: var(--danger);
  }

  .toast-text {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .dismiss {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex: none;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-toast);
    opacity: 0.7;
  }

  .dismiss:hover {
    opacity: 1;
    background: var(--bg-hover);
  }

  /* A finger needs a 44 px target: the icon keeps its size and the area reaches past its edge. */
  @media (pointer: coarse) {
    .dismiss {
      position: relative;
      width: 36px;
      height: 36px;
    }

    .dismiss::after {
      content: '';
      position: absolute;
      inset: -4px;
    }
  }
</style>
