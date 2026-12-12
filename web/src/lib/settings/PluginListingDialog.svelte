<script lang="ts">
  import { Check } from '@lucide/svelte';
  import { marketplaces, type ListedPlugin, type Marketplace } from '../api';
  import Modal from '../ui/Modal.svelte';
  import PluginIcon from './PluginIcon.svelte';
  import Screenshots from './Screenshots.svelte';

  // One listed plugin in full: its pictures, what it does and where it comes from. Install opens the
  // same question as everywhere else; nothing is installed from here directly.
  let {
    entry,
    installed,
    busy,
    oninstall,
    onclose,
  }: {
    entry: { plugin: ListedPlugin; market: Marketplace } | null;
    installed: boolean;
    busy: boolean;
    oninstall: () => void;
    onclose: () => void;
  } = $props();

  const plugin = $derived(entry?.plugin);
  const market = $derived(entry?.market);
  const pictures = $derived(
    plugin && market ? plugin.screenshots.map((path) => marketplaces.picture(market.id, path)) : [],
  );
  const paragraphs = $derived(
    (plugin?.about ?? '')
      .split(/\n\s*\n/)
      .map((text) => text.trim())
      .filter((text) => text !== ''),
  );
</script>

<Modal open={entry !== null} title={plugin?.name ?? 'Plugin'} width="lg" {onclose}>
  {#if plugin && market}
    <div class="stack">
      <header class="head">
        <PluginIcon marketplace={market.id} path={plugin.icon} size={64} />
        <div class="names">
          <p class="by">
            {#if plugin.author}By {plugin.author}{/if}
            {#if plugin.author && plugin.version}<span aria-hidden="true"> · </span>{/if}
            {#if plugin.version}Version {plugin.version}{/if}
          </p>
          <p class="desc">{plugin.description}</p>
          <p class="chips">
            {#if market.official}
              <span class="chip chip-ok">Reviewed by Otake</span>
            {:else}
              <span class="chip">From {market.name}</span>
            {/if}
            {#each plugin.categories as category (category)}
              <span class="chip">{category}</span>
            {/each}
          </p>
        </div>
        <div class="action">
          {#if installed}
            <span class="chip chip-ok"><Check size={12} aria-hidden="true" /> Installed</span>
          {:else}
            <button type="button" class="btn btn-primary" disabled={busy} aria-busy={busy} onclick={oninstall}>
              {#if busy}<span class="spinner"></span>{/if} Install
            </button>
          {/if}
        </div>
      </header>

      <Screenshots {pictures} name={plugin.name} />

      {#if paragraphs.length > 0}
        <div class="about">
          {#each paragraphs as text, i (i)}
            <p>{text}</p>
          {/each}
        </div>
      {/if}

      <dl class="kv">
        <dt>Made in</dt>
        <dd>
          <a class="link" href="https://github.com/{plugin.repository}" target="_blank" rel="noopener noreferrer">
            github.com/{plugin.repository}
          </a>
        </dd>
        {#if plugin.homepage}
          <dt>Website</dt>
          <dd>
            <a class="link" href={plugin.homepage} target="_blank" rel="noopener noreferrer">{plugin.homepage}</a>
          </dd>
        {/if}
      </dl>
    </div>
  {/if}
</Modal>

<style>
  .head {
    display: flex;
    align-items: flex-start;
    gap: 16px;
    min-width: 0;
  }

  .names {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: 6px;
    min-width: 0;
  }

  .names p {
    margin: 0;
  }

  .by {
    font-size: 13px;
    color: var(--text-muted);
  }

  .desc {
    font-size: 15px;
    overflow-wrap: anywhere;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .action {
    flex: none;
  }

  .about {
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-width: 68ch;
  }

  .about p {
    margin: 0;
    font-size: 14px;
    line-height: 1.6;
    white-space: pre-line;
    overflow-wrap: anywhere;
  }

  .link {
    color: var(--text);
    text-decoration: underline;
    text-decoration-color: var(--link-underline);
    text-underline-offset: 2px;
    overflow-wrap: anywhere;
  }

  /* A phone: the button takes its own row under the texts. */
  @media (max-width: 520px) {
    .head {
      flex-wrap: wrap;
    }

    .names {
      flex-basis: calc(100% - 80px);
    }

    .action {
      flex: 1 1 100%;
    }

    .action .btn {
      width: 100%;
    }
  }
</style>
