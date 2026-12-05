<script lang="ts">
  import { X } from '@lucide/svelte';
  import { toasts } from '../stores/toasts.svelte';
</script>

<div class="toasts" aria-live="polite">
  {#each toasts.items as toast (toast.id)}
    <div class="toast toast-{toast.kind}" role={toast.kind === 'error' ? 'alert' : 'status'}>
      <span class="toast-text">{toast.message}</span>
      <button class="icon-btn" aria-label="Dismiss" onclick={() => toasts.dismiss(toast.id)}>
        <X size={14} aria-hidden="true" />
      </button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    right: 16px;
    bottom: 36px;
    z-index: 1000;
    display: flex;
    flex-direction: column;
    gap: 8px;
    max-width: min(380px, calc(100vw - 32px));
    pointer-events: none;
  }

  .toast {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 8px 8px 8px 12px;
    border-radius: var(--radius);
    border: 1px solid var(--border-strong);
    background: var(--bg-elev);
    box-shadow: var(--shadow);
    pointer-events: auto;
  }

  .toast-error {
    border-color: var(--danger);
  }

  .toast-ok {
    border-color: var(--ok);
  }

  .toast-text {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
    padding-top: 2px;
  }
</style>
