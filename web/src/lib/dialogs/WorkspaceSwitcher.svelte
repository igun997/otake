<script lang="ts">
  import { tick } from 'svelte';
  import { Check, CloudDownload, FolderOpen, Plus, Trash2 } from '@lucide/svelte';
  import { closeWorkspace, forgetWorkspace } from '../actions';
  import type { WorkspaceInfo } from '../api';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';

  let { open, onclose }: { open: boolean; onclose: () => void } = $props();

  const WIDTH = 300;
  const GAP = 8;

  let pop = $state<HTMLDivElement>();
  let top = $state(GAP);
  let left = $state(GAP);
  // The element that had focus when the popover opened: it gets focus back when it closes.
  let returnTo: HTMLElement | null = null;

  // Opens under the control that asked for it (the sidebar's switcher, or the ribbon button).
  function place(): void {
    const anchor = returnTo?.getBoundingClientRect();
    const x = anchor ? anchor.left : GAP;
    const y = anchor ? anchor.bottom + 4 : 44;
    left = Math.max(GAP, Math.min(x, window.innerWidth - WIDTH - GAP));
    top = Math.max(GAP, Math.min(y, window.innerHeight - 120));
  }

  $effect(() => {
    const el = pop;
    if (!el) return;
    if (open && !el.matches(':popover-open')) {
      returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      place();
      el.showPopover();
      void tick().then(() => el.querySelector<HTMLButtonElement>('.pick:not(:disabled)')?.focus());
    } else if (!open && el.matches(':popover-open')) {
      el.hidePopover();
    }
  });

  // Light dismiss and Escape close the popover natively; the toggle event tells the store.
  function onToggle(event: Event): void {
    if ((event as ToggleEvent).newState !== 'closed') return;
    if (open) onclose();
    if (returnTo?.isConnected) returnTo.focus();
    returnTo = null;
  }

  function choose(info: WorkspaceInfo): void {
    onclose();
    void session.switchTo(info.id);
  }

  /** The folder name and the path above it, so the name stays visible when the path is cut short. */
  function split(path: string): { dir: string; leaf: string } {
    const cut = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
    return { dir: path.slice(0, cut + 1), leaf: path.slice(cut + 1) || path };
  }
</script>

<div
  bind:this={pop}
  class="switcher"
  popover="auto"
  role="dialog"
  aria-label="Workspaces"
  style:top="{top}px"
  style:left="{left}px"
  style:width="{WIDTH}px"
  ontoggle={onToggle}
>
  <ul class="list" aria-label="Registered workspaces">
    {#each session.app?.workspaces ?? [] as info (info.id)}
      {@const current = info.id === session.workspaceId}
      {@const path = split(info.path)}
      <li class="row">
        <button
          type="button"
          class="pick"
          disabled={current || !info.exists}
          aria-current={current ? 'true' : undefined}
          onclick={() => choose(info)}
        >
          <span class="tile" aria-hidden="true">{info.name.slice(0, 1).toUpperCase()}</span>
          <span class="text">
            <span class="name-line">
              <span class="name">{info.name}</span>
              {#if info.remote}<span class="chip chip-ok" title="Linked to {info.remote.name}">Linked</span>{/if}
              {#if !info.exists}<span class="chip chip-warn">Missing</span>{/if}
            </span>
            <span class="path" title={info.path}>
              <span class="dir">{path.dir}</span><span class="leaf">{path.leaf}</span>
            </span>
          </span>
          {#if current}<Check class="check" size={16} aria-hidden="true" />{/if}
        </button>
        <div class="row-actions">
          {#if info.open && !current}
            <button type="button" class="btn btn-sm btn-ghost" onclick={() => void closeWorkspace(info.id)}>Close</button>
          {/if}
          {#if session.admin}
            <button
              type="button"
              class="icon-btn"
              aria-label="Forget {info.name}"
              title="Forget (the files stay)"
              onclick={() => void forgetWorkspace(info)}
            >
              <Trash2 size={15} aria-hidden="true" />
            </button>
          {/if}
        </div>
      </li>
    {:else}
      <li class="empty">No workspaces yet.</li>
    {/each}
  </ul>

  {#if session.canManage}
    <div class="sep" role="separator"></div>

    <button type="button" class="action" onclick={() => ui.openDialog('new-workspace')}>
      <Plus size={16} aria-hidden="true" /> New workspace
    </button>
    {#if session.mode === 'desktop'}
      <button type="button" class="action" onclick={() => ui.openDialog('open-folder')}>
        <FolderOpen size={16} aria-hidden="true" /> Open folder…
      </button>
      <button type="button" class="action" onclick={() => ui.openDialog('clone')}>
        <CloudDownload size={16} aria-hidden="true" /> Clone from a server…
      </button>
    {/if}
  {/if}
</div>

<style>
  .switcher {
    inset: auto;
    margin: 0;
    max-height: calc(100dvh - 56px);
  }

  .switcher:popover-open {
    display: flex;
    flex-direction: column;
    padding: 4px;
    border: 0;
    border-radius: var(--radius-lg);
    background: var(--bg-elev);
    color: var(--text);
    box-shadow: var(--shadow);
    overflow: auto;
  }

  .list {
    display: flex;
    flex-direction: column;
    gap: 1px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .row {
    position: relative;
    display: flex;
    align-items: center;
    border-radius: var(--radius);
  }

  .row:hover,
  .row:focus-within {
    background: var(--bg-hover);
  }

  .row:has(.pick[aria-current='true']) {
    background: var(--bg-active);
  }

  .pick {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
    padding: 6px 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    text-align: left;
  }

  .pick:disabled {
    cursor: default;
  }

  .pick[aria-current='true'] {
    opacity: 1;
  }

  .tile {
    display: inline-grid;
    flex: none;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: var(--radius-sm);
    background: var(--bg-tag);
    font-size: 12px;
    font-weight: 600;
    color: var(--text);
  }

  .text {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .name-line {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .name {
    overflow: hidden;
    font-size: 14px;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .path {
    display: flex;
    min-width: 0;
    font-size: 12px;
    color: var(--text-muted);
    white-space: nowrap;
  }

  .dir {
    flex: 0 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .leaf {
    flex: none;
  }

  .pick :global(.check) {
    flex: none;
    color: var(--text);
  }

  .row-actions {
    display: flex;
    align-items: center;
    gap: 2px;
    flex: none;
    padding-right: 4px;
    opacity: 0;
    transition: opacity var(--transition);
  }

  .row:hover .row-actions,
  .row:focus-within .row-actions {
    opacity: 1;
  }

  .empty {
    padding: 8px;
    font-size: 12px;
    color: var(--text-muted);
  }

  .sep {
    height: 1px;
    margin: 4px 4px;
    background: var(--border);
  }

  .action {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--radius);
    background: transparent;
    color: var(--text);
    font-size: 14px;
    text-align: left;
    white-space: nowrap;
  }

  .action :global(svg) {
    flex: none;
    color: var(--icon);
  }

  .action:hover {
    background: var(--bg-hover);
  }

  /* A screen without hover (a phone, a tablet): the row's actions are not hidden until a pointer
     reaches them, and each target is a finger high. */
  @media (hover: none) {
    .row-actions {
      opacity: 1;
    }
  }

  @media (pointer: coarse) {
    .pick {
      min-height: var(--target-size);
    }

    .row-actions .btn-sm,
    .action {
      height: var(--target-size);
    }
  }

  @media (max-width: 767px) {
    .switcher {
      max-width: calc(100dvw - 16px);
    }
  }
</style>
