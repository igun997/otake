<script lang="ts">
  import { X } from '@lucide/svelte';
  import { docs } from '../stores/docs.svelte';
  import { tabs, type Tab } from '../stores/tabs.svelte';
  import { basename, noteTitle } from '../util';

  function label(tab: Tab): string {
    if (tab.kind === 'graph') return 'Graph view';
    return tab.kind === 'note' ? noteTitle(tab.path) : basename(tab.path);
  }

  function isDirty(tab: Tab): boolean {
    return tab.kind === 'note' && (docs.get(tab.path)?.dirty ?? false);
  }

  let bar = $state<HTMLDivElement>();

  // Keeps the active tab in view when it changes (opened, or picked elsewhere).
  $effect(() => {
    void tabs.activeKey;
    bar?.querySelector<HTMLElement>('.tab.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  });

  // A vertical mouse-wheel turn scrolls the bar sideways.
  function onWheel(event: WheelEvent): void {
    if (!bar || Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
    bar.scrollLeft += event.deltaY;
  }
</script>

<div class="tabbar" role="tablist" aria-label="Open tabs" bind:this={bar} onwheel={onWheel}>
  {#each tabs.items as tab (tab.key)}
    {@const text = label(tab)}
    {@const selected = tab.key === tabs.activeKey}
    <div
      class="tab"
      class:active={selected}
      onauxclick={(event) => {
        if (event.button !== 1) return;
        event.preventDefault();
        tabs.close(tab.key);
      }}
    >
      <button
        role="tab"
        aria-selected={selected}
        class="tab-main"
        title={tab.kind === 'graph' ? 'Graph view' : tab.path}
        onclick={() => tabs.activate(tab.key)}
      >
        <span class="tab-label">{text}</span>
        {#if isDirty(tab)}
          <span class="dirty" role="img" aria-label="Unsaved changes"></span>
        {/if}
      </button>
      <button class="icon-btn tab-close" aria-label="Close {text}" onclick={() => tabs.close(tab.key)}>
        <X size={12} aria-hidden="true" />
      </button>
    </div>
  {/each}
</div>

<style>
  .tabbar {
    display: flex;
    align-items: stretch;
    height: var(--tab-h);
    min-width: 0;
    overflow-x: auto;
    scrollbar-width: thin;
    overflow-y: hidden;
    border-bottom: 1px solid var(--border);
    background: var(--bg-sidebar);
    flex: none;
  }

  .tab {
    display: flex;
    align-items: center;
    flex: 0 1 220px;
    min-width: 120px;
    max-width: 220px;
    border-right: 1px solid var(--border);
    color: var(--text-muted);
  }

  .tab:hover {
    background: var(--bg-hover);
  }

  .tab.active {
    background: var(--bg);
    color: var(--text);
    box-shadow: inset 0 -2px 0 var(--accent);
  }

  .tab-main {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    height: 100%;
    padding: 0 6px 0 12px;
    border: 0;
    background: transparent;
    color: inherit;
  }

  .tab-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dirty {
    width: 7px;
    height: 7px;
    flex: none;
    border-radius: 50%;
    background: var(--accent);
  }

  .tab-close {
    width: 20px;
    height: 20px;
    margin-right: 4px;
    flex: none;
    opacity: 0.6;
  }

  .tab:hover .tab-close,
  .tab.active .tab-close {
    opacity: 1;
  }
</style>
