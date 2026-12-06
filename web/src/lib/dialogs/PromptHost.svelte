<script lang="ts">
  import Modal from '../ui/Modal.svelte';
  import { prompts } from '../stores/prompts.svelte';

  let open = $state(false);
  let value = $state('');

  // Mirrors the store: the dialog is open while a prompt is pending.
  $effect(() => {
    const req = prompts.current;
    open = req !== null;
    value = req?.kind === 'text' ? req.value : '';
  });

  function submit(event: SubmitEvent): void {
    event.preventDefault();
    prompts.answerText(value.trim());
  }
</script>

<Modal bind:open title={prompts.current?.title ?? ''} width="sm" onclose={() => prompts.cancel()}>
  {#if prompts.current?.kind === 'text'}
    {@const req = prompts.current}
    <form class="stack" onsubmit={submit}>
      <label class="field">
        <span>{req.label}</span>
        <!-- svelte-ignore a11y_autofocus: a prompt exists to take one answer -->
        <input class="input" bind:value autofocus autocomplete="off" />
      </label>
      <div class="dialog-actions">
        <button type="button" class="btn" onclick={() => prompts.cancel()}>Cancel</button>
        <button type="submit" class="btn btn-primary">{req.okLabel}</button>
      </div>
    </form>
  {:else if prompts.current?.kind === 'confirm'}
    {@const req = prompts.current}
    <div class="stack">
      <p class="message">{req.message}</p>
      <div class="dialog-actions">
        <button type="button" class="btn" onclick={() => prompts.answerConfirm(false)}>Cancel</button>
        <button
          type="button"
          class="btn {req.danger ? 'btn-danger' : 'btn-primary'}"
          onclick={() => prompts.answerConfirm(true)}
        >
          {req.okLabel}
        </button>
      </div>
    </div>
  {/if}
</Modal>

<style>
  .message {
    margin: 0;
    font-size: 14px;
    line-height: 1.5;
    overflow-wrap: anywhere;
  }
</style>
