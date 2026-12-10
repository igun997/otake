<script lang="ts">
  import { tick, untrack } from 'svelte';
  import type { Snippet } from 'svelte';
  import { X } from '@lucide/svelte';
  import { modals } from '../stores/modals.svelte';
  import ToastItems from './ToastItems.svelte';

  let {
    open = $bindable(false),
    title,
    width = 'md',
    align = 'center',
    bare = false,
    closable = true,
    instant = false,
    onclose,
    children,
  }: {
    open?: boolean;
    title: string;
    /**
     * sm 400px (prompts), md 520px (forms and lists), lg 760px (diagram), search 620px at the top,
     * settings 1150 by 715px. On a phone md, lg and settings fill the window; search takes its full width.
     */
    width?: 'sm' | 'md' | 'lg' | 'search' | 'settings' | 'agent';
    align?: 'center' | 'top';
    /** No header: the content draws its own layout. The title is still read by screen readers. */
    bare?: boolean;
    /**
     * Shows the close button. Bare dialogs place it in their top right corner. A bare dialog with
     * closable false shows it anyway where there is a finger instead of a mouse: a touch screen has
     * no Escape key to leave by.
     */
    closable?: boolean;
    /** Asked for from the keyboard, so it comes without its motion. */
    instant?: boolean;
    onclose?: () => void;
    children: Snippet;
  } = $props();

  let dialog = $state<HTMLDialogElement>();
  const titleId = `modal-title-${Math.random().toString(36).slice(2, 9)}`;

  // Messages raised while this dialog is the one in front are shown in it: a toast outside a modal
  // dialog can be neither read out nor dismissed, and what is done in here has no other answer.
  // The list of open dialogs is read while it is changed: untracked, or a dialog opening over
  // another makes each of the two run this again for the other, without end.
  const id = Symbol('modal');
  $effect(() => {
    if (!open) return;
    untrack(() => modals.opened(id));
    return () => modals.closed(id);
  });

  // Keep the native dialog in step with the open flag. showModal() gives focus trapping and Escape.
  $effect(() => {
    const el = dialog;
    if (!el) return;
    if (open && !el.open) {
      el.showModal();
      void tick().then(focusContent);
    } else if (!open && el.open) el.close();
  });

  // showModal() focuses the close button, the first thing in the header. Move focus to the first
  // control of the content instead, unless the content asked for one with autofocus.
  function focusContent(): void {
    const el = dialog;
    if (!el || el.querySelector('[autofocus]')) return;
    el.querySelector<HTMLElement>(
      '.modal-body button:not(:disabled), .modal-body input:not(:disabled), .modal-body select:not(:disabled), .modal-body textarea:not(:disabled)',
    )?.focus();
  }

  function handleClose(): void {
    if (!open) return;
    open = false;
    onclose?.();
  }

  // A click on the dialog itself (not its content) is a click on the backdrop.
  function handleBackdrop(event: MouseEvent): void {
    if (event.target === dialog) dialog?.close();
  }
</script>

<dialog
  bind:this={dialog}
  class="modal modal-{width} modal-{align}"
  class:modal-bare={bare}
  data-instant={instant ? '' : undefined}
  class:modal-fill={width === 'md' || width === 'lg' || width === 'settings' || width === 'agent'}
  aria-labelledby={titleId}
  onclose={handleClose}
  onclick={handleBackdrop}
