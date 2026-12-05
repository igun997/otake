<script lang="ts">
  import type { Snippet } from 'svelte';
  import { X } from '@lucide/svelte';

  let {
    open = $bindable(false),
    title,
    width = 'md',
    align = 'center',
    onclose,
    children,
  }: {
    open?: boolean;
    title: string;
    width?: 'sm' | 'md' | 'lg';
    align?: 'center' | 'top';
    onclose?: () => void;
    children: Snippet;
  } = $props();

  let dialog = $state<HTMLDialogElement>();
  const titleId = `modal-title-${Math.random().toString(36).slice(2, 9)}`;

  // Keep the native dialog in step with the open flag. showModal() gives focus trapping and Escape.
  $effect(() => {
    const el = dialog;
    if (!el) return;
    if (open && !el.open) el.showModal();
    else if (!open && el.open) el.close();
  });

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
  aria-labelledby={titleId}
  onclose={handleClose}
  onclick={handleBackdrop}
>
  {#if open}
    <div class="modal-inner">
      <header class="modal-head">
        <h2 id={titleId}>{title}</h2>
        <button class="icon-btn" aria-label="Close" onclick={() => dialog?.close()}>
          <X size={16} aria-hidden="true" />
        </button>
      </header>
      <div class="modal-body">
        {@render children()}
      </div>
    </div>
  {/if}
</dialog>

<style>
  .modal {
    width: 100%;
  }

  .modal-sm {
    width: min(420px, calc(100vw - 32px));
  }

  .modal-md {
    width: min(560px, calc(100vw - 32px));
  }

  .modal-lg {
    width: min(760px, calc(100vw - 32px));
  }

  .modal-top {
    margin-block: 12vh auto;
  }

  .modal-inner {
    display: flex;
    flex-direction: column;
    min-height: 0;
    max-height: calc(100vh - 48px);
  }

  .modal-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px 10px;
    border-bottom: 1px solid var(--border);
  }

  .modal-head h2 {
    font-size: 15px;
  }

  .modal-body {
    padding: 14px 16px 16px;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
  }
</style>
