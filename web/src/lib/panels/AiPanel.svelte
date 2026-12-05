<script lang="ts">
  import { api, type Kind, type MediaState } from '../api';
  import { renderNote } from '../markdown/render';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage, formatTime } from '../util';

  let { path, kind, media }: { path: string; kind: Kind; media: MediaState | null } = $props();

  let html = $state('');
  let busy = $state(false);

  const isPdf = $derived(kind === 'pdf');

  // Renders the generated text (Markdown) like a note.
  $effect(() => {
    const text = media?.text ?? null;
    if (!text) {
      html = '';
      return;
    }
    let current = true;
    renderNote(text, path).then(
      (out) => {
        if (current) html = out;
      },
      (err: unknown) => {
        if (current) toasts.show(errorMessage(err), 'error');
      },
    );
    return () => {
      current = false;
    };
  });

  const modeLabel = $derived.by(() => {
    switch (media?.mode) {
      case 'advanced':
        return 'Advanced (multimodal AI)';
      case 'text':
        return 'Text extraction';
      case 'reference':
        return 'Reference only';
      default:
        return '';
    }
  });

  const statusLabel = $derived.by(() => {
    switch (media?.status) {
      case 'reference':
        return 'Reference only';
      case 'queued':
        return 'Queued';
      case 'processing':
        return 'Processing';
      case 'done':
        return 'Done';
      case 'failed':
        return 'Failed';
      default:
        return '';
    }
  });

  const busyStatus = $derived(media?.status === 'queued' || media?.status === 'processing');
  const processLabel = $derived(media?.status === 'done' || media?.status === 'failed' ? 'Process again' : 'Process with AI');

  async function process(): Promise<void> {
    busy = true;
    try {
      await api.processMedia(path);
      toasts.show('Queued for AI processing.', 'ok');
    } catch (err) {
      toasts.error(err);
    } finally {
      busy = false;
    }
  }
</script>

<section class="ai" aria-labelledby="ai-heading">
  <h2 id="ai-heading">{isPdf ? 'Text' : 'AI'}</h2>

  {#if !media}
    <p class="muted"><span class="spinner"></span> Loading…</p>
  {:else}
    <dl>
      <dt>{isPdf ? 'Extraction' : 'Mode'}</dt>
      <dd>{modeLabel}</dd>
      <dt>Status</dt>
      <dd><span class="badge badge-{media.status}">{statusLabel}</span></dd>
      {#if media.model}
        <dt>Model</dt>
        <dd class="model">{media.model}</dd>
      {/if}
      {#if media.processed_at}
        <dt>Processed</dt>
        <dd>{formatTime(media.processed_at)}</dd>
      {/if}
    </dl>

    {#if media.error}
      <p class="notice notice-error" role="alert">{media.error}</p>
    {/if}

    {#if html}
      <div class="markdown generated">{@html html}</div>
    {/if}

    {#if !isPdf}
      <button class="btn" onclick={process} disabled={busy || busyStatus} aria-busy={busy}>
        {#if busy}<span class="spinner"></span>{/if}
        {processLabel}
      </button>
    {/if}
  {/if}
</section>

<style>
  .ai {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 14px;
  }

  h2 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text-muted);
  }

  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 6px 12px;
    margin: 0;
    font-size: 12px;
  }

  dt {
    color: var(--text-muted);
  }

  dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  dd.model {
    font-family: var(--font-mono);
  }

  .badge {
    display: inline-block;
    padding: 1px 8px;
    border-radius: 999px;
    border: 1px solid var(--border-strong);
    font-size: 11px;
  }

  .badge-done {
    border-color: var(--ok);
    color: var(--ok);
  }

  .badge-failed {
    border-color: var(--danger);
    color: var(--danger);
  }

  .badge-queued,
  .badge-processing {
    border-color: var(--warn);
    color: var(--warn);
  }

  .generated {
    font-size: 13px;
    border-top: 1px solid var(--border);
    padding-top: 12px;
  }

  .ai .btn {
    align-self: flex-start;
  }
</style>
