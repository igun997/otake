<script lang="ts">
  import { onMount } from 'svelte';
  import { plugins, type InstalledPlugin, type ListedPlugin, type PluginOffer } from '../api';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../util';
  import InstalledPluginCard from './InstalledPluginCard.svelte';
  import PluginOfferDialog from './PluginOfferDialog.svelte';

  // owner/name, as GitHub writes a repository.
  const REPOSITORY = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;

  let otake = $state('');
  let installed = $state<InstalledPlugin[]>([]);
  let listed = $state<ListedPlugin[]>([]);
  let loadError = $state('');

  // The repository being looked up, and why the lookup failed.
  let looking = $state('');
  let lookupError = $state('');
  // The repository typed by hand. Its problem is shown once the field has been left, not while typing.
  let typed = $state('');
  let typedLeft = $state(false);

  // The offer on screen: the dialog shows what it asks, and Install sends back exactly its approval.
  let offer = $state<PluginOffer | null>(null);
  let installing = $state(false);
  let installError = $state('');

  const typedValid = $derived(REPOSITORY.test(typed.trim()));
  const unlisted = $derived(listed.filter((item) => !installed.some((p) => p.record.repository === item.repository)));

  onMount(() => {
    void load();
  });

  async function load(): Promise<void> {
    try {
      const page = await plugins.list();
      otake = page.otake;
      installed = page.installed;
      listed = page.listed;
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    }
  }

  /** Puts a plugin's new state in the list; null takes it out. */
  function changed(id: string, next: InstalledPlugin | null): void {
    installed =
      next === null
        ? installed.filter((p) => p.manifest.id !== id)
        : installed.map((p) => (p.manifest.id === id ? next : p));
  }

  /** Opens the offer of a repository: nothing is installed before the dialog's Install. */
  async function lookUp(repository: string): Promise<void> {
    if (looking !== '') return;
    looking = repository;
    lookupError = '';
    try {
      offer = await plugins.offer(repository);
      installError = '';
    } catch (err) {
      lookupError = errorMessage(err);
    } finally {
      looking = '';
    }
  }

  function lookUpTyped(event: SubmitEvent): void {
    event.preventDefault();
    typedLeft = true;
    if (typedValid) void lookUp(typed.trim());
  }

  async function install(current: PluginOffer): Promise<void> {
    if (installing) return;
    installing = true;
    installError = '';
    try {
      const added = await plugins.install(current.manifest.repository, current.approval);
      installed = [...installed, added];
      offer = null;
      toasts.show(`${added.manifest.name} is installed.`, 'ok');
    } catch (err) {
      installError = errorMessage(err);
    } finally {
      installing = false;
    }
  }

  function closeOffer(): void {
    offer = null;
    installError = '';
  }
</script>

<div class="stack">
  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {/if}

  <p class="field-hint">
    Plugins add connections and tools to the workspaces of this Otake, which runs version {otake || '…'}. A plugin is
    installed here once, and then switched on in each workspace.
  </p>

  <h4 class="sub-title">Installed</h4>
  {#each installed as plugin (plugin.manifest.id)}
    <InstalledPluginCard {plugin} onchange={(next) => changed(plugin.manifest.id, next)} />
  {:else}
    <p class="muted">No plugins are installed.</p>
  {/each}

  <h4 class="sub-title">Add a plugin</h4>
  <p class="field-hint">
    Each plugin shows what it asks for before it is installed. Reviewed plugins are on the list Otake keeps.
  </p>
  {#if lookupError}
    <p class="notice notice-error" role="alert">{lookupError}</p>
  {/if}

  {#if unlisted.length > 0}
    <ul class="rows" aria-label="Reviewed plugins">
      {#each unlisted as item (item.id)}
        <li>
          <span class="listed">
            <span class="listed-name">{item.name}</span>
            <span class="listed-desc">{item.description}</span>
          </span>
          <button
            type="button"
            class="btn btn-sm"
            disabled={looking !== ''}
            aria-busy={looking === item.repository}
            onclick={() => void lookUp(item.repository)}
          >
            Install {item.name}
          </button>
        </li>
      {/each}
    </ul>
  {:else if listed.length > 0}
    <p class="muted">All reviewed plugins are installed.</p>
  {:else}
    <p class="muted">No reviewed plugins are listed.</p>
  {/if}

  <form class="stack" novalidate onsubmit={lookUpTyped}>
    <label class="field">
      <span>Another public repository</span>
      <input
        class="input"
        bind:value={typed}
        placeholder="owner/name"
        autocomplete="off"
        spellcheck="false"
        autocapitalize="off"
        aria-invalid={typedLeft && typed.trim() !== '' && !typedValid ? 'true' : undefined}
        aria-describedby="repo-hint"
        onblur={() => (typedLeft = true)}
      />
    </label>
    <p id="repo-hint" class="field-hint">
      {#if typedLeft && typed.trim() !== '' && !typedValid}
        Write it as owner/name, for example the name of a GitHub repository without the address.
      {:else}
        The GitHub repository of the plugin, as owner/name.
      {/if}
    </p>
    <div>
      <button type="submit" class="btn" disabled={!typedValid || looking !== ''} aria-busy={looking !== ''}>
        Look up
      </button>
    </div>
  </form>
</div>

<PluginOfferDialog
  {offer}
  busy={installing}
  error={installError}
  oninstall={(current) => void install(current)}
  onclose={closeOffer}
/>

<style>
  .sub-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .listed {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .listed-name {
    font-size: 14px;
    font-weight: 500;
  }

  .listed-desc {
    font-size: 12px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }
</style>
