<script lang="ts">
  import type { SettingsDraft } from './draft.svelte';

  let { draft }: { draft: SettingsDraft } = $props();

  type MediaKey = 'image' | 'audio' | 'video';
  const mediaRows: { key: MediaKey; label: string; reference: string; advanced: string }[] = [
    {
      key: 'image',
      label: 'Images',
      reference: 'Kept as it is and found by its name. Describe one from its page when you want it.',
      advanced: 'Every picture is described by the chat model as it arrives, and the description is indexed.',
    },
    {
      key: 'audio',
      label: 'Audio',
      reference: 'Kept as it is and found by its name. Transcribe one from its page when you want it.',
      advanced: 'Every recording is transcribed as it arrives. With a chat model set, the transcript is also summarised.',
    },
    {
      key: 'video',
      label: 'Video',
      reference: 'Kept as it is and found by its name. Transcribe one from its page when you want it.',
      advanced: 'Every video is processed as it arrives: key frames go to the chat model, and the sound is transcribed.',
    },
  ];
</script>

<div class="stack">
  <p class="field-hint">
    <em>Automatic</em> processes every file as it arrives: recordings are transcribed, pictures and videos go to
    the chat model, and what comes of it is indexed. <em>On request</em> leaves files as they are until you ask
    for one from its page.
  </p>

  {#each mediaRows as row (row.key)}
    <div class="setting">
      <div class="setting-text">
        <span class="setting-label" id="media-{row.key}">{row.label}</span>
        <span class="setting-desc">
          {draft.value.media[row.key] === 'advanced' ? row.advanced : row.reference}
        </span>
      </div>
      <div class="setting-control">
        <div class="segmented" role="radiogroup" aria-labelledby="media-{row.key}">
          <label class="segment">
            <input
              type="radio"
              name="media-{row.key}"
              checked={draft.value.media[row.key] === 'reference'}
              onchange={() => (draft.value.media[row.key] = 'reference')}
            />
            <span>On request</span>
          </label>
          <label class="segment">
            <input
              type="radio"
              name="media-{row.key}"
              checked={draft.value.media[row.key] === 'advanced'}
              onchange={() => (draft.value.media[row.key] = 'advanced')}
            />
            <span>Automatic</span>
          </label>
        </div>
      </div>
    </div>
  {/each}

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="media-pdf">Extract text from documents</label>
      <span class="setting-desc">The text of PDF, Word, PowerPoint and Excel files, and of CSV and text files, is indexed, so search finds words inside them.</span>
    </div>
    <div class="setting-control">
      <span class="switch">
        <input id="media-pdf" type="checkbox" role="switch" bind:checked={draft.value.media.pdf_text} />
      </span>
    </div>
  </div>
</div>
