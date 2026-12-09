<script lang="ts">
  import { api, revisions, type Backlink, type Hit, type Link, type Revision } from '../api';
  import { createLinkedNote, openPath } from '../actions';
  import { history } from '../stores/history.svelte';
  import { meta } from '../stores/meta.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import { session } from '../stores/session.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { errorMessage, formatTime, noteTitle, relativeTime } from '../util';
  import { X } from '@lucide/svelte';
  import Section from './Section.svelte';

  const activePath = $derived(tabs.active && tabs.active.kind !== 'graph' ? tabs.active.path : null);
  const data = $derived(activePath !== null && meta.path === activePath ? meta.data : null);

  type BacklinkGroup = { path: string; title: string; items: Backlink[] };

  const groups = $derived.by<BacklinkGroup[]>(() => {
    const byPath = new Map<string, BacklinkGroup>();
    for (const link of data?.backlinks ?? []) {
      let group = byPath.get(link.path);
      if (!group) {
        group = { path: link.path, title: link.title, items: [] };
        byPath.set(link.path, group);
      }
      group.items.push(link);
    }
    return [...byPath.values()];
  });

  const backlinkCount = $derived(data?.backlinks.length ?? 0);

  type OutgoingLink = { key: string; link: Link; count: number; embed: boolean };

  // One row per distinct target, however many times the note links to it.
  const outgoing = $derived.by<OutgoingLink[]>(() => {
    const byKey = new Map<string, OutgoingLink>();
    for (const link of data?.links ?? []) {
      const key = link.resolved ? `note:${link.resolved}` : `new:${link.target}`;
      const seen = byKey.get(key);
      if (seen) {
        seen.count += 1;
        seen.embed ||= link.embed;
      } else {
        byKey.set(key, { key, link, count: 1, embed: link.embed });
      }
    }
    return [...byKey.values()];
  });

  let similar = $state<Hit[]>([]);

  // Similar notes depend on the adapter; refreshed when the open file changes.
  $effect(() => {
    const path = activePath;
    const available = workspace.status?.adapter.similar ?? false;
    if (path === null || !available) {
      similar = [];
      return;
    }
    let current = true;
    api.similar(path, 8).then(
      (res) => {
        if (current) similar = res.hits;
      },
      (err: unknown) => {
        if (!current) return;
        similar = [];
        toasts.error(err);
      },
    );
    return () => {
      current = false;
    };
  });

  function openBacklink(link: Backlink): void {
    openPath(link.path);
    ui.scrollTo(link.path, link.line);
  }

  function openHeading(line: number): void {
    if (activePath) ui.scrollTo(activePath, line);
  }

  // The saved states of the file on screen, newest first. Reloaded when the server says its history changed.
  const SHOWN = 10;
  const historyTick = $derived(history.changed?.path === activePath ? history.changed.seq : 0);
  let revs = $state<Revision[] | null>(null);
  let historyError = $state('');
  let expanded = $state(false);
  let openingRev = $state<string | null>(null);
  // The file the list belongs to. Not state: the effect below reads only the path and the change tick.
  let listedPath: string | null = null;

  $effect(() => {
    const path = activePath;
    void historyTick;
    if (path === null) {
      revs = null;
      listedPath = null;
      return;
    }
    if (path !== listedPath) {
      revs = null;
      expanded = false;
      listedPath = path;
    }
    let current = true;
    historyError = '';
    revisions.list(path).then(
      (list) => {
        if (current) revs = list;
      },
      (err: unknown) => {
        if (current) historyError = errorMessage(err);
      },
    );
    return () => {
      current = false;
    };
  });

  async function openRevision(revision: Revision): Promise<void> {
    const path = activePath;
    if (path === null) return;
    openingRev = revision.id;
    try {
      const saved = await revisions.get(revision.id);
      if (saved.content === null) {
        toasts.show('The text of this version is not kept.', 'error');
        return;
      }
      history.view({ path, revision: saved.revision, content: saved.content });
    } catch (err) {
      toasts.error(err);
    } finally {
      openingRev = null;
    }
  }

  // Find in page can match text in the entries past the first ten, which stay hidden until then:
  // a match opens them, as Show more does.
  function onBeforeMatch(node: HTMLElement): () => void {
    const reveal = (): void => {
      expanded = true;
    };
    node.addEventListener('beforematch', reveal);
    return () => node.removeEventListener('beforematch', reveal);
  }
