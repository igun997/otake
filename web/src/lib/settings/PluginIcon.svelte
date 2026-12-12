<script lang="ts">
  import { Puzzle } from '@lucide/svelte';
  import { marketplaces } from '../api';

  // The icon a marketplace lists for a plugin, or a plain tile when it lists none or it does not load.
  let {
    marketplace,
    path,
    size = 48,
  }: {
    marketplace: string | null;
    path: string | null;
    size?: number;
  } = $props();

  const src = $derived(marketplace && path ? marketplaces.picture(marketplace, path) : '');
  // The address that failed: another address is tried again.
  let failed = $state('');
</script>

<span class="icon" style:width="{size}px" style:height="{size}px" style:border-radius="{Math.round(size * 0.22)}px">
  {#if src && failed !== src}
    <!-- Decorative: the name of the plugin stands beside it. -->
    <img {src} alt="" width={size} height={size} loading="lazy" decoding="async" onerror={() => (failed = src)} />
  {:else}
    <Puzzle size={Math.round(size * 0.5)} aria-hidden="true" />
  {/if}
</span>

<style>
  .icon {
    display: inline-flex;
    flex: none;
    align-items: center;
    justify-content: center;
    overflow: hidden;
    background: var(--bg-callout);
    color: var(--text-muted);
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
