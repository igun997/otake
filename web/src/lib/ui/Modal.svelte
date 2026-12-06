<script lang="ts">
  import { tick } from 'svelte';
  import type { Snippet } from 'svelte';
  import { X } from '@lucide/svelte';

  let {
    open = $bindable(false),
    title,
    width = 'md',
    align = 'center',
    bare = false,
    closable = true,
    onclose,
    children,
  }: {
    open?: boolean;
    title: string;
    /** sm 400px (prompts), md 520px (forms), lg 760px (diagram), search 620px, settings 1150 by 715px. */
    width?: 'sm' | 'md' | 'lg' | 'search' | 'settings';
    align?: 'center' | 'top';
    /** No header: the content draws its own layout. The title is still read by screen readers. */
    bare?: boolean;
    /** Shows the close button. Bare dialogs place it in their top right corner. */
    closable?: boolean;
    onclose?: () => void;
    children: Snippet;
  } = $props();

  let dialog = $state<HTMLDialogElement>();
  const titleId = `modal-title-${Math.random().toString(36).slice(2, 9)}`;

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
      {#if bare && closable}
        <button class="icon-btn modal-close" aria-label="Close" onclick={() => dialog?.close()}>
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
    padding: 0;
  }

  .modal-sm {
    width: min(400px, calc(100vw - 32px));
  }

  .modal-md {
    width: min(520px, calc(100vw - 32px));
  }

  .modal-lg {
    width: min(760px, calc(100vw - 32px));
  }

  .modal-search {
    width: min(620px, calc(100vw - 32px));
  }

  .modal-settings {
    width: min(1150px, calc(100vw - 96px));
    height: min(715px, calc(100vh - 96px));
  }

  @media (max-width: 720px) {
    .modal-settings {
      width: calc(100vw - 24px);
      height: calc(100vh - 24px);
    }
  }

  .modal-top {
    margin-block: 12vh auto;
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

  .modal-bare .modal-body {
    flex: 1 1 auto;
    gap: 0;
    padding: 0;
  }

  .modal-close {
    position: absolute;
    top: 12px;
    right: 12px;
    z-index: 1;
    background: var(--bg-elev);
    box-shadow: var(--shadow);
  }
</style>
