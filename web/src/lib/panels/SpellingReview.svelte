<script lang="ts">
  import { api, type Correction, type SpellingChanges, type Suggestion } from '../api';
  import { meta } from '../stores/meta.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';

  let {
    path,
    suggestions,
    minutesNote,
  }: { path: string; suggestions: Suggestion[]; minutesNote: string | null } = $props();

  const uid = $props.id();

  // What the person typed in a row's spelling field, by the word as heard. A row not in here proposes the model's spelling.
  let edits = $state<Record<string, string>>({});
  // One checkbox for the rows and the form; checked by default.
  let remember = $state(true);
  // Set once the text changed, so the hint about the minutes shows, as it does after a speaker rename.
  let changed = $state(false);
  // The key of the call that runs (its button), or null.
  let pending = $state<string | null>(null);
  let word = $state('');
  let spelling = $state('');

  // Edits, the hint and the form belong to one recording; switching files drops them.
  $effect(() => {
    void path;
    edits = {};
    changed = false;
    word = '';
    spelling = '';
  });

  const busy = $derived(pending !== null);
  const fillable = $derived(suggestions.filter((s) => meantOf(s).trim() !== ''));

  function meantOf(s: Suggestion): string {
    return edits[s.heard] ?? s.meant;
  }

  /** "Replaced MUM by MOM." for one correction, "Replaced 3 spellings." for more. */
  function replacedMessage(replace: Correction[]): string {
    const [only] = replace;
    return replace.length === 1 && only ? `Replaced ${only.heard} by ${only.meant}.` : `Replaced ${replace.length} spellings.`;
  }

  /** Sends one review. The new meta replaces the file's; true when the server took it. */
  async function send(key: string, body: SpellingChanges, message: string): Promise<boolean> {
    pending = key;
    try {
      const updated = await api.correctSpelling(path, body);
      meta.accept(path, updated);
      if (body.replace.length > 0) changed = true;
      toasts.show(message, 'ok');
      return true;
    } catch (err) {
      toasts.error(err);
      return false;
    } finally {
      pending = null;
    }
  }

  function replaceOne(s: Suggestion): void {
    const replace = [{ heard: s.heard, meant: meantOf(s).trim() }];
    void send(`replace:${s.heard}`, { replace, dismiss: [], remember }, replacedMessage(replace));
  }

  function replaceAll(): void {
    const replace = fillable.map((s) => ({ heard: s.heard, meant: meantOf(s).trim() }));
    void send('all', { replace, dismiss: [], remember }, replacedMessage(replace));
  }

  function dismiss(s: Suggestion): void {
    void send(`dismiss:${s.heard}`, { replace: [], dismiss: [s.heard], remember: false }, `Dismissed ${s.heard}.`);
  }

  async function replaceWord(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const replace = [{ heard: word.trim(), meant: spelling.trim() }];
    const done = await send('word', { replace, dismiss: [], remember }, replacedMessage(replace));
    if (done) {
      word = '';
      spelling = '';
    }
  }
</script>

{#if session.canWrite || suggestions.length > 0}
  <div class="block" aria-labelledby="{uid}-heading">
    <h2 id="{uid}-heading">Spelling</h2>

    {#if suggestions.length > 0}
      <ul class="suggestions">
        {#each suggestions as s (s.heard)}
          <li class="suggestion">
            <div class="pair">
              <span class="heard">{s.heard}</span>
              <span class="arrow" aria-hidden="true">→</span>
              {#if session.canWrite}
                <input
                  class="input meant"
                  aria-label="Spelling for {s.heard}"
                  value={meantOf(s)}
                  oninput={(e) => (edits[s.heard] = e.currentTarget.value)}
                  autocomplete="off"
                  spellcheck="false"
                  disabled={busy}
                />
              {:else}
                <span class="meant-text">{s.meant}</span>
              {/if}
            </div>
            <span class="meta">{s.count === 1 ? '1 time' : `${s.count} times`}</span>
            <p class="context">{s.context}</p>
            {#if session.canWrite}
              <div class="actions">
                <button
                  type="button"
                  class="btn btn-sm"
                  class:btn-primary={suggestions.length === 1}
                  aria-label="Replace {s.heard}"
                  onclick={() => replaceOne(s)}
                  disabled={busy || meantOf(s).trim() === ''}
                  aria-busy={pending === `replace:${s.heard}`}
                >
                  {#if pending === `replace:${s.heard}`}<span class="spinner"></span>{/if}
                  Replace
                </button>
                <button
                  type="button"
                  class="btn btn-sm btn-ghost"
                  aria-label="Dismiss {s.heard}"
                  onclick={() => dismiss(s)}
                  disabled={busy}
                  aria-busy={pending === `dismiss:${s.heard}`}
                >
                  {#if pending === `dismiss:${s.heard}`}<span class="spinner"></span>{/if}
                  Dismiss
                </button>
              </div>
            {/if}
          </li>
        {/each}
      </ul>
      {#if session.canWrite && suggestions.length > 1}
        <div class="actions">
          <button
            type="button"
            class="btn btn-primary"
            onclick={replaceAll}
            disabled={busy || fillable.length === 0}
            aria-busy={pending === 'all'}
          >
            {#if pending === 'all'}<span class="spinner"></span>{/if}
            Replace all
          </button>
        </div>
      {/if}
    {/if}

    {#if session.canWrite}
      <label class="remember">
        <input type="checkbox" bind:checked={remember} disabled={busy} />
        Remember for this workspace
      </label>

      <form class="replace-word" onsubmit={replaceWord} aria-labelledby="{uid}-form">
        <h3 id="{uid}-form" class="sub">Replace a word everywhere</h3>
        <label class="field">
          <span>Word in the transcript</span>
          <input class="input" bind:value={word} required minlength="2" maxlength="40" autocomplete="off" spellcheck="false" disabled={busy} />
        </label>
        <label class="field">
          <span>Spelling</span>
          <input class="input" bind:value={spelling} required maxlength="60" autocomplete="off" spellcheck="false" disabled={busy} />
        </label>
        <div class="actions">
          <button type="submit" class="btn" disabled={busy} aria-busy={pending === 'word'}>
            {#if pending === 'word'}<span class="spinner"></span>{/if}
            Replace
          </button>
        </div>
      </form>
    {/if}

    {#if changed && minutesNote}
      <p class="hint">Create again will use the corrected spellings.</p>
    {/if}
  </div>
{/if}

<style>
  /* A section, as the other blocks of the AI panel: a label over a hairline-separated block. */
  .block {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 8px;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }

  /* Section labels: 12px, weight 500, muted, in sentence case. */
  h2,
  .sub {
    margin: 0;
    font-size: 12px;
    font-weight: 500;
    line-height: 1.5;
    color: var(--text-muted);
  }

  .sub {
    margin-top: 8px;
  }

  .suggestions {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
    min-width: 0;
  }

  .suggestion {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--border);
  }

  /* The word as heard, an arrow, and the spelling: a field, or the text for a reader. */
  .pair {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    font-size: 14px;
    line-height: 20px;
  }

  .heard {
    min-width: 0;
    max-width: 45%;
    font-weight: 500;
    overflow-wrap: anywhere;
  }

  .arrow {
    flex: none;
    color: var(--text-muted);
  }

  .meant {
    flex: 1 1 0;
    min-width: 0;
  }

  .meant-text {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .meta {
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .context {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  /* The checkbox and its words are one target: a finger gets the touch height. */
  .remember {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-height: var(--target-size);
    font-size: 14px;
    cursor: pointer;
  }

  .replace-word {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .hint {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
  }
</style>
