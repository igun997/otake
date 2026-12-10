<script lang="ts">
  import type { SettingsDraft } from './draft.svelte';

  let { draft }: { draft: SettingsDraft } = $props();

  type MediaKey = 'image' | 'audio' | 'video';
  const mediaRows: { key: MediaKey; label: string; reference: string; advanced: string }[] = [
    {
      key: 'image',
      label: 'Images',
      reference: 'Indexed by file name and by the notes that embed the picture.',
      advanced: 'The model describes each picture, and the description is indexed.',
    },
    {
      key: 'audio',
      label: 'Audio',
      reference: 'Indexed by file name and by the notes that embed the file.',
      advanced: 'Transcribed with the speech to text. With a chat model set, the transcript is also summarised.',
    },
    {
      key: 'video',
      label: 'Video',
      reference: 'Indexed by file name and by the notes that embed the file.',
      advanced: 'Key frames go to the chat model, and the audio track is transcribed with the speech to text.',
    },
  ];
</script>

<div class="stack">
  <p class="field-hint">
    <em>Reference only</em> indexes files by name and by the notes that embed them. <em>Advanced</em> sends the
    file to the chat model, and its description or transcript is indexed.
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
            <span>Reference only</span>
          </label>
          <label class="segment">
            <input
              type="radio"
              name="media-{row.key}"
              checked={draft.value.media[row.key] === 'advanced'}
              onchange={() => (draft.value.media[row.key] = 'advanced')}
            />
            <span>Advanced</span>
          </label>
        </div>
      </div>
    </div>
  {/each}

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="media-pdf">Extract text from documents</label>
      <span class="setting-desc">The text of PDF, Word and PowerPoint files is indexed, so search finds words inside them.</span>
    </div>
    <div class="setting-control">
      <span class="switch">
        <input id="media-pdf" type="checkbox" role="switch" bind:checked={draft.value.media.pdf_text} />
      </span>
    </div>
  </div>
</div>
