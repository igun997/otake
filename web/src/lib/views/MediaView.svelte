<script lang="ts">
  import { Download } from '@lucide/svelte';
  import { api, type Kind } from '../api';
  import AiPanel from '../panels/AiPanel.svelte';
  import { meta } from '../stores/meta.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import NoteReader from './NoteReader.svelte';
  import OtherView from './OtherView.svelte';
  import PdfPages from './PdfPages.svelte';
  import ViewHeader from './ViewHeader.svelte';
  import { basename, formatBytes } from '../util';

  let { path, kind }: { path: string; kind: Kind } = $props();

  let fit = $state(true);
  const src = $derived(api.rawUrl(path));
  const data = $derived(meta.path === path ? meta.data : null);

  const KIND_LABEL: Record<Kind, string> = {
    folder: 'Folder',
    note: 'Note',
    image: 'Image',
    pdf: 'PDF',
    document: 'Document',
    audio: 'Audio',
    video: 'Video',
    other: 'File',
  };
  const entry = $derived(workspace.entry(path));
  const size = $derived(entry?.size);

  // A Word or PowerPoint file is shown as the pages it prints as, which the server draws once per
  // content. While they are drawn the view says what is going on; when they cannot be drawn (no
  // LibreOffice, a file that cannot be read) the text is shown, with the reason.
  type Paged =
    | { step: 'waiting'; message: string }
    | { step: 'ready'; data: ArrayBuffer }
    | { step: 'none'; reason: string };
  const paged = $derived(kind === 'document' && /\.(docx|pptx)$/i.test(path));
  const version = $derived(`${entry?.size}:${entry?.mtime}`);
  let pages = $state.raw<Paged | null>(null);
  let asText = $state(false);
  const pdfSource = $derived({ url: src });
  const pagesSource = $derived(pages?.step === 'ready' ? { data: pages.data } : null);

  $effect(() => {
    void version;
    if (!paged) {
      pages = null;
      return;
    }
    const target = path;
    const stop = new AbortController();
    pages = { step: 'waiting', message: 'Preparing the pages' };
    asText = false;
    (async () => {
      try {
        for (;;) {
          const answer = await api.pages(target, stop.signal);
          if ('ready' in answer) {
            pages = { step: 'ready', data: answer.ready };
            return;
          }
          pages = { step: 'waiting', message: answer.pending };
          await new Promise((resolve) => setTimeout(resolve, 1500));
          if (stop.signal.aborted) return;
        }
      } catch (error) {
        if (stop.signal.aborted) return;
        pages = { step: 'none', reason: error instanceof Error ? error.message : 'The pages could not be drawn.' };
      }
    })();
    return () => stop.abort();
  });

  // An office file, a CSV or a text file is read as its extracted text, and so is a file of another kind
  // that a plugin read: once the plugin has text for it, while it reads it, or when that failed. Until then
  // the file is shown as it is (OtherView). When no text came, the reading view says why it is empty.
  const readsText = $derived.by(() => {
    if (kind === 'document') return true;
    const media = data?.media;
    if (kind !== 'other' || !media) return false;
    return media.text !== null || media.status === 'queued' || media.status === 'processing' || media.status === 'failed';
  });
  const documentText = $derived(readsText ? (data?.media?.text ?? null) : null);
  const documentStatus = $derived.by(() => {
    if (!readsText || documentText !== null) return null;
    const media = data?.media;
    if (!media) return 'loading';
    switch (media.status) {
      case 'reference':
        return 'Its text was not extracted. It is found by its name only.';
      case 'queued':
        return 'Waiting for its turn.';
      case 'processing':
        return 'Reading the text…';
      case 'failed':
        return media.error ?? 'The text could not be read.';
      case 'done':
        return 'The file has no text.';
    }
  });
</script>

