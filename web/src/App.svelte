<script lang="ts">
  import { onMount } from 'svelte';
  import Login from './lib/views/Login.svelte';
  import VaultPicker from './lib/views/VaultPicker.svelte';
  import Setup from './lib/views/Setup.svelte';
  import Workspace from './lib/views/Workspace.svelte';
  import MenuHost from './lib/ui/MenuHost.svelte';
  import Toasts from './lib/ui/Toasts.svelte';
  import PromptHost from './lib/dialogs/PromptHost.svelte';
  import { session } from './lib/stores/session.svelte';
  import { dismissSplash } from './lib/splash';

  onMount(() => {
    void session.boot();
  });

  // index.html shows the splash until the first screen is known.
  $effect(() => {
    if (session.phase !== 'loading') void dismissSplash();
  });

  // Files dropped outside an upload target must not make the browser navigate to them.
  function blockFileNavigation(event: DragEvent): void {
    if (event.dataTransfer?.types.includes('Files')) event.preventDefault();
  }
</script>

<svelte:window ondragover={blockFileNavigation} ondrop={blockFileNavigation} />

{#if session.phase === 'loading'}
  <!-- The splash of index.html covers the page. -->
{:else if session.phase === 'login'}
  <Login />
{:else if session.phase === 'picker' && session.app?.vault_locked}
  <div class="splash">
    <p>No vault is open on this server.</p>
    <button class="btn" onclick={() => void session.boot()}>Try again</button>
  </div>
{:else if session.phase === 'picker'}
  <VaultPicker />
{:else if session.phase === 'setup' && session.settings}
  <Setup settings={session.settings} />
{:else if session.phase === 'workspace'}
  <Workspace />
{:else}
  <div class="splash">
    <p class="danger-text" role="alert">{session.error || 'Otake could not start.'}</p>
    <button class="btn" onclick={() => void session.boot()}>Try again</button>
  </div>
{/if}

<Toasts />
<MenuHost />
<PromptHost />

<style>
  .splash {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    color: var(--text-muted);
  }
</style>
