<script lang="ts">
  import FilesPanel from './FilesPanel.svelte';
  import SearchPanel from './SearchPanel.svelte';
  import TagsPanel from './TagsPanel.svelte';
  import { ui, type LeftTab } from '../stores/ui.svelte';

  const tabs: { id: LeftTab; label: string }[] = [
    { id: 'files', label: 'Files' },
    { id: 'search', label: 'Search' },
    { id: 'tags', label: 'Tags' },
  ];

  function onTabKey(event: KeyboardEvent, index: number): void {
    const count = tabs.length;
    let next: number | null = null;
    if (event.key === 'ArrowRight') next = (index + 1) % count;
    else if (event.key === 'ArrowLeft') next = (index - 1 + count) % count;
    if (next === null) return;
    event.preventDefault();
    const id = tabs[next]?.id;
    if (id) ui.leftTab = id;
    document.getElementById(`left-tab-${id}`)?.focus();
  }
</script>

<aside class="left" aria-label="Sidebar">
  <div class="tablist" role="tablist" aria-label="Sidebar sections">
    {#each tabs as tab, i (tab.id)}
      <button
        id="left-tab-{tab.id}"
        role="tab"
        class="tab"
        aria-selected={ui.leftTab === tab.id}
        tabindex={ui.leftTab === tab.id ? 0 : -1}
        onclick={() => (ui.leftTab = tab.id)}
        onkeydown={(e) => onTabKey(e, i)}
      >
        {tab.label}
      </button>
    {/each}
  </div>

  <div class="body" role="tabpanel" aria-labelledby="left-tab-{ui.leftTab}">
    {#if ui.leftTab === 'files'}
      <FilesPanel />
    {:else if ui.leftTab === 'search'}
      <SearchPanel />
    {:else}
      <TagsPanel />
    {/if}
  </div>
</aside>

<style>
  .left {
    width: var(--sidebar-w);
    flex: none;
    display: flex;
    flex-direction: column;
    min-height: 0;
    border-right: 1px solid var(--border);
    background: var(--bg-sidebar);
  }

  .tablist {
    display: flex;
    gap: 2px;
    padding: 6px 6px 0;
    border-bottom: 1px solid var(--border);
    flex: none;
  }

  .tab {
    flex: 1;
    height: 28px;
    border: 0;
    border-bottom: 2px solid transparent;
    border-radius: 0;
    background: transparent;
    color: var(--text-muted);
    font-weight: 600;
  }

  .tab:hover {
    color: var(--text);
  }

  .tab[aria-selected='true'] {
    color: var(--text);
    border-bottom-color: var(--accent);
  }

  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    padding-top: 6px;
  }
</style>
