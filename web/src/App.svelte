<script lang="ts">
  import { onMount } from 'svelte';
  import Login from './lib/views/Login.svelte';
  import Consent from './lib/views/Consent.svelte';
  import Invite from './lib/views/Invite.svelte';
  import Reset from './lib/views/Reset.svelte';
  import WorkspacePicker from './lib/views/WorkspacePicker.svelte';
  import Setup from './lib/views/Setup.svelte';
  import Shell from './lib/views/Shell.svelte';
  import WorkspaceDialogs from './lib/dialogs/WorkspaceDialogs.svelte';
  import Logo from './lib/ui/Logo.svelte';
  import MenuHost from './lib/ui/MenuHost.svelte';
  import Toasts from './lib/ui/Toasts.svelte';
  import UploadTray from './lib/ui/UploadTray.svelte';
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
{:else if session.phase === 'invite' && session.route}
  <Invite code={session.route.code} />
{:else if session.phase === 'reset' && session.route}
  <Reset code={session.route.code} />
{:else if session.phase === 'consent'}
  <Consent />
{:else if session.phase === 'picker'}
  <WorkspacePicker />
{:else if session.phase === 'setup' && session.settings}
  {#key session.workspaceId}
    <Setup settings={session.settings} />
  {/key}
{:else if session.phase === 'workspace'}
  <Shell />
{:else}
  <div class="splash">
    <span class="mark"><Logo size={40} /></span>
    <h1>Otake could not start.</h1>
    {#if session.error}
      <p class="muted" role="alert">{session.error}</p>
    {/if}
    <div class="splash-actions">
      <button class="btn" onclick={() => void session.boot()}>Try again</button>
      {#if session.app}
        <button class="btn" onclick={() => void session.showPicker()}>Show workspaces</button>
      {/if}
    </div>
  </div>
{/if}

<WorkspaceDialogs />
<Toasts />
<UploadTray />
<MenuHost />
<PromptHost />

<style>
  .splash {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    /* With a long message in a short window, the top stays reachable: "safe" falls back to the start. */
    justify-content: safe center;
    gap: 10px;
    padding: max(24px, env(safe-area-inset-top)) max(24px, env(safe-area-inset-right))
      max(24px, env(safe-area-inset-bottom)) max(24px, env(safe-area-inset-left));
    text-align: center;
  }

  .mark {
    display: flex;
    color: var(--icon);
  }

  h1 {
    margin: 8px 0 0;
    font-size: 22px;
    font-weight: 600;
    line-height: 1.3;
  }

  .splash p {
    max-width: 480px;
    margin: 0;
    font-size: 14px;
    overflow-wrap: anywhere;
  }

  .splash-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 8px;
    margin-top: 12px;
  }

  .splash .btn {
    height: 36px;
    padding: 0 14px;
  }

  /* A touch screen: the buttons are as tall as a fingertip needs. */
  @media (pointer: coarse) {
    .splash .btn {
      height: var(--target-size);
    }
  }
</style>