>
  {#if open}
    <div class="modal-inner">
      {#if bare}
        <h2 id={titleId} class="sr-only">{title}</h2>
      {:else}
        <header class="modal-head">
          <h2 id={titleId}>{title}</h2>
          {#if closable}
            <button class="icon-btn" aria-label="Close" onclick={() => dialog?.close()}>
              <X size={16} aria-hidden="true" />
            </button>
          {/if}
        </header>
      {/if}
      <div class="modal-body">
        {@render children()}
      </div>
      <div class="modal-toasts" aria-live="polite">
        {#if modals.top === id}<ToastItems />{/if}
      </div>
      {#if bare}
        <button
          class="icon-btn modal-close"
          class:modal-close-touch={!closable}
          aria-label="Close"
          onclick={() => dialog?.close()}
        >
          <X size={16} aria-hidden="true" />
        </button>
      {/if}
    </div>
  {/if}
</dialog>

<style>
  .modal {
    width: 100%;
    max-width: none;
    /* Dialogs use the dynamic viewport: a phone's address bar comes and goes. */
    max-height: calc(100dvh - 48px);
    padding: 0;
  }

  .modal-sm {
    width: min(400px, calc(100dvw - 32px));
  }

  .modal-md {
    width: min(520px, calc(100dvw - 32px));
  }

  .modal-lg {
    width: min(760px, calc(100dvw - 32px));
  }

  .modal-search {
    width: min(620px, calc(100dvw - 32px));
  }

  /* The agent's sheet, most of the window. It arrives from the dock at the foot; asked for
     from the keyboard it is just there, and it always leaves at once. */
  .modal-agent {
    width: min(980px, calc(100dvw - 48px));
    height: min(880px, calc(100dvh - 64px));
    border-radius: 24px;
  }

  .modal-agent[open]:not([data-instant]) {
    opacity: 1;
    transform-origin: center bottom;
    transition-property: opacity, scale, translate;
    transition-duration: 240ms;
    transition-timing-function: var(--ease);
  }

  @starting-style {
    .modal-agent[open]:not([data-instant]) {
      opacity: 0;
    }
  }

  @media (prefers-reduced-motion: no-preference) {
    .modal-agent[open]:not([data-instant]) {
      scale: 1;
      translate: 0 0;
    }

    @starting-style {
      .modal-agent[open]:not([data-instant]) {
        scale: 0.96;
        translate: 0 12px;
      }
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .modal-agent[open]:not([data-instant]) {
      transition-duration: 100ms;
    }
  }

  .modal-agent::backdrop {
    backdrop-filter: blur(3px);
  }

  .modal-settings {
    width: min(1150px, calc(100dvw - 96px));
    height: min(715px, calc(100dvh - 96px));
  }

  .modal-top {
    margin-block: 12dvh auto;
  }

  .modal-inner {
    position: relative;
    display: flex;
    flex-direction: column;
    min-height: 0;
    height: 100%;
    max-height: 100%;
  }

  .modal-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 12px 6px 20px;
  }

  .modal-head h2 {
    font-size: 16px;
    font-weight: 600;
  }

  .modal-body {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-height: 0;
    padding: 8px 20px 20px;
    overflow: auto;
  }

  /* Only this dialog's own body: a dialog opened from inside a bare one keeps its padding. */
  .modal-bare > .modal-inner > .modal-body {
    flex: 1 1 auto;
    gap: 0;
    padding: 0;
  }

  .modal-close {
    position: absolute;
    top: 12px;
    right: 12px;
    z-index: 1;
    background: var(--bg-modal);
  }

  /* Hidden with a mouse, where the Escape key is the way out. */
  .modal-close-touch {
    display: none;
  }

  /* A phone's window, or a short landscape one. Large dialogs fill it; the page under them is not
     shown. The edges stay clear of the notch and the home bar, so the padding is the safe area. */
  @media (max-width: 767px), (pointer: coarse) and (max-height: 500px) {
    .modal-fill {
      inset: 0;
      width: 100dvw;
      height: 100dvh;
      max-width: none;
      max-height: none;
      margin: 0;
      border-radius: 0;
      padding: env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom)
        env(safe-area-inset-left);
    }

    /* The search kinds sit at the top edge of the window, the full width of it. */
    .modal-search {
      width: 100dvw;
      max-width: none;
      max-height: 100dvh;
      margin: 0;
      padding: env(safe-area-inset-top) env(safe-area-inset-right) 0 env(safe-area-inset-left);
      border-radius: 0 0 var(--radius-xl) var(--radius-xl);
    }

    .modal-top {
      margin-block: 0 auto;
    }

    /* The query stays put; the results under it scroll. */
    .modal-search.modal-bare > .modal-inner > .modal-body {
      overflow: hidden;
    }

    .modal-close-touch {
      display: inline-flex;
    }
  }

  @media (pointer: coarse) {
    .modal-close-touch {
      display: inline-flex;
    }
  }

  /* Messages over the foot of the dialog, where the page shows its toasts. Only they take input. */
  .modal-toasts {
    position: absolute;
    inset: auto 16px calc(16px + env(safe-area-inset-bottom, 0px));
    z-index: 2;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    pointer-events: none;
  }
</style>
