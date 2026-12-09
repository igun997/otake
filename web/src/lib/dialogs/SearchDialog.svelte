<script lang="ts">
  import { Search } from '@lucide/svelte';
  import { openPath } from '../actions';
  import { api, type Hit, type SearchMode } from '../api';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import KindIcon from '../ui/KindIcon.svelte';
  import Modal from '../ui/Modal.svelte';
  import { errorMessage } from '../util';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  let query = $state('');
  let mode = $state<SearchMode>('hybrid');
  let hits = $state<Hit[]>([]);
  let searched = $state('');
  let degraded = $state(false);
  let loading = $state(false);
  let error = $state('');
  let input = $state<HTMLInputElement>();
  let list = $state<HTMLUListElement>();
  let seq = 0;

  const semantic = $derived(workspace.status?.adapter.semantic ?? false);
  const effectiveMode = $derived<SearchMode>(semantic ? mode : 'fts');
  // Words too common to be worth marking in a snippet.
  const STOP_WORDS = new Set([
    'about', 'also', 'and', 'are', 'been', 'being', 'but', 'can', 'did', 'does', 'for', 'from', 'had', 'has', 'have',
    'her', 'his', 'how', 'into', 'its', 'just', 'may', 'more', 'not', 'only', 'other', 'our', 'over', 'she', 'should',
    'some', 'such', 'than', 'that', 'the', 'their', 'them', 'then', 'there', 'these', 'they', 'this', 'those', 'through',
    'too', 'was', 'were', 'what', 'when', 'where', 'which', 'while', 'who', 'why', 'will', 'with', 'would', 'you', 'your',
  ]);
  const terms = $derived(searched.split(/\s+/).filter((t) => t.length >= 3 && !STOP_WORDS.has(t.toLowerCase())));

  async function run(text: string, m: SearchMode): Promise<void> {
    const id = ++seq;
    const trimmed = text.trim();
    error = '';
    if (!trimmed) {
      hits = [];
      searched = '';
      degraded = false;
      loading = false;
      return;
    }
    loading = true;
    try {
      const res = await api.search(trimmed, m, 30);
      if (id !== seq) return;
      hits = res.hits;
      degraded = res.degraded;
      searched = trimmed;
    } catch (err) {
      if (id === seq) error = errorMessage(err);
    } finally {
      if (id === seq) loading = false;
    }
  }

  // Each opening starts with an empty query.
  $effect(() => {
    if (open) query = '';
  });

  // Searches 300 ms after the last keystroke.
  $effect(() => {
    const text = query;
    const m = effectiveMode;
    const timer = window.setTimeout(() => void run(text, m), 300);
    return () => clearTimeout(timer);
  });

  // Focus requests from the command palette, the sidebar and the search shortcut.
  $effect(() => {
    void ui.searchFocusSeq;
    input?.focus();
  });

  function escapeRegex(text: string): string {
    return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  }

  /** Splits a snippet into plain parts, marking the parts that match a query term. */
  function segmentsOf(text: string, words: string[]): { text: string; hit: boolean }[] {
    if (words.length === 0) return [{ text, hit: false }];
    // Whole words only: a letter, digit or underscore next to a match means it sits inside a longer word.
    const pattern = new RegExp(`(?<![\\p{L}\\p{N}_])(${words.map(escapeRegex).join('|')})(?![\\p{L}\\p{N}_])`, 'giu');
    return text
      .split(pattern)
      .map((part, i) => ({ text: part, hit: i % 2 === 1 }))
      .filter((part) => part.text.length > 0);
  }

  /** The heading to show under a hit: none when it repeats the hit's title. */
  function distinctHeading(hit: Hit): string {
    const heading = hit.heading.trim();
    return heading && heading.toLowerCase() !== hit.title.trim().toLowerCase() ? heading : '';
  }

  function onSubmit(event: SubmitEvent): void {
    event.preventDefault();
    void run(query, effectiveMode);
  }

  function focusHit(index: number): void {
    const buttons = list?.querySelectorAll<HTMLButtonElement>('.hit');
    if (!buttons || buttons.length === 0) return;
    buttons[Math.min(Math.max(index, 0), buttons.length - 1)]?.focus();
  }

  function onInputKey(event: KeyboardEvent): void {
    if (event.key === 'ArrowDown' && hits.length > 0) {
      event.preventDefault();
      focusHit(0);
    }
  }

  function onHitKey(event: KeyboardEvent, index: number): void {
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      focusHit(index + 1);
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      if (index === 0) input?.focus();
      else focusHit(index - 1);
    }
  }

  function choose(path: string): void {
    onclose();
    openPath(path);
  }
</script>

