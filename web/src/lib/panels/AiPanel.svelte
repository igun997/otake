<script lang="ts">
  import { api, ApiError, type Kind, type MediaState, type MinutesState, type Speaker } from '../api';
  import SpellingReview from './SpellingReview.svelte';
  import { openPath } from '../actions';
  import { mountDiagrams } from '../diagram/mount';
  import { renderNote } from '../markdown/render';
  import { meta } from '../stores/meta.svelte';
  import { theme } from '../stores/theme.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { errorMessage, formatTime } from '../util';

  let {
    path,
    kind,
    media,
    minutes,
  }: { path: string; kind: Kind; media: MediaState | null; minutes: MinutesState | null } = $props();

  let html = $state('');
  let generated = $state<HTMLDivElement>();
  let busy = $state(false);
  let minutesBusy = $state(false);
  let editing = $state<string | null>(null);
  let draft = $state('');
  let renamed = $state(false);

  const isPdf = $derived(kind === 'pdf');
  const hasMinutes = $derived(kind === 'audio' || kind === 'video');

  // Renders the generated text (Markdown) like a note.
  $effect(() => {
    const text = media?.text ?? null;
    if (!text) {
      html = '';
      return;
    }
    let current = true;
    renderNote(text, path).then(
      (out) => {
        if (current) html = out;
      },
      (err: unknown) => {
        if (current) toasts.show(errorMessage(err), 'error');
      },
    );
    return () => {
      current = false;
    };
  });

  // Diagrams in the generated text are drawn once it is in the page, and again when the theme changes.
  $effect(() => {
    void html;
    void theme.value;
    if (generated) mountDiagrams(generated);
  });

  // Renames and the "renamed" hint belong to one recording; switching files drops them.
  $effect(() => {
    void path;
    editing = null;
    renamed = false;
  });

  // Advanced audio is a transcript, plus a summary when a model is set; advanced video samples frames.
  const ADVANCED_LABEL: Partial<Record<Kind, string>> = {
    audio: 'Transcribed, and summarised when a model is set',
    video: 'Key frames to the model, audio transcribed',
  };

  const modeLabel = $derived.by(() => {
    switch (media?.mode) {
      case 'advanced':
        return ADVANCED_LABEL[kind] ?? 'Advanced (multimodal AI)';
      case 'text':
        return 'Text extraction';
      case 'reference':
        return 'Reference only';
      default:
        return '';
    }
  });

  // Transcription progress is reported for one file at a time; it only applies when that file is this one.
  const progress = $derived.by(() => {
    const mediaStatus = workspace.status?.media;
    return mediaStatus && mediaStatus.processing === path ? mediaStatus.progress : null;
  });

  const statusLabel = $derived.by(() => {
    switch (media?.status) {
      case 'reference':
        return 'Reference only';
      case 'queued':
        return 'Queued';
      case 'processing':
        return progress === null ? 'Processing' : `Processing ${progress}%`;
      case 'done':
        return 'Done';
      case 'failed':
        return 'Failed';
      default:
        return '';
    }
  });

  const busyStatus = $derived(media?.status === 'queued' || media?.status === 'processing');
  const processLabel = $derived(media?.status === 'done' || media?.status === 'failed' ? 'Process again' : 'Process with AI');

  const minutesState = $derived(minutes?.status ?? 'none');
  const minutesRunning = $derived(minutesBusy || minutesState === 'running');
  const minutesLabel = $derived(minutesState === 'running' && minutes?.step ? minutes.step : 'Creating minutes…');
  const minutesNote = $derived(minutes?.note ?? null);

  const speakers = $derived(media?.speakers ?? []);
  const totalSeconds = $derived(speakers.reduce((sum, s) => sum + s.seconds, 0));

  /** "Speaker N" for an unnamed voice; the id is "SN". */
  function speakerLabel(s: Speaker): string {
    return s.name.trim() || `Speaker ${s.id.replace(/^S/i, '')}`;
  }

  function shareOf(s: Speaker): number {
    return totalSeconds > 0 ? (s.seconds / totalSeconds) * 100 : 0;
  }

  function startRename(s: Speaker): void {
    editing = s.id;
    draft = s.name;
  }

  function onRenameKey(event: KeyboardEvent): void {
    if (event.key === 'Enter') {
      event.preventDefault();
      void saveRename();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      // Clearing the edit state first makes the blur that follows a no-op.
      editing = null;
    }
  }

  /** Saves the whole names map: the server replaces every name with what is sent. */
  async function saveRename(): Promise<void> {
    const id = editing;
    if (id === null) return;
    editing = null;
    const name = draft.trim();
    const current = speakers.find((s) => s.id === id)?.name ?? '';
    if (name === current) return;
    const names: Record<string, string> = {};
    for (const s of speakers) names[s.id] = s.id === id ? name : s.name;
    try {
      const updated = await api.setSpeakers(path, names);
      meta.accept(path, updated);
      renamed = true;
    } catch (err) {
      toasts.error(err);
    }
  }

  /** "m:ss", or "h:mm:ss" from an hour on. */
  function formatDuration(seconds: number): string {
    const total = Math.max(0, Math.round(seconds));
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = String(total % 60).padStart(2, '0');
    return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`;
  }

  async function process(): Promise<void> {
    busy = true;
    try {
      await api.processMedia(path);
      toasts.show('Queued for AI processing.', 'ok');
    } catch (err) {
      toasts.error(err);
    } finally {
      busy = false;
    }
  }

  async function createMinutes(): Promise<void> {
    minutesBusy = true;
    try {
      await api.minutes(path);
      await meta.refresh();
    } catch (err) {
      // 409: the minutes are already being written. Reloading the state shows that instead of an error.
      if (err instanceof ApiError && err.status === 409) toasts.show('Meeting minutes are already being written.', 'error');
      else toasts.error(err);
      await meta.refresh();
    } finally {
      minutesBusy = false;
    }
  }

  async function openMinutes(note: string): Promise<void> {
    try {
      if (!workspace.entry(note)) await workspace.loadTree();
      openPath(note);
    } catch (err) {
      toasts.error(err);
    }
  }
</script>

<section class="ai" aria-labelledby="ai-heading">
  <h2 id="ai-heading">{isPdf ? 'Text' : 'AI'}</h2>

  {#if !media}
    <p class="muted"><span class="spinner"></span> Loading…</p>
  {:else}
    <dl>
      <dt>{isPdf ? 'Extraction' : 'Mode'}</dt>
      <dd>{modeLabel}</dd>
      <dt>Status</dt>
      <dd><span class="status-chip status-{media.status}">{statusLabel}</span></dd>
      {#if media.model}
        <dt>Model</dt>
        <dd class="model">{media.model}</dd>
      {/if}
      {#if media.processed_at}
        <dt>Processed</dt>
        <dd>{formatTime(media.processed_at)}</dd>
      {/if}
    </dl>

    {#if progress !== null && media.status === 'processing'}
      <div class="progress-row">
        <progress class="progress" max="100" value={progress} aria-label="Transcription progress"></progress>
        <span class="pct">{progress}%</span>
      </div>
    {/if}

    {#if media.error}
      <p class="notice notice-error" role="alert">{media.error}</p>
    {/if}

    {#if speakers.length > 0}
      <div class="block" aria-labelledby="speakers-heading">
        <h2 id="speakers-heading">Speakers</h2>
        <ul class="speaker-list">
          {#each speakers as s (s.id)}
            <li class="speaker">
              {#if editing === s.id}
                <!-- svelte-ignore a11y_autofocus: the field exists only because the user chose to rename this voice -->
                <input
                  class="input speaker-input"
                  aria-label="Name for {speakerLabel(s)}"
                  bind:value={draft}
                  autofocus
                  onkeydown={onRenameKey}
                  onblur={saveRename}
                />
              {:else}
                {#if session.canWrite}
                  <button type="button" class="speaker-name" title="Rename" onclick={() => startRename(s)}>
                    {speakerLabel(s)}
                  </button>
                {:else}
                  <span class="speaker-name">{speakerLabel(s)}</span>
                {/if}
              {/if}
              <span class="speaker-time">{formatDuration(s.seconds)}</span>
              <span class="speaker-pct">{Math.round(shareOf(s))}%</span>
              <span class="speaker-share" aria-hidden="true">
                <span class="speaker-fill" style:width="{shareOf(s)}%"></span>
              </span>
            </li>
          {/each}
        </ul>
        {#if renamed && minutesNote}
          <p class="hint">Create again will use the new names.</p>
        {/if}
      </div>
    {/if}

    {#if media.status === 'done'}
      <SpellingReview path={path} suggestions={media.suggestions} minutesNote={minutesNote} />
    {/if}

    {#if hasMinutes}
      <div class="block" aria-labelledby="minutes-heading">
        <h2 id="minutes-heading">Meeting minutes</h2>
        {#if minutesState === 'failed' && !minutesRunning}
          <p class="notice notice-error" role="alert">{minutes?.error ?? 'The minutes could not be created.'}</p>
        {/if}
        {#if minutesRunning}
          <button class="btn" disabled aria-busy="true">
            <span class="spinner"></span>
            {minutesLabel}
          </button>
        {:else if minutesState === 'done' && minutesNote}
          <div class="actions">
            <button class="btn btn-primary" onclick={() => openMinutes(minutesNote)}>Open minutes</button>
            {#if session.canWrite}<button class="btn" onclick={createMinutes}>Create again</button>{/if}
          </div>
        {:else if session.canWrite}
          <button class="btn btn-primary" onclick={createMinutes}>
            {minutesState === 'failed' ? 'Try again' : 'Create meeting minutes'}
          </button>
        {/if}
      </div>
    {/if}

    {#if html}
      <div class="markdown generated" bind:this={generated}>{@html html}</div>
    {/if}

    {#if !isPdf && session.canWrite}
      <button class="btn" onclick={process} disabled={busy || busyStatus} aria-busy={busy}>
        {#if busy}<span class="spinner"></span>{/if}
        {processLabel}
      </button>
    {/if}
  {/if}
</section>

<style>
  .ai {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 16px;
  }

  /* Section labels: 12px, weight 500, muted, in sentence case. */
  h2 {
    margin: 0;
    font-size: 12px;
    font-weight: 500;
    line-height: 1.5;
    color: var(--text-muted);
  }

  dl {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    gap: 6px 12px;
    margin: 0;
    font-size: 14px;
    line-height: 20px;
  }

  dt {
    color: var(--text-muted);
  }

  dd {
    margin: 0;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  dd.model {
    font-family: var(--font-mono);
    font-size: 13px;
  }

  .status-chip {
    display: inline-flex;
    align-items: center;
    height: 20px;
    padding: 0 6px;
    border-radius: var(--radius-sm);
    background: var(--bg-tag);
    color: var(--text-muted);
    font-size: 12px;
    font-weight: 500;
    white-space: nowrap;
  }

  .status-done {
    color: var(--ok);
    background: var(--ok-soft);
  }

  .status-failed {
    color: var(--danger);
    background: var(--danger-soft);
  }

  .status-queued {
    color: var(--warn);
    background: var(--warn-soft);
  }

  .status-processing {
    color: var(--accent-text);
    background: var(--accent-soft);
  }

  .progress-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  /* A 4px accent bar with its percentage beside it. */
  .progress {
    flex: 1;
    min-width: 0;
    width: 100%;
    height: 4px;
    margin: 0;
    border: 0;
    border-radius: 2px;
    appearance: none;
    background: var(--bg-hover);
    overflow: hidden;
  }

  .progress::-webkit-progress-bar {
    background: var(--bg-hover);
  }

  .progress::-webkit-progress-value {
    background: var(--accent);
  }

  .progress::-moz-progress-bar {
    background: var(--accent);
  }

  .pct {
    flex: none;
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .block {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .speaker-list {
    list-style: none;
    margin: 0;
    padding: 0;
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .speaker {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 2px 10px;
    font-size: 14px;
    line-height: 20px;
  }

  .speaker-name {
    min-width: 0;
    padding: 0 4px;
    margin: 0 -4px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text);
    font: inherit;
    text-align: left;
    overflow-wrap: anywhere;
    cursor: text;
  }

  .speaker-name:hover {
    background: var(--bg-hover);
  }

  .speaker-input {
    min-width: 0;
    height: 28px;
    font-size: 14px;
  }

  .speaker-time,
  .speaker-pct {
    color: var(--text-muted);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .speaker-share {
    grid-column: 1 / -1;
    height: 4px;
    border-radius: 2px;
    background: var(--bg-hover);
    overflow: hidden;
  }

  .speaker-fill {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .hint {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  /* Transcript and summary: page text, one size smaller; headings stay close to the text. */
  .generated {
    padding-top: 16px;
    border-top: 1px solid var(--border);
    font-size: 15px;
    line-height: 1.5;
  }

  .generated :global(h1),
  .generated :global(h2),
  .generated :global(h3) {
    margin: 1em 0 4px;
    font-size: 1.05em;
  }

  .ai > .btn {
    align-self: flex-start;
  }

  /* A finger: a speaker's name is a 44 px button to rename it, and its field is the touch field height. */
  @media (pointer: coarse) {
    .speaker-name {
      min-height: var(--target-size);
      display: inline-flex;
      align-items: center;
    }

    .speaker-input {
      height: var(--target-size);
    }
  }
</style>
