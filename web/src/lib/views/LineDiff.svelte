<script lang="ts">
  import type { DiffLine } from '../diff';

  // Lines of an older version against the current note. Lines only in the older version are removed
  // since then; lines only in the current note are added since then.
  let { lines }: { lines: DiffLine[] } = $props();

  const SIGN: Record<DiffLine['kind'], string> = { same: '', added: '+', removed: '−' };
  const WORD: Record<DiffLine['kind'], string> = { same: '', added: 'Added: ', removed: 'Removed: ' };
</script>

<p class="legend muted">
  <span class="chip removed" aria-hidden="true">−</span> Only in this version
  <span class="chip added" aria-hidden="true">+</span> Only in the current note
</p>
<ol class="diff" aria-label="Changes from this version to the current note">
  {#each lines as line, i (i)}
    <li class="line {line.kind}">
      <span class="sr-only">{WORD[line.kind]}</span>
      <span class="sign" aria-hidden="true">{SIGN[line.kind]}</span>
      <span class="text">{line.text || ' '}</span>
    </li>
  {/each}
</ol>

<style>
  .legend {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 10px;
    margin: 0 0 16px;
    font-size: 13px;
  }

  .chip {
    display: inline-flex;
    justify-content: center;
    width: 18px;
    height: 18px;
    border-radius: var(--radius-sm);
    font-family: ui-monospace, monospace;
    line-height: 1;
  }

  .chip.added,
  .line.added {
    background: var(--ok-soft);
  }

  .chip.added {
    color: var(--ok);
  }

  .chip.removed,
  .line.removed {
    background: var(--danger-soft);
  }

  .chip.removed {
    color: var(--danger);
  }

  .diff {
    margin: 0;
    padding: 0;
    list-style: none;
    font-family: ui-monospace, monospace;
    font-size: 13px;
    line-height: 1.6;
  }

  .line {
    display: flex;
    gap: 8px;
    min-width: 0;
    padding: 0 6px;
    border-radius: var(--radius-sm);
  }

  .sign {
    flex: none;
    width: 1ch;
    color: var(--text-muted);
  }

  .text {
    min-width: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    margin: -1px;
    padding: 0;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
    border: 0;
  }
</style>
