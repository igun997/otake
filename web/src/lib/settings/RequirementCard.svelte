<script lang="ts">
  import { Download, TriangleAlert } from '@lucide/svelte';
  import type { Requirement, RequirementStatus } from '../api';
  import { requirements } from '../stores/requirements.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';

  let { req }: { req: Requirement } = $props();

  let picked = $state<string | null>(null);
  let busy = $state(false);

  // The model to install: the one the user picked, else the instance default, else the first.
  const chosen = $derived(picked ?? req.models?.find((m) => m.selected)?.name ?? req.models?.[0]?.name ?? '');
  const chosenModel = $derived(req.models?.find((m) => m.name === chosen));
  const installing = $derived(req.status === 'installing' || busy);
  const needsInstall = $derived(
    req.id === 'whisper_model'
      ? chosenModel !== undefined && !chosenModel.installed
      : req.status === 'missing' || req.status === 'outdated' || req.status === 'failed',
  );
  const canInstall = $derived(session.admin && req.installable && needsInstall && !installing);
  // A percentage in the progress text drives the bar; without one the bar runs as a moving segment.
  const percent = $derived.by(() => {
    const m = req.progress?.match(/(\d{1,3}(?:\.\d+)?)\s*%/);
    return m ? Math.min(100, Number(m[1])) : null;
  });

  const labels: Record<RequirementStatus, string> = {
    ok: 'Ready',
    missing: 'Missing',
    outdated: 'Outdated',
    installing: 'Installing',
    failed: 'Failed',
  };
  const tones: Record<RequirementStatus, string> = {
    ok: 'chip-ok',
    missing: 'chip-warn',
    outdated: 'chip-warn',
    installing: 'chip-accent',
    failed: 'chip-danger',
  };

  async function install(): Promise<void> {
    busy = true;
    try {
      await requirements.install(req.id, req.id === 'whisper_model' ? chosen : undefined);
    } catch (err) {
      toasts.error(err);
    } finally {
      busy = false;
    }
  }
</script>

<article class="req" aria-labelledby="req-{req.id}">
  <div class="req-main">
    <div class="req-head">
      <h4 id="req-{req.id}" class="req-title">{req.title}</h4>
      <span class="chip {tones[req.status]}">{labels[req.status]}</span>
    </div>
    <p class="req-text">{req.purpose}</p>

    {#if installing}
      <p class="req-text" aria-live="polite">{req.progress ?? 'Installing…'}</p>
      <div class="bar" role="progressbar" aria-label="Installing {req.title}" aria-valuemin="0" aria-valuemax="100" aria-valuenow={percent ?? undefined}>
        <span class="bar-fill" class:moving={percent === null} style:width={percent === null ? undefined : `${percent}%`}></span>
      </div>
    {:else}
      <p class="req-text">{req.detail}</p>
    {/if}

    {#if chosenModel && req.status !== 'installing'}
      <p class="req-text">{chosenModel.note}</p>
    {/if}

    {#if req.status !== 'ok' && !installing}
      {#if !req.installable}
        <p class="notice">{req.hint}</p>
      {:else if !canInstall && !session.admin}
        <p class="req-text">An administrator can install this. {req.hint}</p>
      {/if}
    {/if}
  </div>

  {#if req.models || canInstall}
    <div class="req-action">
      {#if req.models}
        <select
          class="select"
          aria-label="Model"
          value={chosen}
          onchange={(e) => (picked = e.currentTarget.value)}
          disabled={installing}
        >
          {#each req.models as model (model.name)}
            <option value={model.name}>
              {model.name} · {model.size_mb} MB{model.installed ? ' · installed' : ''}{model.selected ? ' · default' : ''}
            </option>
          {/each}
        </select>
      {/if}
      {#if canInstall}
        <button type="button" class="btn" onclick={install} aria-busy={busy}>
          <Download size={14} aria-hidden="true" />
          {req.models ? `Download ${chosen}` : 'Install'}
        </button>
      {/if}
    </div>
  {/if}
</article>

<style>
  .req {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
    min-width: 0;
    padding: 12px 0;
    border-bottom: 1px solid var(--border);
  }

  .req-main {
    display: flex;
    flex: 1 1 0;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .req-head {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .req-title {
    font-size: 14px;
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .req-text {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .req-action {
    display: flex;
    flex: 0 1 auto;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    max-width: 50%;
  }

  .req-action .select {
    max-width: 220px;
  }

  .bar {
    position: relative;
    height: 4px;
    margin-top: 4px;
    overflow: hidden;
    border-radius: 2px;
    background: var(--bg-active);
  }

  .bar-fill {
    display: block;
    height: 100%;
    width: 0;
    background: var(--accent);
    border-radius: 2px;
  }

  .bar-fill.moving {
    width: 30%;
    animation: slide 1.4s ease-in-out infinite;
  }

  @keyframes slide {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(340%);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .bar-fill.moving {
      animation: none;
      transform: translateX(120%);
    }
  }

  /* A phone: the action (install, model choice) drops under the text and takes the row's width, so
     the model's name is not cut short. */
  @media (max-width: 767px) {
    .req {
      flex-wrap: wrap;
    }

    .req-main {
      flex-basis: 100%;
    }

    .req-action {
      flex: 1 1 100%;
      justify-content: flex-start;
      max-width: none;
    }

    .req-action .select {
      flex: 1 1 100%;
      max-width: none;
    }
  }
</style>
