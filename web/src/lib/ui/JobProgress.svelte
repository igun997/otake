<script lang="ts">
  // A job on a file (a recording, a picture, a PDF): one bar for the whole job and its stages
  // under it. Done stages get a check, the running one a spinner.
  import { Check } from '@lucide/svelte';

  let {
    name,
    progress,
    stages,
    stage,
  }: { name: string; progress: number | null; stages: string[]; stage: number | null } = $props();

  const percent = $derived(progress === null ? null : Math.round(Math.min(100, Math.max(0, progress))));
</script>

<div class="job">
  <div class="job-head">
    <span class="job-name">{name}</span>
    <!-- The stages after listening report no share of their own: a full bar with work left says no number. -->
    {#if percent !== null && percent < 100}<span class="job-percent num">{percent}%</span>{/if}
  </div>
  <div
    class="track"
    class:unknown={percent === null}
    role="progressbar"
    aria-label="Working on {name}"
    aria-valuemin="0"
    aria-valuemax="100"
    aria-valuenow={percent ?? undefined}
  >
    <span class="fill" style:--p={(percent ?? 0) / 100}></span>
  </div>
  {#if stages.length > 0}
    <ol class="stages">
      {#each stages as label, index (index)}
        {@const past = stage !== null && index < stage}
        {@const now = index === stage}
        <li class="stage" class:past class:now aria-current={now ? 'step' : undefined}>
          <span class="mark" aria-hidden="true">
            {#if past}<Check size={12} />{:else if now}<span class="spinner"></span>{:else}<span class="dot"></span>{/if}
          </span>
          {label}
        </li>
      {/each}
    </ol>
  {/if}
</div>

<style>
  .job {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }

  .job-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    font-weight: 500;
  }

  .job-name {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .job-percent {
    flex: none;
    min-width: 4ch;
    color: var(--text-muted);
    text-align: end;
  }

  .track {
    height: 4px;
    overflow: hidden;
    border-radius: 2px;
    background: var(--bg-active);
  }

  /* Scaled, not resized: the bar moves on the compositor. */
  .fill {
    display: block;
    height: 100%;
    background: var(--accent);
    transform-origin: left;
    scale: var(--p) 1;
    transition: scale 300ms linear;
  }

  .fill:dir(rtl) {
    transform-origin: right;
  }

  /* How far it is, is not known yet: a third of the bar goes back and forth. */
  .unknown .fill {
    width: 33%;
    scale: 1;
    transition: none;
    animation: sweep 1.4s ease-in-out infinite alternate;
  }

  .stages {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: 13px;
    color: var(--text-faint);
  }

  .stage {
    display: flex;
    align-items: center;
    gap: 8px;
    transition: color 200ms ease-out;
  }

  .stage.past {
    color: var(--text-muted);
  }

  .stage.now {
    color: var(--text);
  }

  .mark {
    display: inline-grid;
    place-items: center;
    width: 14px;
    height: 14px;
    flex: none;
    color: var(--accent-text);
  }

  .mark > :global(svg) {
    animation: pop 150ms ease-out backwards;
  }

  .dot {
    width: 6px;
    height: 6px;
    border: 1px solid var(--border-strong);
    border-radius: 50%;
  }

  @keyframes sweep {
    from {
      translate: 0 0;
    }
    to {
      translate: 203% 0;
    }
  }

  @keyframes pop {
    from {
      opacity: 0;
      scale: 0.97;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .fill {
      transition: none;
    }

    .unknown .fill {
      width: 100%;
      animation: breathe 1.6s ease-in-out infinite alternate;
    }

    .mark > :global(svg) {
      animation: none;
    }
  }

  @keyframes breathe {
    from {
      opacity: 0.35;
    }
    to {
      opacity: 1;
    }
  }
</style>