{#if kind === 'other' && !readsText}
  <OtherView {path} />
{:else}
<div class="media">
  <ViewHeader>
    {#snippet title()}{basename(path)}{/snippet}
    {#snippet actions()}
      <span class="muted">{KIND_LABEL[kind]}{size === undefined ? '' : ` · ${formatBytes(size)}`}</span>
      {#if pagesSource}
        <button type="button" class="btn btn-ghost" aria-pressed={asText} onclick={() => (asText = !asText)}>
          {asText ? 'Pages' : 'Text'}
        </button>
      {/if}
      {#if readsText || kind === 'pdf'}
        <a class="btn btn-ghost" href={src} download={basename(path)}>
          <Download size={14} aria-hidden="true" /> Download
        </a>
      {/if}
    {/snippet}
  </ViewHeader>

  <div class="media-body">
    <div class="viewer" class:document={kind === 'pdf' || readsText}>
      {#if kind === 'image'}
        <div class="image-stage">
          <img class:fit class:actual={!fit} src={src} alt={basename(path)} />
        </div>
        <div class="tools">
          <button class="btn btn-ghost" aria-pressed={!fit} onclick={() => (fit = !fit)}>
            {fit ? 'Actual size' : 'Fit to view'}
          </button>
        </div>
      {:else if kind === 'pdf'}
        <PdfPages source={pdfSource} title={basename(path)} />
      {:else if pagesSource && !asText}
        <PdfPages source={pagesSource} title={basename(path)} />
      {:else if pages?.step === 'waiting'}
        <div class="reading">
          <div class="page">
            <p class="muted" role="status"><span class="spinner"></span> {pages.message}…</p>
          </div>
        </div>
      {:else if readsText}
        <div class="reading">
          <div class="page">
            {#if pages?.step === 'none'}
              <p class="muted why">Shown as its text, not as its pages. {pages.reason}</p>
            {/if}
            {#if documentText !== null}
              <NoteReader doc={{ path, text: documentText }} />
            {:else if documentStatus === 'loading'}
              <p class="muted"><span class="spinner"></span> Loading…</p>
            {:else if data?.media?.status === 'failed'}
              <p class="notice notice-error" role="alert">{documentStatus}</p>
            {:else if documentStatus}
              <p class="muted">{documentStatus}</p>
            {/if}
          </div>
        </div>
      {:else if kind === 'audio'}
        <div class="player">
          <audio controls preload="metadata" src={src}></audio>
        </div>
      {:else if kind === 'video'}
        <div class="player">
          <!-- svelte-ignore a11y_media_has_caption: user media files have no caption track -->
          <video controls preload="metadata" src={src}></video>
        </div>
      {/if}
    </div>

    <!-- A document and a PDF are read in the viewer itself: a second copy of the text beside it says nothing. -->
    {#if !readsText && kind !== 'pdf'}
      <aside class="side" aria-label="File details">
        <AiPanel {path} {kind} media={data?.media ?? null} minutes={data?.minutes ?? null} />
      </aside>
    {/if}
  </div>
</div>
{/if}

<style>
  .media {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .media-body {
    flex: 1;
    min-height: 0;
    display: flex;
  }

  .viewer {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .image-stage {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: grid;
    place-items: center;
    padding: 16px;
  }

  .image-stage img {
    display: block;
    border-radius: 2px;
  }

  .image-stage img.fit {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  .image-stage img.actual {
    max-width: none;
  }

  .tools {
    display: flex;
    justify-content: center;
    padding: 6px;
    border-top: 1px solid var(--border);
  }


  /* The extracted text reads like a note: the same page, scrolled inside the viewer. */
  .reading {
    flex: 1;
    min-height: 0;
    overflow: auto;
    container-type: inline-size;
  }

  .reading .page {
    max-width: calc(var(--page-w) + 2 * var(--page-pad));
    margin: 0 auto;
    padding: 48px var(--page-pad) 30dvh;
  }

  @container (max-width: 900px) {
    .reading .page {
      padding-inline: 24px;
    }
  }

  .reading .page > p {
    margin: 0;
  }

  .reading .page > p.why {
    margin-bottom: 24px;
  }

  /* The player is as large as the room it has, never as large as its video: a tall video
     (9:16) is seen whole, not cut off below the window. The one track of the grid has a size
     of its own, so that the video's largest height has something to be a share of. */
  .player {
    flex: 1;
    min-block-size: 0;
    display: grid;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    place-items: center;
    padding: 24px;
  }

  .player video {
    display: block;
    max-inline-size: 100%;
    max-block-size: 100%;
  }

  .side {
    width: var(--right-w);
    flex: none;
    overflow: auto;
    border-left: 1px solid var(--border);
    background: var(--bg);
  }

  /* A phone: the details stack under the player. The player keeps the top of the window, and the
     details scroll below it, so a transcript is read with the player still in reach. */
  @media (max-width: 767px) {
    .media-body {
      flex-direction: column;
    }

    .viewer {
      flex: none;
      max-height: 50dvh;
    }

    .viewer.document {
      flex: 3 1 0;
      max-height: none;
    }

    .image-stage img.fit {
      max-height: 50dvh;
    }

    .player {
      padding: 16px;
    }

    /* Here the viewer is as tall as what it holds, up to half the window: the video is told
       that height itself. */
    .player video {
      max-block-size: calc(50dvh - 32px);
    }

    .player audio {
      width: 100%;
    }

    .side {
      flex: 2 1 0;
      width: auto;
      min-height: 0;
      border-left: 0;
      border-top: 1px solid var(--border);
    }
  }
</style>
