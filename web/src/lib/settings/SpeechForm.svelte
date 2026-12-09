<script lang="ts">
  import { TriangleAlert } from '@lucide/svelte';
  import { type EndpointField, type SttMode } from '../api';
  import { requirements } from '../stores/requirements.svelte';
  import TermsEditor from './TermsEditor.svelte';
  import type { SettingsDraft } from './draft.svelte';

  // `terms` adds the workspace's term list: Settings shows it, the first-run setup does not.
  let { draft, terms = false }: { draft: SettingsDraft; terms?: boolean } = $props();

  const modes: { value: SttMode; label: string; detail: string }[] = [
    { value: 'local', label: 'Local (whisper.cpp)', detail: 'Transcribes on this computer. Nothing leaves it.' },
    { value: 'remote', label: 'Remote endpoint', detail: 'Sends the audio to an OpenAI-compatible transcription endpoint.' },
    { value: 'chat', label: 'Chat model', detail: 'Sends the audio to the chat model under Chat model.' },
  ];
  const selected = $derived(modes.find((m) => m.value === draft.value.stt.mode) ?? modes[0]);

  const serverHint = 'Set by the server';

  function sttOverridden(field: EndpointField): boolean {
    return draft.value.stt.overridden.includes(field);
  }

  const whisper = $derived(requirements.get('whisper'));
  const diarization = $derived(requirements.get('diarization'));
  const installedModels = $derived(
    (requirements.get('whisper_model')?.models ?? []).filter((m) => m.installed).map((m) => m.name),
  );
  // Keep a model the file names even when it is not installed, so saving does not lose it.
  const modelOptions = $derived(
    draft.value.stt.local.model && !installedModels.includes(draft.value.stt.local.model)
      ? [draft.value.stt.local.model, ...installedModels]
      : installedModels,
  );
</script>

<div class="stack">
  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="stt-mode">Mode</label>
      <span class="setting-desc">{selected?.detail}</span>
    </div>
    <div class="setting-control">
      <select id="stt-mode" class="select" bind:value={draft.value.stt.mode}>
        {#each modes as option (option.value)}
          <option value={option.value}>{option.label}</option>
        {/each}
      </select>
    </div>
  </div>

  <div class="setting">
    <div class="setting-text">
      <label class="setting-label" for="stt-language">Language</label>
      <span class="setting-desc">ISO 639-1 code, for example id. Empty: detect it.</span>
    </div>
    <div class="setting-control">
      <input id="stt-language" class="input" bind:value={draft.value.stt.language} placeholder="Detect" />
    </div>
  </div>

  {#if draft.value.stt.mode === 'local'}
    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="stt-model">Whisper model</label>
        <span class="setting-desc">The model that transcribes on this computer.</span>
      </div>
      <div class="setting-control">
        <select
          id="stt-model"
          class="select"
          bind:value={draft.value.stt.local.model}
          disabled={modelOptions.length === 0}
        >
          {#each modelOptions as name (name)}
            <option value={name}>{name}</option>
          {/each}
        </select>
      </div>
    </div>
    {#if whisper?.status !== 'ok'}
      <p class="notice notice-warn">
        <TriangleAlert size={14} aria-hidden="true" />
        whisper.cpp is not installed. Install it under Requirements, then choose a model here.
      </p>
    {:else if modelOptions.length === 0}
      <p class="notice notice-warn">
        <TriangleAlert size={14} aria-hidden="true" />
        No model is installed yet. Download one under Requirements.
      </p>
    {/if}

    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="stt-speakers">Tell the speakers apart</label>
        <span class="setting-desc">
          {diarization?.status === 'ok'
            ? 'Each part of the transcript is labelled with its speaker.'
            : 'Needs the diarization requirement. Until it is installed, the transcript has no speaker names.'}
        </span>
      </div>
      <div class="setting-control">
        <span class="switch">
          <input id="stt-speakers" type="checkbox" role="switch" bind:checked={draft.value.stt.speakers} />
        </span>
      </div>
    </div>

    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="stt-vad">Skip silence (Silero VAD)</label>
        <span class="setting-desc">Faster, and fewer invented words in quiet parts of a recording.</span>
      </div>
      <div class="setting-control">
        <span class="switch">
          <input id="stt-vad" type="checkbox" role="switch" bind:checked={draft.value.stt.vad} />
        </span>
      </div>
    </div>
  {:else if draft.value.stt.mode === 'remote'}
    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="stt-url">Base URL</label>
        <span class="setting-desc">{sttOverridden('base_url') ? serverHint : 'OpenAI-compatible endpoint.'}</span>
      </div>
      <div class="setting-control">
        <input
          id="stt-url"
          class="input"
          type="url"
          bind:value={draft.value.stt.remote.base_url}
          placeholder="https://api.openai.com/v1"
          disabled={sttOverridden('base_url')}
        />
      </div>
    </div>

    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="stt-key">API key</label>
        {#if sttOverridden('api_key')}
          <span class="setting-desc">{serverHint}</span>
        {:else if draft.sttKeyWillClear}
          <span class="setting-desc danger-text">The URL changed: the saved key is removed unless you type a new one.</span>
        {:else}
          <span class="setting-desc">
            {draft.value.stt.remote.api_key_set && draft.sttApiKeyInput === null ? 'Saved.' : 'Not set.'}
          </span>
        {/if}
      </div>
      {#if !sttOverridden('api_key')}
        <div class="setting-control">
          <input
            id="stt-key"
            class="input"
            type="password"
            autocomplete="off"
            value={draft.sttApiKeyInput ?? ''}
            oninput={(e) => (draft.sttApiKeyInput = e.currentTarget.value)}
            placeholder={draft.value.stt.remote.api_key_set ? 'Saved. Type to replace.' : 'Not set'}
          />
        </div>
      {/if}
    </div>

    <div class="setting">
      <div class="setting-text">
        <label class="setting-label" for="stt-remote-model">Model</label>
        <span class="setting-desc">{sttOverridden('model') ? serverHint : 'For example whisper-1.'}</span>
      </div>
      <div class="setting-control">
        <input
          id="stt-remote-model"
          class="input"
          bind:value={draft.value.stt.remote.model}
          placeholder="e.g. whisper-1"
          disabled={sttOverridden('model')}
        />
      </div>
    </div>
  {:else}
    <p class="notice">
      The audio goes to the chat model set under Chat model. Its audio input must be supported by that model.
    </p>
  {/if}

  {#if terms}
    <TermsEditor />
  {/if}
</div>
