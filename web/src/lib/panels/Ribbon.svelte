<script lang="ts">
  import { CalendarDays, Command, FolderOpen, Network, PanelLeft, Search, Settings } from '@lucide/svelte';
  import { openDaily, openGraph, switchVault } from '../actions';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
</script>

<nav class="ribbon" aria-label="Main">
  <button
    class="icon-btn"
    aria-label="Toggle left sidebar"
    aria-pressed={ui.leftOpen}
    title="Toggle left sidebar"
    onclick={() => ui.toggleLeft()}
  >
    <PanelLeft size={18} aria-hidden="true" />
  </button>
  <button class="icon-btn" aria-label="Quick switcher" title="Quick switcher (Ctrl+O)" onclick={() => ui.openDialog('quick')}>
    <Search size={18} aria-hidden="true" />
  </button>
  <button class="icon-btn" aria-label="Graph view" title="Graph view" onclick={openGraph}>
    <Network size={18} aria-hidden="true" />
  </button>
  <button class="icon-btn" aria-label="Open today's daily note" title="Daily note" onclick={openDaily}>
    <CalendarDays size={18} aria-hidden="true" />
  </button>
  <button class="icon-btn" aria-label="Command palette" title="Command palette (Ctrl+P)" onclick={() => ui.openDialog('palette')}>
    <Command size={18} aria-hidden="true" />
  </button>

  <div class="spacer"></div>

  {#if session.app && !session.app.vault_locked}
    <button class="icon-btn" aria-label="Switch vault" title="Switch vault" onclick={switchVault}>
      <FolderOpen size={18} aria-hidden="true" />
    </button>
  {/if}
  <button class="icon-btn" aria-label="Settings" title="Settings" onclick={() => ui.openDialog('settings')}>
    <Settings size={18} aria-hidden="true" />
  </button>
</nav>

<style>
  .ribbon {
    width: var(--ribbon-w);
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 8px 0;
    background: var(--bg-ribbon);
    border-right: 1px solid var(--border);
  }

  .ribbon .icon-btn {
    width: 32px;
    height: 32px;
  }

  .spacer {
    flex: 1;
  }
</style>
