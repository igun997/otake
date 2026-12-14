<script lang="ts">
  // What the agent hands back, drawn from data: text, figures, bars, a table, sources.
  // The native app draws the same parts from the same data (DESIGN.md, "The agent").
  import { openPath } from '../actions';
  import { api, type Block } from '../api';
  import { agent } from '../stores/agent.svelte';
  import { session } from '../stores/session.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { basename } from '../util';
  import Markup from './Markup.svelte';

  let {
    blocks,
    fresh = false,
    by,
  }: {
    blocks: Block[];
    fresh?: boolean;
    /** The agent of a plugin whose answer this is, when it is one: its media can be marked up. */
    by?: string;
  } = $props();

  /** A date, a number, an id: a cell of one short word is kept on one line. */
  function isShort(cell: string): boolean {
    return cell.length <= 14 && !/\s/.test(cell);
  }

  function most(rows: { value: number }[]): number {
    return Math.max(1, ...rows.map((row) => row.value));
  }

  /** What a person is drawing on: a video stopped at a time, or a picture. */
  let marking = $state<{ path: string; kind: 'video' | 'image'; time: number } | null>(null);
  let marked = $state(false);

  // Drawing on a result is for the answers of an agent a plugin brings, which mends what it made.
  const markable = $derived(
    by !== undefined && session.canWrite && agent.agents.some((known) => known.id === by),
  );

  function mark(event: MouseEvent & { currentTarget: HTMLButtonElement }, path: string, kind: 'video' | 'image'): void {
    const player = event.currentTarget.closest('figure')?.querySelector('video');
    player?.pause();
    marking = { path, kind, time: player?.currentTime ?? 0 };
    marked = true;
  }

  /**
   * Where a media block gets its file. The address changes when the file does: a video that was
   * rendered again under its old name is fetched again, not played from what the browser kept.
   */
  function current(path: string): string {
    const changed = workspace.entry(path)?.mtime;
    return changed === undefined ? api.rawUrl(path) : `${api.rawUrl(path)}&v=${changed}`;
  }

  /** What a media block plays, told by the ending of its file. */
  function kindOf(path: string): 'video' | 'audio' | 'image' {
    const ending = path.slice(path.lastIndexOf('.') + 1).toLowerCase();
    if (['mp4', 'mov', 'mkv', 'webm', 'avi', 'm4v', 'ogv', 'mpeg', 'mpg', '3gp'].includes(ending)) return 'video';
    if (['mp3', 'wav', 'm4a', 'ogg', 'oga', 'flac', 'aac', 'opus', 'wma', 'weba'].includes(ending)) return 'audio';
    return 'image';
  }
</script>

