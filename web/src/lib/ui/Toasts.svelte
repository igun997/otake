<script lang="ts">
  import { toasts } from '../stores/toasts.svelte';
  import ToastItems from './ToastItems.svelte';

  // A manual popover in the top layer. Not while a modal dialog is open: it makes the page inert, so a
  // toast here could not be read or dismissed. The dialog shows the messages itself then (ui/Modal.svelte);
  // what is left when it closes shows here. Each change to the list or to a dialog moves the box to the top.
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
  <ToastItems />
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
    bottom: calc(16px + var(--foot-h) + env(safe-area-inset-bottom));
    transform: translateX(-50%);
    z-index: var(--z-toast);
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

  /* A phone: the toasts stand over the upload tray when it is open, which the tray reports in
     --upload-tray-h, and keep to the window's width. */
  @media (max-width: 767px) {
    .toasts {
      bottom: calc(16px + var(--foot-h) + env(safe-area-inset-bottom) + var(--upload-tray-h, 0px));
      max-width: calc(100dvw - 32px);
    }
  }
</style>
