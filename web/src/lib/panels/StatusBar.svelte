<script lang="ts">
  import { docs } from '../stores/docs.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { vault } from '../stores/vault.svelte';
  import { countWords } from '../util';

  const adapter = $derived(vault.status?.adapter ?? null);
  const engineName = $derived(
    !adapter ? '' : adapter.kind === 'uteke' ? `uteke ${adapter.mode ?? ''}`.trim() : 'Keyword search',
  );
  const stateLabel = $derived(
    adapter?.state === 'ready' ? 'ready' : adapter?.state === 'starting' ? 'starting' : 'unavailable',
  );

  const note = $derived(tabs.active?.kind === 'note' ? docs.get(tabs.active.path) : undefined);
  const text = $derived(note?.text ?? '');
</script>

<footer class="statusbar">
  <button
    class="item adapter"
    title={adapter?.message ?? 'Loading status…'}
    onclick={() => ui.openDialog('settings')}
    aria-label="Knowledge engine: {engineName} {stateLabel}. {adapter?.message ?? ''}"
  >
    <span class="dot dot-{adapter?.state ?? 'starting'}" aria-hidden="true"></span>
    <span>{engineName ? `${engineName} · ${stateLabel}` : 'Loading status…'}</span>
  </button>

  {#if vault.status}
    {@const index = vault.status.index}
    {#if index.total > 0 || index.running}
      <span class="item" title="Indexed notes">
        {#if index.running}<span class="spinner" aria-hidden="true"></span>{/if}
        <span>Index {index.indexed}/{index.total}</span>
        {#if index.failed > 0}<span class="warn-text">· {index.failed} failed</span>{/if}
      </span>
    {/if}
    {#if vault.status.media.queued > 0 || vault.status.media.processing}
      <span class="item" title="AI processing queue">
        <span>Media: {vault.status.media.queued} queued{vault.status.media.processing ? ', 1 processing' : ''}</span>
      </span>
    {/if}
  {/if}

  <span class="spacer"></span>

  {#if note}
    <span class="item muted">{countWords(text)} words · {text.length} characters</span>
  {/if}
</footer>

<style>
  .statusbar {
    height: var(--status-h);
    flex: none;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 0 10px;
    border-top: 1px solid var(--border);
    background: var(--bg-ribbon);
    font-size: 12px;
    color: var(--text-muted);
    white-space: nowrap;
    overflow: hidden;
  }

  .item {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  button.item {
    height: 20px;
    padding: 0 4px;
    border: 0;
    border-radius: 4px;
    background: transparent;
    color: inherit;
  }

  button.item:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .spacer {
    flex: 1;
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-faint);
  }

  .dot-ready {
    background: var(--ok);
  }

  .dot-starting {
    background: var(--warn);
  }

  .dot-unavailable {
    background: var(--danger);
  }
</style>
