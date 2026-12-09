<script lang="ts">
  import { X } from '@lucide/svelte';
  import { docs } from '../stores/docs.svelte';
  import { tabs, type Tab } from '../stores/tabs.svelte';
  import { ui } from '../stores/ui.svelte';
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
    void tabs.items.length;
    bar?.querySelector<HTMLElement>('.tab.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  });

  // A vertical mouse-wheel turn scrolls the bar sideways.
  function onWheel(event: WheelEvent): void {
    if (!bar || Math.abs(event.deltaY) <= Math.abs(event.deltaX)) return;
    bar.scrollLeft += event.deltaY;
  }
</script>

<!-- One tab needs no strip: the strip appears with the second tab. -->
{#if tabs.items.length > 1}
  <div class="tabbar" role="tablist" aria-label="Open tabs" bind:this={bar} onwheel={onWheel}>
    {#each tabs.items as tab (tab.key)}
      {@const text = label(tab)}
      {@const selected = tab.key === tabs.activeKey && ui.place === 'view'}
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
        <button class="tab-close" aria-label="Close {text}" onclick={() => tabs.close(tab.key)}>
          <X size={12} aria-hidden="true" />
        </button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .tabbar {
    display: flex;
    align-items: flex-end;
    gap: 2px;
    height: 36px;
    min-width: 0;
    padding: 6px 8px 0;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: thin;
    background: var(--bg-page);
    flex: none;
  }

  .tab {
    position: relative;
    display: flex;
    align-items: center;
    flex: 0 1 200px;
    min-width: 120px;
    max-width: 200px;
    height: 30px;
    border-radius: 8px 8px 0 0;
    color: var(--text-muted);
  }

  .tab:hover {
    background: var(--bg-hover);
  }

  .tab.active {
    background: var(--bg);
    color: var(--text);
  }

  .tab-main {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    min-width: 0;
    height: 100%;
    padding: 0 4px 0 10px;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    font-size: 14px;
  }

  .tab-label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dirty {
    width: 6px;
    height: 6px;
    flex: none;
    border-radius: 50%;
    background: var(--accent);
  }

  .tab-close {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 20px;
    height: 20px;
    margin-right: 4px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--icon);
    flex: none;
    opacity: 0;
  }

  .tab-close:hover {
    background: var(--bg-active);
    color: var(--text);
  }

  .tab:hover .tab-close,
  .tab:focus-within .tab-close {
    opacity: 1;
  }

  /* Without a pointer that hovers the close button is always there. */
  @media (hover: none) {
    .tab-close {
      opacity: 1;
    }
  }

  /* A finger: taller tabs, and a close button it can hit. */
  @media (pointer: coarse) {
    .tabbar {
      height: 44px;
      padding-top: 4px;
      scrollbar-width: none;
    }

    .tab {
      height: 40px;
    }

    .tab-close {
      position: relative;
      width: 28px;
      height: 28px;
    }

    .tab-close::after {
      content: '';
      position: absolute;
      inset: -6px -4px;
    }
  }
</style>
