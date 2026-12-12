<script lang="ts">
  import { onMount } from 'svelte';
  import { Check, Search } from '@lucide/svelte';
  import { plugins, type InstalledPlugin, type ListedPlugin, type Marketplace, type PluginOffer } from '../api';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../util';
  import InstalledPluginCard from './InstalledPluginCard.svelte';
  import MarketplacesPanel from './MarketplacesPanel.svelte';
  import PluginIcon from './PluginIcon.svelte';
  import PluginListingDialog from './PluginListingDialog.svelte';
  import PluginOfferDialog from './PluginOfferDialog.svelte';

  // owner/name, as GitHub writes a repository.
  const REPOSITORY = /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/;

  /** A plugin with the marketplace that lists it. */
  type Entry = { plugin: ListedPlugin; market: Marketplace };

  let tab = $state<'browse' | 'installed'>('browse');
  // Whether a person chose the tab: what is loaded later does not move them off it.
  let chose = false;
  let loaded = $state(false);
  let installed = $state<InstalledPlugin[]>([]);
  let markets = $state<Marketplace[]>([]);
  let loadError = $state('');
  let refreshing = $state(false);

  let query = $state('');
  // The listing opened in full.
  let detail = $state<Entry | null>(null);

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

  // Every listed plugin once: the marketplace that comes first (Otake's own) names it.
  const entries = $derived.by(() => {
    const seen = new Set<string>();
    const all: Entry[] = [];
    for (const market of markets) {
      for (const plugin of market.plugins) {
        const key = plugin.repository.toLowerCase();
        if (seen.has(key)) continue;
        seen.add(key);
        all.push({ plugin, market });
      }
    }
    return all;
  });

  const words = $derived(query.toLowerCase().split(/\s+/).filter(Boolean));
  const found = $derived(
    entries.filter(({ plugin }) => {
      const text = [plugin.name, plugin.description, plugin.author, plugin.id, ...plugin.categories]
        .join(' ')
        .toLowerCase();
      return words.every((word) => text.includes(word));
    }),
  );
  const unreadable = $derived(markets.filter((market) => market.error !== null));

  onMount(() => {
    void load(false).then(() => {
      // Someone with plugins comes here to look after them; someone without, to find one.
      if (installed.length > 0 && !chose) tab = 'installed';
    });
  });

  async function load(fresh: boolean): Promise<void> {
    try {
      const page = await plugins.list(fresh);
      installed = page.installed;
      markets = page.marketplaces ?? [];
      loadError = '';
    } catch (err) {
      loadError = errorMessage(err);
    } finally {
      loaded = true;
    }
  }

  async function refresh(): Promise<void> {
    if (refreshing) return;
    refreshing = true;
    await load(true);
    refreshing = false;
  }

  function choose(next: 'browse' | 'installed'): void {
    chose = true;
    tab = next;
  }

  function isInstalled(repository: string): boolean {
    const wanted = repository.toLowerCase();
    return installed.some((p) => p.record.repository.toLowerCase() === wanted);
  }

  /** The listing of an installed plugin: for its icon, and the name of where it came from. */
  function entryOf(plugin: InstalledPlugin): Entry | undefined {
    const wanted = plugin.record.repository.toLowerCase();
    return entries.find((entry) => entry.plugin.repository.toLowerCase() === wanted);
  }

  function marketOf(id: string | null | undefined): Marketplace | null {
    return markets.find((market) => market.id === id) ?? null;
  }

  /** Puts a plugin's new state in the list; null takes it out. */
  function changed(id: string, next: InstalledPlugin | null): void {
    installed =
      next === null
        ? installed.filter((p) => p.manifest.id !== id)
        : installed.map((p) => (p.manifest.id === id ? next : p));
  }

  /** Opens the offer of a repository: nothing is installed before the dialog's Install. */
  async function lookUp(repository: string, marketplace: string | null): Promise<void> {
    if (looking !== '') return;
    looking = repository;
    lookupError = '';
    try {
      offer = await plugins.offer(repository, marketplace);
      installError = '';
    } catch (err) {
      lookupError = errorMessage(err);
      // The reason is on the page under the dialog: bring it into view.
      detail = null;
    } finally {
      looking = '';
    }
  }

  function lookUpTyped(event: SubmitEvent): void {
    event.preventDefault();
    typedLeft = true;
    if (typedValid) void lookUp(typed.trim(), null);
  }

  async function install(current: PluginOffer): Promise<void> {
    if (installing) return;
    installing = true;
    installError = '';
    try {
      const added = await plugins.install(current.manifest.repository, current.approval, current.marketplace);
      installed = [...installed, added];
      offer = null;
      detail = null;
      typed = '';
      typedLeft = false;
      tab = 'installed';
      toasts.show(`${added.manifest.name} is installed. Switch it on in a workspace under Plugins.`, 'ok');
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
  <p class="field-hint">
    Plugins add connections and tools to Otake, such as keeping a folder in step with a cloud drive. A plugin is
    installed here once, and then switched on in each workspace under Plugins.
  </p>

  <div class="segmented tabs" role="radiogroup" aria-label="Plugins to show">
    <label class="segment">
      <input type="radio" name="plugin-tab" checked={tab === 'browse'} onchange={() => choose('browse')} />
      <span>Browse</span>
    </label>
    <label class="segment">
      <input type="radio" name="plugin-tab" checked={tab === 'installed'} onchange={() => choose('installed')} />
      <span>Installed{installed.length > 0 ? ` (${installed.length})` : ''}</span>
    </label>
  </div>

  {#if loadError}
    <p class="notice notice-error" role="alert">{loadError}</p>
  {/if}

  {#if tab === 'browse'}
    <div class="tools">
      <search class="find">
        <Search size={16} aria-hidden="true" />
        <input
          class="input"
          type="search"
          bind:value={query}
          placeholder="Search plugins"
          aria-label="Search plugins"
          autocomplete="off"
        />
      </search>
      <button type="button" class="btn" disabled={refreshing} aria-busy={refreshing} onclick={() => void refresh()}>
        {#if refreshing}<span class="spinner"></span>{/if} Check for new plugins
      </button>
    </div>

    {#if lookupError}
      <p class="notice notice-error" role="alert">{lookupError}</p>
    {/if}
    {#each unreadable as market (market.id)}
      <p class="notice notice-warn" role="status">
        {market.name} could not be read just now, so its list may be out of date. {market.error}
      </p>
    {/each}

    {#if !loaded}
      <p class="muted" role="status">Reading the marketplace…</p>
    {:else if found.length > 0}
      <ul class="grid" aria-label="Plugins">
        {#each found as entry (entry.plugin.repository)}
          {@const plugin = entry.plugin}
          {@const has = isInstalled(plugin.repository)}
          <li>
            <article class="listing">
              <header class="top">
                <PluginIcon marketplace={entry.market.id} path={plugin.icon} size={48} />
                <div class="names">
                  <h5 class="name">
                    <button type="button" class="card-link" onclick={() => (detail = entry)}>{plugin.name}</button>
                  </h5>
                  <p class="by">
                    {#if plugin.author}By {plugin.author}{:else}{plugin.repository}{/if}
                  </p>
                </div>
              </header>
              <p class="desc">{plugin.description}</p>
              <footer class="foot">
                <span class="meta">
                  {#if !entry.market.official}
                    <span class="chip">{entry.market.name}</span>
                  {/if}
                  {#if plugin.version}<span class="version">Version {plugin.version}</span>{/if}
                </span>
                {#if has}
                  <span class="chip chip-ok"><Check size={12} aria-hidden="true" /> Installed</span>
                {:else}
                  <button
                    type="button"
                    class="btn btn-sm"
                    disabled={looking !== ''}
                    aria-busy={looking === plugin.repository}
                    aria-label="Install {plugin.name}"
                    onclick={() => void lookUp(plugin.repository, entry.market.id)}
                  >
                    Install
                  </button>
                {/if}
              </footer>
            </article>
          </li>
        {/each}
      </ul>
    {:else if entries.length > 0}
      <p class="muted" role="status">No plugin matches "{query.trim()}".</p>
    {:else if !loadError}
      <p class="muted">No plugins are listed yet.</p>
    {/if}

    <details class="more">
      <summary>Marketplaces</summary>
      <MarketplacesPanel {markets} onchange={() => void load(false)} />
    </details>

    <details class="more">
      <summary>Install a plugin that is not listed</summary>
      <form class="stack" novalidate onsubmit={lookUpTyped}>
        <label class="field">
          <span>Its public repository on GitHub</span>
          <input
            class="input"
            bind:value={typed}
            placeholder="owner/name"
            autocomplete="off"
            spellcheck="false"
            autocapitalize="off"
            aria-invalid={typedLeft && typed.trim() !== '' && !typedValid ? 'true' : 'false'}
            aria-describedby="repo-hint"
            onblur={() => (typedLeft = true)}
          />
        </label>
        <p id="repo-hint" class="field-hint">
          {#if typedLeft && typed.trim() !== '' && !typedValid}
            Write it as owner/name, for example the name of a GitHub repository without the address.
          {:else}
            Nobody reviewed a plugin that no marketplace lists. You are shown what it asks for before it is installed.
          {/if}
        </p>
        <div>
          <button type="submit" class="btn" disabled={!typedValid || looking !== ''} aria-busy={looking !== ''}>
            Look up
          </button>
        </div>
      </form>
    </details>
  {:else}
    {#each installed as plugin (plugin.manifest.id)}
      {@const entry = entryOf(plugin)}
      {@const from = marketOf(plugin.record.marketplace)}
      <InstalledPluginCard
        {plugin}
        icon={entry ? { marketplace: entry.market.id, path: entry.plugin.icon } : null}
        source={from && !from.official ? from.name : ''}
        onchange={(next) => changed(plugin.manifest.id, next)}
      />
    {:else}
      {#if loaded}
        <div class="empty">
          <p>No plugins are installed yet.</p>
          <button type="button" class="btn" onclick={() => choose('browse')}>Browse plugins</button>
        </div>
      {/if}
    {/each}
  {/if}
</div>

<PluginListingDialog
  entry={detail}
  installed={detail !== null && isInstalled(detail.plugin.repository)}
  busy={detail !== null && looking === detail.plugin.repository}
  oninstall={() => detail && void lookUp(detail.plugin.repository, detail.market.id)}
  onclose={() => (detail = null)}
/>

<PluginOfferDialog
  {offer}
  market={offer ? marketOf(offer.marketplace) : null}
  busy={installing}
  error={installError}
  oninstall={(current) => void install(current)}
  onclose={closeOffer}
/>

<style>
  .tabs {
    align-self: flex-start;
  }

  .tools {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .find {
    position: relative;
    display: flex;
    flex: 1 1 220px;
    align-items: center;
    min-width: 0;
    color: var(--text-muted);
  }

  .find :global(svg) {
    position: absolute;
    left: 10px;
    pointer-events: none;
  }

  .find .input {
    width: 100%;
    padding-left: 32px;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 250px), 1fr));
    gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .grid > li {
    display: flex;
    min-width: 0;
  }

  .listing {
    position: relative;
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    padding: 14px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg, var(--radius));
    background: var(--bg);
    transition: border-color var(--transition);
  }

  @media (hover: hover) {
    .listing:hover {
      border-color: var(--border-strong, var(--text-muted));
    }
  }

  .top {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
  }

  .names {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .name {
    margin: 0;
    font-size: 15px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  /* The name opens the listing, and so does a click anywhere on the card around the button. */
  .card-link {
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .card-link::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: inherit;
  }

  .card-link:focus-visible {
    outline: none;
  }

  .card-link:focus-visible::after {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }

  .by {
    margin: 0;
    font-size: 12px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .desc {
    display: -webkit-box;
    margin: 0;
    overflow: hidden;
    font-size: 13px;
    line-height: 1.5;
    color: var(--text-muted);
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: 28px;
    margin-top: auto;
  }

  .foot .btn {
    position: relative;
    z-index: 1;
  }

  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .version {
    font-size: 12px;
    color: var(--text-muted);
  }

  .more {
    border-top: 1px solid var(--border);
    padding-top: 12px;
  }

  .more > summary {
    width: fit-content;
    font-size: 14px;
    font-weight: 500;
    cursor: pointer;
  }

  .more[open] > summary {
    margin-bottom: 12px;
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 12px;
    padding: 20px;
    border-radius: var(--radius);
    background: var(--bg-callout);
  }

  .empty p {
    margin: 0;
    font-size: 14px;
  }
</style>