<Modal {open} title="Search" width="search" align="top" closable={false} bare {onclose}>
  <form class="search" role="search" onsubmit={onSubmit}>
    <div class="input-row">
      <Search size={18} aria-hidden="true" />
      <!-- svelte-ignore a11y_autofocus: the query field is the dialog's first control -->
      <input
        bind:this={input}
        class="query"
        type="search"
        aria-label="Search the workspace"
        placeholder="Search the workspace…"
        autocomplete="off"
        autofocus
        bind:value={query}
        onkeydown={onInputKey}
      />
      <label class="mode">
        <span class="muted">Mode</span>
        <select class="select" value={effectiveMode} onchange={(e) => (mode = e.currentTarget.value as SearchMode)}>
          <option value="hybrid" disabled={!semantic}>Hybrid</option>
          <option value="semantic" disabled={!semantic}>Semantic</option>
          <option value="fts">Keyword</option>
        </select>
      </label>
    </div>
    {#if !semantic}
      <p class="field-hint">Search by meaning needs the knowledge engine. Keyword search is used.</p>
    {/if}
  </form>

  <div class="results" aria-live="polite">
    {#if degraded}
      <p class="notice notice-warn">The knowledge engine is not ready. This is a plain text search.</p>
    {/if}
    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}
    {#if loading && hits.length === 0}
      <p class="muted"><span class="spinner"></span> Searching…</p>
    {/if}

    <ul class="hits" bind:this={list}>
      {#each hits as hit, i (`${i}:${hit.path}`)}
        {@const heading = distinctHeading(hit)}
        <li>
          <button class="hit" onclick={() => choose(hit.path)} onkeydown={(e) => onHitKey(e, i)}>
            <span class="hit-title">
              <KindIcon kind={hit.kind} size={14} />
              <span class="hit-name">{hit.title}</span>
              {#if heading}
                <span class="hit-heading">{heading}</span>
              {/if}
            </span>
            <span class="hit-path">{hit.path}</span>
            {#if hit.snippet}
              <span class="hit-snippet">
                {#each segmentsOf(hit.snippet, terms) as part, j (j)}
                  {#if part.hit}<mark>{part.text}</mark>{:else}{part.text}{/if}
                {/each}
              </span>
            {/if}
          </button>
        </li>
      {/each}
    </ul>

    {#if searched && !loading && hits.length === 0 && !error}
      <p class="muted">No matches for “{searched}”.</p>
    {/if}
  </div>

  <footer class="hints" aria-hidden="true">
    <span>↑↓ Select</span>
    <span>↵ Open</span>
    <span>Esc Close</span>
  </footer>
</Modal>

<style>
  .search {
    flex: none;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .input-row {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 48px;
    padding: 0 16px;
    border-bottom: 1px solid var(--border);
    color: var(--icon);
  }

  .query {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    background: transparent;
    color: var(--text);
    font-size: 16px;
  }

  .query::placeholder {
    color: var(--text-faint);
  }

  .query::-webkit-search-cancel-button {
    -webkit-appearance: none;
    appearance: none;
    display: none;
  }

  .query:focus-visible {
    box-shadow: none;
    outline: none;
  }

  .mode {
    display: flex;
    align-items: center;
    gap: 8px;
    flex: none;
    font-size: 12px;
  }

  .mode .select {
    height: 28px;
  }

  .field-hint {
    margin: 0;
    padding: 0 16px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .results {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
    max-height: 52dvh;
    overflow: auto;
    padding: 4px;
  }

  .results > p {
    margin: 0 8px;
  }

  .hits {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .hit {
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 100%;
    padding: 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
  }

  .hit:hover,
  .hit:focus-visible {
    background: var(--bg-hover);
    box-shadow: none;
    outline: none;
  }

  .hit-title {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-weight: 500;
  }

  .hit-title :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .hit-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hit-heading {
    font-weight: 400;
    color: var(--text-muted);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hit-path {
    padding-left: 20px;
    font-size: 12px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hit-snippet {
    padding-left: 20px;
    font-size: 12px;
    color: var(--text-muted);
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    white-space: normal;
  }

  .hit-snippet mark {
    background: var(--accent-soft);
    color: var(--text);
    border-radius: 2px;
  }

  .hints {
    flex: none;
    display: flex;
    align-items: center;
    gap: 14px;
    height: 32px;
    padding: 0 16px;
    border-top: 1px solid var(--border);
    font-size: 12px;
    color: var(--text-muted);
  }

  /* A touch screen: the close button sits over the input's row, so the query stops short of it; the
     hits and the mode select are a finger high; and the keys the hints name are not pressed there. */
  @media (pointer: coarse) {
    .input-row {
      padding-right: 56px;
    }

    .hit {
      min-height: var(--target-size);
    }

    .mode .select {
      height: var(--target-size);
    }

    .hints {
      display: none;
    }
  }

  /* A phone: the mode choice drops under the query, so the query keeps its width. */
  @media (max-width: 767px) {
    .input-row {
      flex-wrap: wrap;
      height: auto;
      min-height: 48px;
      padding-bottom: 8px;
    }

    .query {
      flex: 1 1 0;
      height: 48px;
    }

    .mode {
      order: 1;
      flex: 1 0 100%;
    }
  }
</style>