</script>

<aside class="right" aria-label="Note details">
  <!-- Only shown while the panel lies over the page (narrow windows): it covers its own toggle.
       In the drawer of a phone-sized window it is also where focus lands. -->
  <!-- svelte-ignore a11y_autofocus -->
  <button
    class="icon-btn close"
    aria-label="Close details"
    title="Close details"
    autofocus={viewport.compact}
    onclick={() => ui.toggleRight()}
  >
    <X size={16} aria-hidden="true" />
  </button>
  {#if activePath === null}
    <p class="empty muted">No file open.</p>
  {:else if data}
    {@const outline = data.kind === 'note' && data.headings.length > 0}
    {@const links = data.kind === 'note' && outgoing.length > 0}
    {@const history = historyError !== '' || revs === null || revs.length > 0}
    {@const alike = Boolean(workspace.status?.adapter.similar) && similar.length > 0}
    {#if !outline && !links && groups.length === 0 && !history && !alike}
      <p class="empty muted">Nothing links here yet.</p>
    {/if}
    {#if data.kind === 'note'}
      {#if outline}
        <Section title="Outline" count={data.headings.length}>
          <ul class="list">
            {#each data.headings as heading, i (i)}
              <li>
                <button
                  class="item heading"
                  style:padding-left="{6 + (heading.level - 1) * 12}px"
                  onclick={() => openHeading(heading.line)}
                >
                  {heading.text}
                </button>
              </li>
            {/each}
          </ul>
        </Section>
      {/if}

      {#if links}
        <Section title="Outgoing links" count={outgoing.length}>
          <ul class="list">
            {#each outgoing as item (item.key)}
              <li>
                {#if item.link.resolved}
                  <button class="item" onclick={() => openPath(item.link.resolved ?? '')}>
                    <span class="item-text">{item.link.display ?? item.link.target}</span>
                    {#if item.embed}<span class="tag-badge">embed</span>{/if}
                    {#if item.count > 1}<span class="tag-badge">×{item.count}</span>{/if}
                  </button>
                {:else if session.canWrite}
                  <button class="item unresolved" title="Create this note" onclick={() => createLinkedNote(item.link.target)}>
                    <span class="item-text">{item.link.display ?? item.link.target}</span>
                    <span class="tag-badge">new</span>
                    {#if item.count > 1}<span class="tag-badge">×{item.count}</span>{/if}
                  </button>
                {/if}
              </li>
            {/each}
          </ul>
        </Section>
      {/if}
    {/if}

    {#if groups.length > 0}
      <Section title="Backlinks" count={backlinkCount}>
        {#each groups as group (group.path)}
          <div class="group">
            <button class="group-title" title={group.path} onclick={() => openPath(group.path)}>
              {noteTitle(group.path)}
            </button>
            <ul class="list">
              {#each group.items as link, i (i)}
                <li>
                  <button class="item context" onclick={() => openBacklink(link)}>
                    {link.context.trim()}
                  </button>
                </li>
              {/each}
            </ul>
          </div>
        {/each}
      </Section>
    {/if}

    {#if history}
    <Section title="History" count={revs?.length}>
      {#if historyError}
        <p class="notice notice-error" role="alert">{historyError}</p>
      {:else if revs === null}
        <p class="muted"><span class="spinner"></span> Loading…</p>
      {:else}
        <ol class="list" {@attach onBeforeMatch}>
          {#each revs as revision, i (revision.id)}
            <li hidden={i < SHOWN || expanded ? undefined : 'until-found'}>
              {#if revision.text}
                <button
                  class="item rev"
                  title="Open this version"
                  disabled={openingRev !== null}
                  onclick={() => void openRevision(revision)}
                >
                  {@render revisionRow(revision)}
                </button>
              {:else}
                <div class="item rev static" title="The text of this version is not kept">
                  {@render revisionRow(revision)}
                </div>
              {/if}
            </li>
          {/each}
        </ol>
        {#if revs.length > SHOWN && !expanded}
          <button type="button" class="btn btn-sm btn-ghost show-more" onclick={() => (expanded = true)}>
            Show more
          </button>
        {/if}
      {/if}
    </Section>
    {/if}

    {#snippet revisionRow(revision: Revision)}
      <span class="rev-text"><strong>{revision.by?.name ?? 'Outside Otake'}</strong> {revision.action}</span>
      <time class="when" datetime={new Date(revision.time).toISOString()} title={formatTime(revision.time)}>
        {relativeTime(revision.time)}
      </time>
    {/snippet}

    {#if alike}
      <Section title="Similar" count={similar.length}>
          <ul class="list">
            {#each similar as hit, i (`${i}:${hit.path}`)}
              <li>
                <button class="item" onclick={() => openPath(hit.path)}>
                  <span class="item-text">{hit.title}</span>
                </button>
              </li>
            {/each}
          </ul>
      </Section>
    {/if}
  {:else}
    <p class="empty muted"><span class="spinner"></span> Loading…</p>
  {/if}
</aside>

<style>
  .right {
    width: var(--right-w);
    flex: none;
    overflow: auto;
    border-left: 1px solid var(--border);
    background: var(--bg);
    display: flex;
    flex-direction: column;
    padding: 8px 4px 24px;
  }

  /* In a narrow window the panel lies over the page instead of squeezing it. */
  .close {
    display: none;
    align-self: flex-end;
    margin: 0 4px 4px;
  }

  @media (max-width: 1100px) {
    .right {
      position: absolute;
      inset: 0 0 0 auto;
      z-index: 5;
      max-width: calc(100% - 48px);
      box-shadow: var(--shadow);
    }

    .close {
      display: inline-flex;
    }
  }

  /* In the drawer of a phone-sized window the panel is the drawer's whole panel, not a layer of its own. */
  :global(.drawer-sheet) .right {
    position: static;
    flex: 1;
    min-height: 0;
    max-width: none;
    border-left: 0;
    box-shadow: none;
  }

  .empty {
    padding: 12px;
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    min-width: 0;
    min-height: 28px;
    padding: 3px 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    font-size: 14px;
    text-align: left;
    color: var(--text);
  }

  .item:hover {
    background: var(--bg-hover);
  }

  .item-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item.heading {
    color: var(--text-muted);
  }

  .item.unresolved .item-text {
    color: var(--text-faint);
    font-style: italic;
  }

  .item.context {
    white-space: normal;
    overflow-wrap: anywhere;
    color: var(--text-muted);
    font-size: 12px;
    line-height: 1.4;
  }

  .tag-badge {
    flex: none;
    font-size: 12px;
    padding: 0 6px;
    border-radius: var(--radius-sm);
    background: var(--bg-tag);
    color: var(--text-muted);
    line-height: 18px;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 1px;
    margin-bottom: 8px;
  }

  .group-title {
    min-height: 28px;
    padding: 2px 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text);
    font-size: 14px;
    font-weight: 500;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .group-title:hover {
    background: var(--bg-hover);
  }

  .rev-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rev-text strong {
    font-weight: 500;
  }

  .rev.static {
    cursor: default;
  }

  .rev.static:hover {
    background: transparent;
  }

  .when {
    flex: none;
    font-size: 12px;
    color: var(--text-faint);
    white-space: nowrap;
  }

  .show-more {
    align-self: flex-start;
    margin: 2px 8px 0;
  }

  /* A finger: every row of the panel is 44 px tall. The mouse keeps the compact rows above. */
  @media (pointer: coarse) {
    .item,
    .group-title {
      min-height: var(--target-size);
    }

    .show-more {
      height: var(--target-size);
    }
  }
</style>
