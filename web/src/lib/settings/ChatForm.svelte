<script lang="ts">
  import { TriangleAlert } from '@lucide/svelte';
  import { api, type EndpointField } from '../api';
  import { errorMessage } from '../util';
  import type { SettingsDraft } from './draft.svelte';

  let { draft, ffmpeg }: { draft: SettingsDraft; ffmpeg: boolean | null } = $props();

  const envHint = "Set by the server's environment";

  function isOverridden(field: EndpointField): boolean {
    return draft.value.llm.overridden.includes(field);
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

<div class="stack">
  <p class="field-hint">
    Used for advanced media, chat speech to text, and the summaries of meeting minutes.
  </p>

  {#if ffmpeg === false}
    <p class="notice notice-warn" role="note">
      <TriangleAlert size={14} aria-hidden="true" />
      ffmpeg was not found. Video frames and format conversion need ffmpeg.
    </p>
  {/if}

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="llm-url">Base URL</label>
      <span class="setting-desc">{isOverridden('base_url') ? envHint : 'OpenAI-compatible endpoint.'}</span>
    </div>
    <div class="setting-control">
      <input
        id="llm-url"
        class="input"
        type="url"
        bind:value={draft.value.llm.base_url}
        placeholder="https://api.openai.com/v1"
        disabled={isOverridden('base_url')}
      />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="llm-key">API key</label>
      {#if isOverridden('api_key')}
        <span class="setting-desc">{envHint}</span>
      {:else if draft.llmKeyWillClear}
        <span class="setting-desc danger-text">The URL changed: the saved key is removed unless you type a new one.</span>
      {:else if draft.value.llm.api_key_set && draft.apiKeyInput === null}
        <span class="setting-desc">Saved.</span>
      {:else}
        <span class="setting-desc">Not set.</span>
      {/if}
    </div>
    {#if !isOverridden('api_key')}
      <div class="setting-control">
        <input
          id="llm-key"
          class="input"
          type="password"
          autocomplete="off"
          value={draft.apiKeyInput ?? ''}
          oninput={(e) => (draft.apiKeyInput = e.currentTarget.value)}
          placeholder={draft.value.llm.api_key_set ? 'Saved. Type to replace.' : 'Not set'}
        />
      </div>
    {/if}
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="llm-model">Model</label>
      <span class="setting-desc">{isOverridden('model') ? envHint : 'A multimodal chat model.'}</span>
    </div>
    <div class="setting-control">
      <input
        id="llm-model"
        class="input"
        bind:value={draft.value.llm.model}
        placeholder="A multimodal chat model"
        disabled={isOverridden('model')}
      />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="llm-video">Video strategy</label>
      <span class="setting-desc">
        {draft.value.llm.video_strategy === 'frames'
          ? 'Sends a few key frames and the audio track.'
          : 'Sends the whole file.'}
      </span>
    </div>
    <div class="setting-control">
      <select id="llm-video" class="select" bind:value={draft.value.llm.video_strategy}>
        <option value="frames">Key frames and audio track</option>
        <option value="video_url">Whole file</option>
      </select>
    </div>
  </div>

  {#if draft.value.llm.video_strategy === 'frames'}
    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="llm-frames">Frames per video</label>
      </div>
      <div class="setting-control">
        <input id="llm-frames" class="input" type="number" min="1" max="32" step="1" bind:value={draft.value.llm.video_frames} />
      </div>
    </div>
  {/if}

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="llm-max">Max file size (MB)</label>
      <span class="setting-desc">Larger files are downscaled or refused.</span>
    </div>
    <div class="setting-control">
      <input id="llm-max" class="input" type="number" min="1" step="1" bind:value={draft.value.llm.max_file_mb} />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="llm-language">Language of generated text</label>
    </div>
    <div class="setting-control">
      <input id="llm-language" class="input" bind:value={draft.value.llm.language} placeholder="The model decides" />
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <span class="setting-label">Connection</span>
      {#if testResult}
        <span class="setting-desc {testResult.ok ? 'ok-text' : 'danger-text'}" role="status">{testResult.message}</span>
      {:else}
        <span class="setting-desc">Checks that the endpoint answers with the model above.</span>
      {/if}
    </div>
    <div class="setting-control">
      <button type="button" class="btn" onclick={test} disabled={testing} aria-busy={testing}>
        {#if testing}<span class="spinner"></span>{/if} Test connection
      </button>
    </div>
  </div>
</div>
