<script lang="ts">
  import { TriangleAlert } from '@lucide/svelte';
  import { api, type MediaMode, type Settings } from '../api';
  import { errorMessage } from '../util';
  import type { SettingsDraft } from './draft.svelte';

  let { draft, ffmpeg }: { draft: SettingsDraft; ffmpeg: boolean | null } = $props();

  type MediaKey = 'image' | 'audio' | 'video';
  const mediaRows: { key: MediaKey; label: string }[] = [
    { key: 'image', label: 'Images' },
    { key: 'audio', label: 'Audio' },
    { key: 'video', label: 'Video' },
  ];

  const envHint = "Set by the server's environment";

  function isOverridden(field: Settings['llm']['overridden'][number]): boolean {
    return draft.value.llm.overridden.includes(field);
  }

  const anyAdvanced = $derived(
    (Object.keys(draft.value.media) as (keyof typeof draft.value.media)[]).some(
      (k) => k !== 'pdf_text' && draft.value.media[k] === 'advanced',
    ),
  );

  function setMode(key: MediaKey, mode: MediaMode): void {
    draft.value.media[key] = mode;
  }

  let testing = $state(false);
  let testResult = $state<{ ok: boolean; message: string } | null>(null);

  async function test(): Promise<void> {
    testing = true;
    testResult = null;
    const body: { base_url?: string; model?: string; api_key?: string } = {};
    if (!isOverridden('base_url')) body.base_url = draft.value.llm.base_url;
    if (!isOverridden('model')) body.model = draft.value.llm.model;
    if (!isOverridden('api_key') && draft.apiKeyInput !== null) body.api_key = draft.apiKeyInput;
    try {
      const res = await api.testLlm(body);
      testResult = { ok: res.ok, message: res.ok ? `${res.model}: ${res.message}` : res.message };
    } catch (err) {
      testResult = { ok: false, message: errorMessage(err) };
    } finally {
      testing = false;
    }
  }
</script>

<fieldset class="group">
  <legend>Media</legend>
  <p class="field-hint">
    <em>Reference only</em> indexes files by name and by the notes that embed them. <em>Advanced</em> sends the
    file to the multimodal model; its description or transcript is indexed.
  </p>

  {#each mediaRows as row (row.key)}
    <div class="media-row">
      <span class="media-label" id="media-{row.key}">{row.label}</span>
      <div class="segmented" role="radiogroup" aria-labelledby="media-{row.key}">
        <label class="segment">
          <input
            type="radio"
            name="media-{row.key}"
            checked={draft.value.media[row.key] === 'reference'}
            onchange={() => setMode(row.key, 'reference')}
          />
          <span>Reference only</span>
        </label>
        <label class="segment">
          <input
            type="radio"
            name="media-{row.key}"
            checked={draft.value.media[row.key] === 'advanced'}
            onchange={() => setMode(row.key, 'advanced')}
          />
          <span>Advanced (multimodal AI)</span>
        </label>
      </div>
    </div>
  {/each}

  <label class="choice">
    <input type="checkbox" bind:checked={draft.value.media.pdf_text} />
    <span>Extract text from PDFs</span>
  </label>
</fieldset>

{#if anyAdvanced}
  <fieldset class="group">
    <legend>Model</legend>

    {#if ffmpeg === false}
      <p class="notice notice-warn" role="note">
        <TriangleAlert size={14} aria-hidden="true" />
        ffmpeg was not found. Video frames and format conversion need ffmpeg.
      </p>
    {/if}

    <label class="field">
      <span>Base URL</span>
      <input
        class="input"
        type="url"
        bind:value={draft.value.llm.base_url}
        placeholder="https://api.openai.com/v1"
        disabled={isOverridden('base_url')}
      />
      <span class="field-hint">{isOverridden('base_url') ? envHint : 'OpenAI-compatible endpoint.'}</span>
    </label>

    {#if isOverridden('api_key')}
      <div class="field">
        <span>API key</span>
        <span class="field-hint">{envHint}</span>
      </div>
    {:else}
      <label class="field">
        <span>API key</span>
        <input
          class="input"
          type="password"
          autocomplete="off"
          value={draft.apiKeyInput ?? ''}
          oninput={(e) => (draft.apiKeyInput = e.currentTarget.value)}
          placeholder={draft.value.llm.api_key_set ? 'Saved. Type to replace.' : 'Not set'}
        />
        {#if draft.value.llm.api_key_set && draft.apiKeyInput === null}
          <span class="field-hint">saved</span>
        {/if}
      </label>
    {/if}

    <label class="field">
      <span>Model</span>
      <input
        class="input"
        bind:value={draft.value.llm.model}
        placeholder="A multimodal chat model"
        disabled={isOverridden('model')}
      />
      {#if isOverridden('model')}<span class="field-hint">{envHint}</span>{/if}
    </label>

    <label class="field">
      <span>Audio strategy</span>
      <select class="select" bind:value={draft.value.llm.audio_strategy}>
        <option value="chat">Chat (audio input)</option>
        <option value="transcription">Transcription endpoint</option>
      </select>
    </label>

    {#if draft.value.llm.audio_strategy === 'transcription'}
      <label class="field">
        <span>Transcription model</span>
        <input class="input" bind:value={draft.value.llm.transcription_model} />
      </label>
    {/if}

    <label class="field">
      <span>Video strategy</span>
      <select class="select" bind:value={draft.value.llm.video_strategy}>
        <option value="frames">Key frames and audio track</option>
        <option value="video_url">Whole file</option>
      </select>
    </label>

    {#if draft.value.llm.video_strategy === 'frames'}
      <label class="field">
        <span>Frames per video</span>
        <input class="input" type="number" min="1" max="32" step="1" bind:value={draft.value.llm.video_frames} />
      </label>
    {/if}

    <label class="field">
      <span>Max file size (MB)</span>
      <input class="input" type="number" min="1" step="1" bind:value={draft.value.llm.max_file_mb} />
      <span class="field-hint">Larger files are downscaled or refused.</span>
    </label>

    <label class="field">
      <span>Language of generated text</span>
      <input class="input" bind:value={draft.value.llm.language} placeholder="Empty: the model decides" />
    </label>

    <div class="test-row">
      <button class="btn" onclick={test} disabled={testing} aria-busy={testing}>
        {#if testing}<span class="spinner"></span>{/if} Test connection
      </button>
      {#if testResult}
        <span class={testResult.ok ? 'ok-text' : 'danger-text'} role="status">{testResult.message}</span>
      {/if}
    </div>
  </fieldset>
{/if}

<style>
  .media-row {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .media-label {
    font-weight: 600;
  }

  .segmented {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .segment {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 10px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    cursor: pointer;
  }

  .segment:has(input:checked) {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .test-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
</style>
