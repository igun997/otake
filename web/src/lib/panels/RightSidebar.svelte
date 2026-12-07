<script lang="ts">
  import { api, type Backlink, type Hit, type Link } from '../api';
  import { createLinkedNote, openPath } from '../actions';
  import { meta } from '../stores/meta.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { ui } from '../stores/ui.svelte';
  import { session } from '../stores/session.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { noteTitle } from '../util';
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
</script>

<aside class="right" aria-label="Note details">
  <!-- Only shown while the panel lies over the page (narrow windows): it covers its own toggle. -->
  <button class="icon-btn close" aria-label="Close details" title="Close details" onclick={() => ui.toggleRight()}>
    <X size={16} aria-hidden="true" />
  </button>
  {#if activePath === null}
    <p class="empty muted">No file open.</p>
  {:else if data}
    {#if data.kind === 'note'}
      <Section title="Outline" count={data.headings.length}>
        {#if data.headings.length === 0}
          <p class="muted">No headings.</p>
        {:else}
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
        {/if}
      </Section>

      <Section title="Outgoing links" count={outgoing.length}>
        {#if outgoing.length === 0}
          <p class="muted">No links.</p>
        {:else}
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
        {/if}
      </Section>
    {/if}

    <Section title="Backlinks" count={backlinkCount}>
      {#if groups.length === 0}
        <p class="muted">No backlinks.</p>
      {:else}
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
      {/if}
    </Section>

    {#if workspace.status?.adapter.similar}
      <Section title="Similar" count={similar.length}>
        {#if similar.length === 0}
          <p class="muted">No similar notes.</p>
        {:else}
          <ul class="list">
            {#each similar as hit, i (`${i}:${hit.path}`)}
              <li>
                <button class="item" onclick={() => openPath(hit.path)}>
                  <span class="item-text">{hit.title}</span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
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
</style>
