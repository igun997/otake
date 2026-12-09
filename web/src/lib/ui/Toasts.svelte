<script lang="ts">
  import { X } from '@lucide/svelte';
  import { toasts } from '../stores/toasts.svelte';

  // A manual popover in the top layer, so an open dialog's backdrop does not hide the toasts. Not while a
  // modal dialog is open: it makes the page inert, so a toast there could not be read or dismissed. Such
  // toasts show when the dialog closes; each change to the list or to a dialog moves the box to the top.
  let box = $state<HTMLElement>();

  function showFor(count: number): void {
    const el = box;
    if (!el) return;
    if (el.matches(':popover-open')) el.hidePopover();
    if (count > 0 && !document.querySelector('dialog:modal')) el.showPopover();
  }

  // The live region is always in the page: the box below is hidden while it is not shown.
  const latest = $derived(toasts.items.at(-1));

  $effect(() => {
    showFor(toasts.items.length);
  });

  $effect(() => {
    const observer = new MutationObserver(() => showFor(toasts.items.length));
    observer.observe(document.body, { attributes: true, attributeFilter: ['open'], subtree: true });
    return () => observer.disconnect();
  });
</script>

<p class="sr-only" aria-live={latest?.kind === 'error' ? 'assertive' : 'polite'}>{latest?.message ?? ''}</p>
<div class="toasts" popover="manual" bind:this={box}>
  {#each toasts.items as toast (toast.id)}
    <div class="toast">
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
    inset: auto;
    margin: 0;
    border: 0;
    padding: 0;
    background: transparent;
    color: inherit;
    overflow: visible;
    left: 50%;
    bottom: calc(16px + env(safe-area-inset-bottom));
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

  .toasts:not(:popover-open) {
    display: none;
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

  /* A phone: the toasts stand over the upload tray when it is open, which the tray reports in
     --upload-tray-h, and keep to the window's width. */
  @media (max-width: 767px) {
    .toasts {
      bottom: calc(16px + env(safe-area-inset-bottom) + var(--upload-tray-h, 0px));
      max-width: calc(100dvw - 32px);
    }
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
