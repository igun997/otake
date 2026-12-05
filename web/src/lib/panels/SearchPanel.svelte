<script lang="ts">
  import { openPath } from '../actions';
  import { api, type Hit, type SearchMode } from '../api';
  import KindIcon from '../ui/KindIcon.svelte';
  import { ui } from '../stores/ui.svelte';
  import { vault } from '../stores/vault.svelte';
  import { errorMessage } from '../util';

  let query = $state('');
  let mode = $state<SearchMode>('hybrid');
  let hits = $state<Hit[]>([]);
  let searched = $state('');
  let degraded = $state(false);
  let loading = $state(false);
  let error = $state('');
  let input = $state<HTMLInputElement>();
  let seq = 0;

  const semantic = $derived(vault.status?.adapter.semantic ?? false);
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

  // Searches 300 ms after the last keystroke.
  $effect(() => {
    const text = query;
    const m = effectiveMode;
    const timer = window.setTimeout(() => void run(text, m), 300);
    return () => clearTimeout(timer);
  });

  // Focus requests from the ribbon, the command palette and the search shortcut.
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
</script>

<div class="panel">
  <form class="search" role="search" onsubmit={onSubmit}>
    <input
      bind:this={input}
      class="input search-input"
      type="search"
      aria-label="Search the vault"
      placeholder="Search the vault…"
      autocomplete="off"
      bind:value={query}
    />
    <div class="mode-row">
      <label class="mode">
        <span class="muted">Mode</span>
        <select
          class="select"
          value={effectiveMode}
          onchange={(e) => (mode = e.currentTarget.value as SearchMode)}
        >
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

    <ul class="hits">
      {#each hits as hit, i (`${i}:${hit.path}`)}
        {@const heading = distinctHeading(hit)}
        <li>
          <button class="hit" onclick={() => openPath(hit.path)}>
            <span class="hit-title">
              <KindIcon kind={hit.kind} size={13} />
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
</div>

<style>
  .panel {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .search {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 4px 10px 10px;
  }

  .search-input {
    width: 100%;
  }

  .mode-row {
    display: flex;
  }

  .mode {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
  }

  .field-hint {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
  }

  .results {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 6px 24px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .results > p {
    margin: 0 6px;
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
    padding: 6px 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
  }

  .hit:hover {
    background: var(--bg-hover);
  }

  .hit-title {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-weight: 600;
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
    font-size: 11px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hit-snippet {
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
</style>
