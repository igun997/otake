<script lang="ts">
  import { ArrowLeft, ArrowRight, Check } from '@lucide/svelte';
  import { untrack } from 'svelte';
  import { api, type Settings } from '../api';
  import EngineForm from '../settings/EngineForm.svelte';
  import { SettingsDraft } from '../settings/draft.svelte';
  import MediaForm from '../settings/MediaForm.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { vault } from '../stores/vault.svelte';

  let { settings }: { settings: Settings } = $props();

  // The wizard edits its own copy; nothing is saved until the last step (or "Skip setup").
  const draft = new SettingsDraft(untrack(() => settings));
  const steps = ['Knowledge engine', 'Media', 'Done'];
  let step = $state(0);
  let saving = $state(false);

  const anyAdvanced = $derived(
    draft.value.media.image === 'advanced' ||
      draft.value.media.audio === 'advanced' ||
      draft.value.media.video === 'advanced',
  );

  const engineLabel = $derived(
    draft.value.adapter.kind === 'builtin'
      ? 'Built-in keyword search'
      : draft.value.adapter.uteke.mode === 'external'
        ? 'uteke (external server)'
        : 'uteke (managed)',
  );

  function modeLabel(mode: 'reference' | 'advanced'): string {
    return mode === 'advanced' ? 'Advanced (multimodal AI)' : 'Reference only';
  }

  async function finish(): Promise<void> {
    saving = true;
    draft.value.setup_done = true;
    try {
      const saved = await api.saveSettings(draft.toPayload());
      session.setSettings(saved);
      await session.loadApp();
    } catch (err) {
      draft.value.setup_done = false;
      toasts.error(err);
    } finally {
      saving = false;
    }
  }
</script>

<main class="setup">
  <section class="card" aria-labelledby="setup-title">
    <header class="head">
      <h1 id="setup-title">Set up Otake</h1>
      <ol class="steps" aria-label="Setup steps">
        {#each steps as name, i (name)}
          <li class:done={i < step} aria-current={i === step ? 'step' : undefined}>
            <span class="step-num">{#if i < step}<Check size={12} aria-hidden="true" />{:else}{i + 1}{/if}</span>
            <span>{name}</span>
          </li>
        {/each}
      </ol>
    </header>

    <div class="body">
      {#if step === 0}
        <EngineForm {draft} />
      {:else if step === 1}
        <MediaForm {draft} ffmpeg={vault.status?.ffmpeg ?? null} />
      {:else}
        <div class="summary">
          <h2>Ready to start</h2>
          <dl>
            <dt>Knowledge engine</dt>
            <dd>{engineLabel}</dd>
            <dt>Images</dt>
            <dd>{modeLabel(draft.value.media.image)}</dd>
            <dt>Audio</dt>
            <dd>{modeLabel(draft.value.media.audio)}</dd>
            <dt>Video</dt>
            <dd>{modeLabel(draft.value.media.video)}</dd>
            <dt>PDF text</dt>
            <dd>{draft.value.media.pdf_text ? 'Extracted and indexed' : 'Not extracted'}</dd>
            <dt>AI model</dt>
            <dd>
              {#if anyAdvanced}
                {draft.value.llm.model || 'Not set yet (change it in Settings)'}
              {:else}
                Not needed
              {/if}
            </dd>
          </dl>
          <p class="muted">You can change all of this later in Settings.</p>
        </div>
      {/if}
    </div>

    <footer class="foot">
      <button class="btn btn-ghost" onclick={finish} disabled={saving}>Skip setup</button>
      <div class="nav">
        {#if step > 0}
          <button class="btn" onclick={() => step--} disabled={saving}>
            <ArrowLeft size={14} aria-hidden="true" /> Back
          </button>
        {/if}
        {#if step < steps.length - 1}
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
  </section>
</main>

<style>
  .setup {
    height: 100%;
    display: grid;
    place-items: center;
    padding: 24px 16px;
    overflow: auto;
  }

  .card {
    width: min(640px, 100%);
    display: flex;
    flex-direction: column;
    max-height: 100%;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--bg-elev);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .head {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 20px 22px 14px;
    border-bottom: 1px solid var(--border);
  }

  .head h1 {
    font-size: 19px;
  }

  .steps {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    gap: 16px;
    flex-wrap: wrap;
    font-size: 12px;
    color: var(--text-muted);
  }

  .steps li {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .steps li[aria-current='step'] {
    color: var(--text);
    font-weight: 600;
  }

  .step-num {
    display: inline-grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    border: 1px solid var(--border-strong);
    font-size: 11px;
  }

  .steps li.done .step-num {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-contrast);
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 18px 22px;
    overflow: auto;
    min-height: 0;
  }

  .summary h2 {
    font-size: 15px;
    margin-bottom: 10px;
  }

  .summary dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 6px 16px;
    margin: 0 0 12px;
  }

  .summary dt {
    color: var(--text-muted);
  }

  .summary dd {
    margin: 0;
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 12px 22px;
    border-top: 1px solid var(--border);
  }

  .nav {
    display: flex;
    gap: 8px;
  }
</style>
