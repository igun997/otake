<script lang="ts">
  import { X } from '@lucide/svelte';
  import { toasts } from '../stores/toasts.svelte';
</script>

<div class="toasts" aria-live="polite">
  {#each toasts.items as toast (toast.id)}
    <div class="toast" role={toast.kind === 'error' ? 'alert' : 'status'}>
      <span class="dot dot-{toast.kind}" aria-hidden="true"></span>
      <span class="toast-text">{toast.message}</span>
      <button class="dismiss" aria-label="Dismiss" onclick={() => toasts.dismiss(toast.id)}>
        <X size={14} aria-hidden="true" />
      </button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    left: 50%;
    bottom: 16px;
    transform: translateX(-50%);
    z-index: 1000;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    width: max-content;
    max-width: min(560px, calc(100vw - 32px));
    pointer-events: none;
  }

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
</style>
