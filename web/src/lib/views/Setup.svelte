<script lang="ts">
  import { ArrowLeft, ArrowRight } from '@lucide/svelte';
  import { untrack } from 'svelte';
  import { api, type Settings } from '../api';
  import ChatForm from '../settings/ChatForm.svelte';
  import EngineForm from '../settings/EngineForm.svelte';
  import MediaForm from '../settings/MediaForm.svelte';
  import RequirementsList from '../settings/RequirementsList.svelte';
  import SpeechForm from '../settings/SpeechForm.svelte';
  import { SettingsDraft } from '../settings/draft.svelte';
  import { requirements } from '../stores/requirements.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { workspace } from '../stores/workspace.svelte';

  let { settings }: { settings: Settings } = $props();

  // The wizard edits its own copy; nothing is saved until the last step (or "Skip setup").
  const draft = new SettingsDraft(untrack(() => settings));
  const titles = ['Requirements', 'Knowledge engine', 'Media', 'Ready to start'];
  let step = $state(0);
  let saving = $state(false);

  void requirements.load();

  const anyAdvanced = $derived(
    draft.value.media.image === 'advanced' ||
      draft.value.media.audio === 'advanced' ||
      draft.value.media.video === 'advanced',
  );
  const needsChat = $derived(anyAdvanced || draft.value.stt.mode === 'chat');

  const engineLabel = $derived(
    draft.value.adapter.kind === 'builtin'
      ? 'Built-in keyword search'
      : draft.value.adapter.uteke.mode === 'external'
        ? 'uteke (external server)'
        : 'uteke (managed)',
  );

  const sttLabel = $derived(
    draft.value.stt.mode === 'local'
      ? 'Local (whisper.cpp)'
      : draft.value.stt.mode === 'remote'
        ? 'Remote endpoint'
        : 'Chat model',
  );

  function modeLabel(mode: 'reference' | 'advanced'): string {
    return mode === 'advanced' ? 'Advanced (multimodal AI)' : 'Reference only';
  }

  async function finish(): Promise<void> {
    saving = true;
    draft.value.setup_done = true;
    try {
      const saved = await api.saveSettings(draft.toPayload());
      await session.finishSetup(saved);
    } catch (err) {
      draft.value.setup_done = false;
      toasts.error(err);
    } finally {
      saving = false;
    }
  }
</script>

<main class="setup">
  <div class="column">
    <header class="head">
      <p class="eyebrow">Step {step + 1} of {titles.length}</p>
      <h1>{titles[step]}</h1>
    </header>

    {#if !session.admin}
      <p class="notice notice-warn" role="note">
        This workspace is not set up yet. An administrator has to finish its setup before it can be used.
      </p>
    {:else if step === 0}
      <RequirementsList />
      <p class="field-hint">Anything missing can be installed later from Settings. Continue without it if you do not need it yet.</p>
    {:else if step === 1}
      <EngineForm {draft} />
    {:else if step === 2}
      <MediaForm {draft} />

      <h3 class="section-title">Speech to text</h3>
      <SpeechForm {draft} />

      {#if needsChat}
        <h3 class="section-title">Chat model</h3>
        <ChatForm {draft} ffmpeg={workspace.status?.ffmpeg ?? null} />
      {/if}
    {:else}
      <dl class="kv">
        <dt>Knowledge engine</dt>
        <dd>{engineLabel}</dd>
        <dt>Images</dt>
        <dd>{modeLabel(draft.value.media.image)}</dd>
        <dt>Audio</dt>
        <dd>{modeLabel(draft.value.media.audio)}</dd>
        <dt>Video</dt>
        <dd>{modeLabel(draft.value.media.video)}</dd>
        <dt>Speech to text</dt>
        <dd>{sttLabel}</dd>
        <dt>Document text</dt>
        <dd>{draft.value.media.pdf_text ? 'Extracted and indexed' : 'Not extracted'}</dd>
        <dt>AI model</dt>
        <dd>
          {#if needsChat}
            {draft.value.llm.model || 'Not set yet (change it in Settings)'}
          {:else}
            Not needed
          {/if}
        </dd>
      </dl>
      <p class="field-hint">You can change all of this later in Settings.</p>
    {/if}

    {#if session.admin}
      <footer class="foot">
        <button class="btn btn-ghost" onclick={finish} disabled={saving}>Skip setup</button>
        <div class="nav">
          {#if step > 0}
            <button class="btn" onclick={() => step--} disabled={saving}>
              <ArrowLeft size={14} aria-hidden="true" /> Back
            </button>
          {/if}
          {#if step < titles.length - 1}
            <button class="btn btn-primary" onclick={() => step++}>
              Next <ArrowRight size={14} aria-hidden="true" />
            </button>
          {:else}
            <button class="btn btn-primary" onclick={finish} disabled={saving} aria-busy={saving}>
              {#if saving}<span class="spinner"></span>{/if} Finish
            </button>
          {/if}
        </div>
      </footer>
    {/if}
  </div>
</main>

<style>
  .setup {
    height: 100%;
    overflow: auto;
    background: var(--bg);
  }

  .column {
    display: flex;
    flex-direction: column;
    gap: 16px;
    width: min(640px, 100%);
    min-height: 100%;
    margin: 0 auto;
    padding: 80px max(24px, env(safe-area-inset-right)) 40px max(24px, env(safe-area-inset-left));
  }

  /* A phone has no room for the 80 px above the heading, and its edges need the safe area. */
  @media (max-width: 767px) {
    .column {
      padding: max(40px, env(safe-area-inset-top)) max(20px, env(safe-area-inset-right))
        max(24px, env(safe-area-inset-bottom)) max(20px, env(safe-area-inset-left));
    }
  }

  .head {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-bottom: 12px;
  }

  .eyebrow {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .head h1 {
    font-size: 22px;
    font-weight: 600;
    line-height: 1.3;
  }

  .column > .section-title {
    margin-top: 16px;
  }

  .foot {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: auto;
    padding-top: 24px;
  }

  .nav {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
