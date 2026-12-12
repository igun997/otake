<script lang="ts">
  import { marketplaces, type Marketplace } from '../api';
  import { prompts } from '../stores/prompts.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../util';

  // The lists plugins are chosen from: Otake's own, and the ones an admin added. A private one is
  // added with a token, which the server keeps and never answers.
  let { markets, onchange }: { markets: Marketplace[]; onchange: () => void } = $props();

  // owner/name, or the address of the repository on GitHub.
  const REPOSITORY = /^(https:\/\/github\.com\/)?[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+(\.git)?\/?$/;

  let repository = $state('');
  let token = $state('');
  let left = $state(false);
  let adding = $state(false);
  let removing = $state('');
  let error = $state('');

  const valid = $derived(REPOSITORY.test(repository.trim()));

  async function add(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    left = true;
    if (!valid || adding) return;
    adding = true;
    error = '';
    try {
      const added = await marketplaces.add(repository.trim(), token.trim());
      const count = added.plugins.length;
      toasts.show(`${added.name} is added, with ${count} ${count === 1 ? 'plugin' : 'plugins'}.`, 'ok');
      repository = '';
      token = '';
      left = false;
      onchange();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      adding = false;
    }
  }

  async function remove(market: Marketplace): Promise<void> {
    const yes = await prompts.confirm({
      title: `Remove ${market.name}?`,
      message: 'Its plugins are no longer offered here. The ones already installed stay installed.',
      okLabel: 'Remove',
      danger: true,
    });
    if (!yes) return;
    removing = market.id;
    try {
      await marketplaces.remove(market.id);
      onchange();
    } catch (err) {
      toasts.error(err);
    } finally {
      removing = '';
    }
  }
</script>

<div class="stack">
  <p class="field-hint">
    A marketplace is a list of plugins. Otake's own lists the plugins that were reviewed. You can add the list of your
    company as well, also a private one.
  </p>

  <ul class="rows" aria-label="Marketplaces">
    {#each markets as market (market.id)}
      <li>
        <span class="market">
          <span class="market-name">
            {market.name}
            {#if market.official}
              <span class="chip chip-ok">Otake's own</span>
            {:else if market.private}
              <span class="chip">Private</span>
            {:else}
              <span class="chip">Public</span>
            {/if}
          </span>
          <span class="market-desc">
            {market.repository} · {market.plugins.length}
            {market.plugins.length === 1 ? 'plugin' : 'plugins'}
          </span>
          {#if market.error}
            <span class="market-desc market-problem">It could not be read just now: {market.error}</span>
          {/if}
        </span>
        {#if !market.official}
          <button
            type="button"
            class="btn btn-sm"
            disabled={removing !== ''}
            aria-busy={removing === market.id}
            aria-label="Remove {market.name}"
            onclick={() => void remove(market)}
          >
            Remove
          </button>
        {/if}
      </li>
    {/each}
  </ul>

  <form class="stack" novalidate onsubmit={add}>
    <h5 class="sub-title">Add a marketplace</h5>
    <label class="field">
      <span>Its repository on GitHub</span>
      <input
        class="input"
        bind:value={repository}
        placeholder="owner/name"
        autocomplete="off"
        spellcheck="false"
        autocapitalize="off"
        aria-invalid={left && repository.trim() !== '' && !valid ? 'true' : 'false'}
        aria-describedby="market-repo-hint"
        onblur={() => (left = true)}
      />
    </label>
    <p id="market-repo-hint" class="field-hint">
      {#if left && repository.trim() !== '' && !valid}
        Write it as owner/name, or paste the address of the repository on GitHub.
      {:else}
        For example acme/otake-plugins.
      {/if}
    </p>
    <label class="field">
      <span>Access token, only for a private marketplace</span>
      <input
        class="input"
        type="password"
        bind:value={token}
        autocomplete="off"
        spellcheck="false"
        autocapitalize="off"
        aria-describedby="market-token-hint"
      />
    </label>
    <p id="market-token-hint" class="field-hint">
      A GitHub token that can read the marketplace and the plugins it lists. It stays on this server and is not shown
      again.
    </p>
    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}
    <div>
      <button type="submit" class="btn" disabled={!valid || adding} aria-busy={adding}>
        {#if adding}<span class="spinner"></span>{/if} Add marketplace
      </button>
    </div>
  </form>
</div>

<style>
  .sub-title {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .market {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .market-name {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    font-size: 14px;
    font-weight: 500;
  }

  .market-desc {
    font-size: 12px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .market-problem {
    color: var(--warn);
  }
</style>