<div class="blocks" class:fresh>
  {#each blocks as block, index (index)}
    <div class="block" style:--i={index}>
      {#if block.type === 'text'}
        <p class="prose">{block.text}</p>
      {:else if block.type === 'stats'}
        <dl class="stats">
          {#each block.items as item, at (at)}
            <div class="stat">
              <dt>{item.label}</dt>
              <dd class="num">{item.value}{#if item.note}<span class="stat-note">{item.note}</span>{/if}</dd>
            </div>
          {/each}
        </dl>
      {:else if block.type === 'bars'}
        {@const top = most(block.rows)}
        <h4 class="block-title">{block.title}</h4>
        <ul class="bars">
          {#each block.rows as row, at (at)}
            <li class="bar-row">
              <span class="bar-label" title={row.label}>{row.label}</span>
              <span class="bar-track" aria-hidden="true">
                <span class="bar-fill" style:--v={row.value / top} style:--j={at}></span>
              </span>
              <span class="bar-value num">{row.value}</span>
            </li>
          {/each}
        </ul>
      {:else if block.type === 'table'}
        <h4 class="block-title" id="t-{index}">{block.title}</h4>
        <!-- A wide table scrolls inside its own box, by keyboard too; the page never does. -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="table-box" role="region" aria-labelledby="t-{index}" tabindex="0" style:--cols={block.columns.length}>
          <table>
            <thead>
              <tr>{#each block.columns as column, at (at)}<th scope="col">{column}</th>{/each}</tr>
            </thead>
            <tbody>
              {#each block.rows as row, r (r)}
                <tr>{#each row as cell, at (at)}<td class:num={at === 0} class:short={isShort(cell)}>{cell}</td>{/each}</tr>
              {/each}
            </tbody>
          </table>
        </div>
      {:else if block.type === 'media'}
        {@const kind = kindOf(block.path)}
        <figure class="media">
          {#if kind === 'video'}
            <!-- A file of the workspace has no caption track. -->
            <!-- svelte-ignore a11y_media_has_caption -->
            <video controls playsinline preload="metadata" src={current(block.path)}></video>
          {:else if kind === 'audio'}
            <audio controls preload="metadata" src={current(block.path)}></audio>
          {:else}
            <img src={current(block.path)} alt={basename(block.path)} loading="lazy" decoding="async" />
          {/if}
          <figcaption>
            <button type="button" class="source" onclick={() => openPath(block.path)}>{basename(block.path)}</button>
            {#if markable && kind !== 'audio'}
              <button type="button" class="btn btn-sm" onclick={(event) => mark(event, block.path, kind)}>Mark up</button>
            {/if}
          </figcaption>
        </figure>
      {:else if block.type === 'sources'}
        <p class="sources">
          From
          {#each block.items as item, at (at)}{at > 0 ? ', ' : ' '}<button
              type="button"
              class="source"
              onclick={() => openPath(item.path)}>{item.title}</button
            >{/each}
        </p>
      {/if}
    </div>
  {/each}
</div>

{#if marking && by !== undefined}
  {#key marking}
    <Markup bind:open={marked} path={marking.path} kind={marking.kind} time={marking.time} to={by} />
  {/key}
{/if}

<style>
  .blocks {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }

  .block {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  /* Parts of a result that just came in arrive one after the other. */
  .fresh > .block {
    animation: rise var(--arrive) var(--ease) backwards;
    animation-delay: calc(min(var(--i), 6) * 40ms);
  }

  .block-title {
    font-size: 13px;
    font-weight: 500;
    color: var(--text-muted);
  }

  /* A video of any shape: as wide as the answer, never taller than most of the window. */
  .media {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    min-width: 0;
  }

  .media video,
  .media img {
    max-inline-size: 100%;
    max-block-size: min(70vh, 640px);
    border-radius: var(--radius);
    background: var(--bg-sunken);
  }

  .media audio {
    inline-size: min(100%, 420px);
  }

  .media figcaption {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    font-size: 13px;
    color: var(--text-muted);
  }

  .prose {
    max-width: 65ch;
    overflow-wrap: break-word;
    text-wrap: pretty;
    white-space: pre-line;
  }

  .stats {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(88px, 1fr));
    gap: 12px;
    margin: 0;
  }

  .stat {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .stat dt {
    font-size: 13px;
    color: var(--text-muted);
  }

  .stat dd {
    margin: 0;
    font-size: 22px;
    font-weight: 600;
    line-height: 1.2;
    letter-spacing: -0.01em;
    overflow-wrap: anywhere;
  }

  .stat-note {
    display: block;
    font-size: 13px;
    font-weight: 400;
    letter-spacing: 0;
    color: var(--text-muted);
  }

  .bars {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .bar-row {
    display: grid;
    grid-template-columns: minmax(0, 9em) minmax(0, 1fr) minmax(2ch, auto);
    align-items: center;
    gap: 12px;
    font-size: 14px;
  }

  .bar-label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .bar-track {
    height: 8px;
    overflow: hidden;
    border-radius: 2px;
    background: var(--bg-sunken);
  }

  /* Scaled, not resized: the bar is drawn by the compositor. */
  .bar-fill {
    display: block;
    height: 100%;
    background: var(--accent);
    transform-origin: left;
    scale: var(--v) 1;
  }

  .bar-fill:dir(rtl) {
    transform-origin: right;
  }

  .fresh .bar-fill {
    animation: grow 320ms var(--ease) backwards;
    animation-delay: calc(120ms + min(var(--j), 8) * 40ms);
  }

  .bar-value {
    color: var(--text-muted);
    text-align: end;
  }

  .table-box {
    max-width: 100%;
    overflow-x: auto;
  }

  /* A column keeps room for a few words: on a narrow screen the table scrolls in its box
     instead of breaking every cell into a word a line. */
  table {
    width: 100%;
    min-width: calc(var(--cols, 1) * 6.5em);
    border-collapse: collapse;
    font-size: 14px;
  }

  th,
  td {
    padding: 8px 12px 8px 0;
    border-bottom: 1px solid var(--border);
    text-align: start;
    vertical-align: top;
  }

  th {
    font-size: 13px;
    font-weight: 500;
    color: var(--text-muted);
    white-space: nowrap;
  }

  tbody tr:last-child > td {
    border-bottom: 0;
  }

  :is(th, td):last-child {
    padding-inline-end: 0;
  }

  td.num {
    color: var(--text-muted);
  }

  td.short {
    white-space: nowrap;
  }

  /* A cell of several words keeps a readable measure; the table scrolls before it breaks them up. */
  td:not(.short) {
    min-width: 11em;
  }

  .sources {
    font-size: 13px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .source {
    display: inline;
    padding: 0;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    text-align: start;
    text-decoration: underline;
    text-decoration-color: var(--link-underline);
    text-underline-offset: 2px;
  }

  @keyframes rise {
    from {
      opacity: 0;
      translate: 0 8px;
    }
  }

  @keyframes grow {
    from {
      scale: 0 1;
    }
  }

  /* Reduced motion: things still arrive, without travelling. */
  @media (prefers-reduced-motion: reduce) {
    .fresh > .block {
      animation-name: fade;
    }

    .fresh .bar-fill {
      animation: none;
    }
  }

  @keyframes fade {
    from {
      opacity: 0;
    }
  }
</style>
