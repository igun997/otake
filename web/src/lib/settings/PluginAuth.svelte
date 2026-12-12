<script lang="ts">
  import { workspacePlugins, type WorkspacePlugin } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { errorMessage } from '../util';
  import CopyBlock from './CopyBlock.svelte';

  // The sign-in of a plugin with an OAuth client. `onchange` reads the plugins again.
  let { plugin, onchange }: { plugin: WorkspacePlugin; onchange: () => void } = $props();

  const auth = $derived(plugin.auth);
  let busy = $state(false);
  let error = $state('');

  /** Opens the provider's page in a new tab. The tab is opened at once, so the browser allows it. */
  async function signIn(): Promise<void> {
    busy = true;
    error = '';
    const tab = window.open('about:blank', '_blank');
    try {
      const { url } = await workspacePlugins.signIn(plugin.id);
      if (tab) {
        tab.opener = null;
        tab.location.href = url;
      } else {
        error = 'The browser blocked the new tab. Allow pop-ups for this address and try again.';
      }
    } catch (err) {
      tab?.close();
      error = errorMessage(err);
    } finally {
      busy = false;
    }
  }

  async function signOut(): Promise<void> {
    const yes = await prompts.confirm({
      title: `Sign out of ${plugin.name}?`,
      message: 'The sign-in is taken back at the provider and forgotten. Files stay where they are.',
      okLabel: 'Sign out',
      danger: true,
    });
    if (!yes) return;
    busy = true;
    error = '';
    try {
      await workspacePlugins.signOut(plugin.id);
      onchange();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      busy = false;
    }
  }
</script>

{#if auth}
  <div class="stack">
    <h4 class="sub-title">Account</h4>

    {#if !auth.ready}
      <p class="notice notice-warn" role="note">
        Fill in the OAuth client ID and secret in the settings of {plugin.name} under Plugin marketplace, then sign in.
        Register this redirect address with the provider:
      </p>
      <CopyBlock label="Redirect address" text={auth.redirect_uri} />
    {:else if auth.account}
      <p>
        {auth.account.name ? `Signed in as ${auth.account.name}` : 'Signed in'}
      </p>
      <div class="actions">
        <button type="button" class="btn" disabled={busy} aria-busy={busy} onclick={() => void signOut()}>Sign out</button>
      </div>
    {:else}
      <p class="muted">Not signed in.</p>
      <div class="actions">
        <button type="button" class="btn btn-primary" disabled={busy} aria-busy={busy} onclick={() => void signIn()}>
          Sign in
        </button>
      </div>
    {/if}

    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}
  </div>
{/if}

<style>
  .sub-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
</style>
