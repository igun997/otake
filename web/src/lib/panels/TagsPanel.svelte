<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity';
  import { ChevronRight } from '@lucide/svelte';
  import { openPath } from '../actions';
  import { api, type TagCount, type TagNote } from '../api';
  import { tabs } from '../stores/tabs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { vault } from '../stores/vault.svelte';
  import { errorMessage, naturalCompare } from '../util';

  type TagNode = { name: string; full: string; count: number | null; children: Map<string, TagNode> };

  let tags = $state<TagCount[]>([]);
  let selected = $state<string | null>(null);
  let notes = $state<TagNote[]>([]);
  let error = $state('');
  let nestedCounts = $state<Record<string, number>>({});
  const collapsed = new SvelteSet<string>();
  let seq = 0;

  /** Nested tags: "a/b" is a child of "a". Parents without a note of their own have no count. */
  function buildTree(list: TagCount[]): TagNode {
    const top: TagNode = { name: '', full: '', count: null, children: new Map() };
    for (const { tag, count } of list) {
      const parts = tag.split('/');
      let node = top;
      let full = '';
      parts.forEach((part, i) => {
        full = i === 0 ? part : `${full}/${part}`;
        let child = node.children.get(part);
        if (!child) {
          child = { name: part, full, count: null, children: new Map() };
          node.children.set(part, child);
        }
        if (i === parts.length - 1) child.count = count;
        node = child;
      });
    }
    return top;
  }

  function sortedChildren(node: TagNode): TagNode[] {
    return [...node.children.values()].sort((a, b) => naturalCompare(a.name, b.name));
  }

  const root = $derived(buildTree(tags));

  /** Distinct notes under each parent tag that has no note of its own; the tag endpoint includes nested tags. */
  async function countNested(list: TagCount[]): Promise<Record<string, number>> {
    const own = new Set(list.map((t) => t.tag));
    const parents = new Set<string>();
    for (const { tag } of list) {
      const parts = tag.split('/');
      for (let i = 1; i < parts.length; i++) {
        const parent = parts.slice(0, i).join('/');
        if (!own.has(parent)) parents.add(parent);
      }
    }
    const pairs = await Promise.all(
      [...parents].map(async (parent) => [parent, (await api.tag(parent)).length] as const),
    );
    return Object.fromEntries(pairs);
  }

  async function loadTags(): Promise<void> {
    try {
      tags = await api.tags();
      nestedCounts = await countNested(tags);
    } catch (err) {
      error = errorMessage(err);
    }
  }

  async function select(name: string): Promise<void> {
    selected = name;
    const id = ++seq;
    try {
      const list = await api.tag(name);
      if (id === seq) notes = list;
    } catch (err) {
      if (id === seq) error = errorMessage(err);
    }
  }

  function toggle(full: string): void {
    if (collapsed.has(full)) collapsed.delete(full);
    else collapsed.add(full);
  }

  // Counts follow the tree and the open tab (tags are edited in the notes).
  $effect(() => {
    void vault.entries;
    void tabs.activeKey;
    if (vault.active) void loadTags();
  });

  // A tag clicked in a note: show it, with its parents expanded.
  $effect(() => {
    const req = ui.tagRequest;
    if (!req) return;
    const parts = req.tag.split('/');
    for (let i = 1; i < parts.length; i++) collapsed.delete(parts.slice(0, i).join('/'));
    void select(req.tag);
  });
</script>

{#snippet branch(node: TagNode, depth: number)}
  <ul class="tag-list">
    {#each sortedChildren(node) as child (child.full)}
      {@const open = !collapsed.has(child.full)}
      {@const hasChildren = child.children.size > 0}
      {@const shown = child.count ?? nestedCounts[child.full] ?? null}
      <li>
        <div class="tag-row" class:active={selected === child.full} style:padding-left="{4 + depth * 12}px">
          {#if hasChildren}
            <button
              class="chev-btn"
              aria-label={open ? 'Collapse ' + child.full : 'Expand ' + child.full}
              aria-expanded={open}
              onclick={() => toggle(child.full)}
            >
              <span class="chev" class:open>
                <ChevronRight size={12} aria-hidden="true" />
              </span>
            </button>
          {:else}
            <span class="chev-space" aria-hidden="true"></span>
          {/if}
          <button class="tag-btn" aria-pressed={selected === child.full} onclick={() => select(child.full)}>
            <span class="tag-name">#{child.name}</span>
            {#if shown !== null}
              <span class="count">{shown}</span>
            {/if}
          </button>
        </div>
        {#if hasChildren && open}
          {@render branch(child, depth + 1)}
        {/if}
      </li>
    {/each}
  </ul>
{/snippet}

<div class="panel">
  {#if error}
    <p class="notice notice-error" role="alert">{error}</p>
  {/if}

  {#if tags.length === 0}
    <p class="muted hint">No tags yet. Write #tags in your notes.</p>
  {:else}
    <div class="tags" aria-label="Tags">
      {@render branch(root, 0)}
    </div>
  {/if}

  {#if selected}
    <section class="notes" aria-label="Notes tagged {selected}">
      <h3>#{selected}</h3>
      {#if notes.length === 0}
        <p class="muted">No notes.</p>
      {:else}
        <ul>
          {#each notes as note (note.path)}
            <li>
              <button class="note-link" onclick={() => openPath(note.path)}>
                <span class="note-title">{note.title}</span>
                <span class="note-path">{note.path}</span>
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  {/if}
</div>

<style>
  .panel {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-height: 0;
    overflow: auto;
    padding: 2px 6px 24px;
  }

  .hint {
    padding: 4px 8px;
  }

  .tag-list {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .tag-row {
    display: flex;
    align-items: center;
    gap: 2px;
    height: var(--row-h);
    border-radius: 4px;
  }

  .tag-row:hover {
    background: var(--bg-hover);
  }

  .tag-row.active {
    background: var(--bg-active);
  }

  .chev-btn {
    display: inline-flex;
    width: 18px;
    height: 20px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--text-faint);
    flex: none;
  }

  .chev {
    display: inline-flex;
    transition: transform var(--transition);
  }

  .chev.open {
    transform: rotate(90deg);
  }

  .chev-space {
    width: 18px;
    flex: none;
  }

  .tag-btn {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 2px 6px;
    border: 0;
    background: transparent;
    text-align: left;
  }

  .tag-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--accent-strong);
  }

  .count {
    font-size: 11px;
    color: var(--text-faint);
    flex: none;
  }

  .notes {
    margin-top: 16px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }

  .notes h3 {
    font-size: 12px;
    margin-bottom: 6px;
    color: var(--text-muted);
  }

  .notes ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .note-link {
    display: flex;
    flex-direction: column;
    width: 100%;
    padding: 4px 6px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
  }

  .note-link:hover {
    background: var(--bg-hover);
  }

  .note-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .note-path {
    font-size: 11px;
    color: var(--text-faint);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
