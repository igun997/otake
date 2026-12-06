<script lang="ts">
  import { api, type Kind } from '../api';
  import AiPanel from '../panels/AiPanel.svelte';
  import { meta } from '../stores/meta.svelte';
  import { workspace } from '../stores/workspace.svelte';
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
    audio: 'Audio',
    video: 'Video',
    other: 'File',
  };
  const size = $derived(workspace.entry(path)?.size);
</script>

<div class="media">
  <ViewHeader>
    {#snippet title()}{basename(path)}{/snippet}
    {#snippet actions()}
      <span class="muted">{KIND_LABEL[kind]}{size === undefined ? '' : ` · ${formatBytes(size)}`}</span>
    {/snippet}
  </ViewHeader>

  <div class="media-body">
    <div class="viewer">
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
        <iframe class="pdf" src={src} title={basename(path)}></iframe>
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

    <aside class="side" aria-label="File details">
      <AiPanel {path} {kind} media={data?.media ?? null} minutes={data?.minutes ?? null} />
    </aside>
  </div>
</div>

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

  .pdf {
    flex: 1;
    width: 100%;
    border: 0;
    background: var(--bg-elev);
  }

  .player {
    flex: 1;
    display: grid;
    place-items: center;
    padding: 24px;
  }

  .player video {
    max-width: 100%;
    max-height: 100%;
  }

  .side {
    width: var(--right-w);
    flex: none;
    overflow: auto;
    border-left: 1px solid var(--border);
    background: var(--bg);
  }
</style>
