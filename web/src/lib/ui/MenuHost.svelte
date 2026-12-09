<script lang="ts">
  import { menu } from '../stores/menu.svelte';

  let pop = $state<HTMLDivElement>();
  let left = $state(0);
  let top = $state(0);

  function items(): HTMLButtonElement[] {
    return [...(pop?.querySelectorAll<HTMLButtonElement>('button[role="menuitem"]:not(:disabled)') ?? [])];
  }

  // Shows the popover at the request point, keeping it inside the viewport.
  $effect(() => {
    const el = pop;
    const req = menu.request;
    if (!el) return;
    if (!req) {
      if (el.matches(':popover-open')) el.hidePopover();
      return;
    }
    left = req.x;
    top = req.y;
    el.showPopover();
    const r = el.getBoundingClientRect();
    left = Math.max(8, Math.min(req.x, window.innerWidth - r.width - 8));
    top = Math.max(8, Math.min(req.y, window.innerHeight - r.height - 8));
    items()[0]?.focus();
  });

  // Light dismiss and Escape close the popover natively; reflect that and return focus.
  $effect(() => {
    const el = pop;
    if (!el) return;
    const onToggle = (event: Event): void => {
      if ((event as ToggleEvent).newState !== 'closed') return;
      const back = menu.request?.returnFocus ?? null;
      menu.close();
      back?.focus();
    };
    el.addEventListener('toggle', onToggle);
    return () => el.removeEventListener('toggle', onToggle);
  });

  function onKeydown(event: KeyboardEvent): void {
    const list = items();
    const index = list.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      list[(index + 1) % list.length]?.focus();
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      list[(index - 1 + list.length) % list.length]?.focus();
    } else if (event.key === 'Home') {
      event.preventDefault();
      list[0]?.focus();
    } else if (event.key === 'End') {
      event.preventDefault();
      list[list.length - 1]?.focus();
    } else if (event.key === 'Tab') {
      event.preventDefault();
      pop?.hidePopover();
    }
  }

  // Close and hand focus back BEFORE the action runs: an action that moves
  // focus (inline rename) must not have it taken away by the closing menu.
  function activate(run: () => void): void {
    const back = menu.request?.returnFocus ?? null;
    menu.close();
    back?.focus();
    run();
  }
</script>

<div
  bind:this={pop}
  popover="auto"
  class="menu"
  role="menu"
  tabindex="-1"
  aria-label="Context menu"
  style:left="{left}px"
  style:top="{top}px"
  onkeydown={onKeydown}
>
  {#if menu.request}
    {#each menu.request.items as entry, i (i)}
      {#if entry === 'separator'}
        <div class="menu-sep" role="separator"></div>
      {:else}
        <button
          type="button"
          role="menuitem"
          class="menu-item"
          class:danger={entry.danger}
          disabled={entry.disabled}
          onclick={() => activate(entry.run)}
        >
          {entry.label}
        </button>
      {/if}
    {/each}
  {/if}
</div>

<style>
  .menu {
    position: fixed;
    inset: auto;
    margin: 0;
    min-width: 220px;
    max-width: calc(100dvw - 16px);
    max-height: calc(100dvh - 16px);
    overflow-y: auto;
    padding: 4px;
    border: 0;
    border-radius: var(--radius-lg);
    background: var(--bg-elev);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  .menu-item {
    display: flex;
    align-items: center;
    width: 100%;
    height: 28px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: inherit;
    font-size: 14px;
    text-align: left;
    white-space: nowrap;
  }

  .menu-item:hover:not(:disabled),
  .menu-item:focus-visible {
    background: var(--bg-hover);
    box-shadow: none;
    outline: none;
  }

  .menu-item:active:not(:disabled) {
    background: var(--bg-active);
  }

  .menu-item.danger:hover:not(:disabled),
  .menu-item.danger:focus-visible {
    color: var(--danger);
  }

  .menu-item:disabled {
    opacity: 0.45;
  }

  .menu-sep {
    height: 1px;
    margin: 4px 0;
    background: var(--border);
  }

  /* A touch screen: each row is a finger's height. A mouse keeps the 28 px row. */
  @media (pointer: coarse) {
    .menu-item {
      height: var(--target-size);
    }
  }
</style>
