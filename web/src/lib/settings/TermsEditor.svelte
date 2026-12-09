<script lang="ts">
  import { onMount } from 'svelte';
  import { Plus, Trash2 } from '@lucide/svelte';
  import { api, type Term } from '../api';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../util';

  // A row as typed: the spelling, and its misheard forms separated by commas.
  type Row = { key: number; term: string; heard: string };

  let rows = $state<Row[]>([]);
  let nextKey = 0;
  let loading = $state(true);
  let loadError = $state('');
  let saving = $state(false);

  function rowOf(t: Term): Row {
    return { key: nextKey++, term: t.term, heard: t.heard.join(', ') };
  }

  /**
   * The rows as the server takes them. A row with nothing in it is left out; a row with only misheard
   * forms is sent, so the server says what is missing.
   */
  function termsOf(): Term[] {
    return rows.flatMap((r) => {
      const term = r.term.trim();
      const heard = r.heard
        .split(',')
        .map((h) => h.trim())
        .filter((h) => h !== '');
      return term === '' && heard.length === 0 ? [] : [{ term, heard }];
    });
  }

  async function load(): Promise<void> {
    loading = true;
    try {
      const { terms } = await api.getTerms();
      rows = terms.map(rowOf);
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    } finally {
      loading = false;
    }
  }

  async function save(): Promise<void> {
    saving = true;
    try {
      // The server answers what it stored (trimmed, merged), and the rows show that.
      const { terms } = await api.setTerms(termsOf());
      rows = terms.map(rowOf);
      toasts.show('Terms saved.', 'ok');
    } catch (err) {
      toasts.error(err);
    } finally {
      saving = false;
    }
  }

  function addRow(): void {
    rows = [...rows, { key: nextKey++, term: '', heard: '' }];
  }

  function removeRow(key: number): void {
    rows = rows.filter((r) => r.key !== key);
  }

  onMount(() => {
    void load();
  });
</script>

<div class="terms">
  <h4 class="setting-label">Terms</h4>
  <p class="field-hint">
    Names, products and abbreviations as they are spelled. Whisper is told them before it listens, and the ways they were
    misheard are corrected in every transcript.
  </p>

  {#if loading}
    <p class="field-hint"><span class="spinner"></span> Loading terms…</p>
  {:else if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {:else}
    {#if rows.length > 0}
      <ul class="rows">
        {#each rows as row (row.key)}
          <li class="term">
            <div class="term-fields">
              <label class="field">
                <span>Spelling</span>
                <input class="input" bind:value={row.term} autocomplete="off" spellcheck="false" />
              </label>
              <label class="field">
                <span>Misheard as</span>
                <input class="input" bind:value={row.heard} autocomplete="off" spellcheck="false" placeholder="Comma separated" />
              </label>
            </div>
            <button type="button" class="icon-btn" aria-label="Remove {row.term || 'empty term'}" title="Remove" onclick={() => removeRow(row.key)}>
              <Trash2 size={15} aria-hidden="true" />
            </button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="field-hint">No terms yet.</p>
    {/if}

    <div class="actions">
      <button type="button" class="btn" onclick={addRow}>
        <Plus size={14} aria-hidden="true" />
        Add term
      </button>
      <button type="button" class="btn btn-primary" onclick={save} disabled={saving} aria-busy={saving}>
        {#if saving}<span class="spinner"></span>{/if}
        Save terms
      </button>
    </div>
  {/if}
</div>

<style>
  .terms {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-width: 0;
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }

  h4 {
    margin: 0;
  }

  .term-fields {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    flex: 1 1 0;
    gap: 8px 12px;
    min-width: 0;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  @media (max-width: 767px) {
    .term-fields {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
