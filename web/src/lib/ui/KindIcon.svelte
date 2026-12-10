<script lang="ts">
  import { AudioLines, File, FileText, Film, Folder, Image } from '@lucide/svelte';
  import type { Kind } from '../api';

  let { kind, size = 14 }: { kind: Kind; size?: number } = $props();
</script>

{#if kind === 'folder'}
  <Folder {size} aria-hidden="true" />
{:else if kind === 'note' || kind === 'pdf' || kind === 'document'}
  <FileText {size} aria-hidden="true" />
{:else if kind === 'image'}
  <Image {size} aria-hidden="true" />
{:else if kind === 'audio'}
  <AudioLines {size} aria-hidden="true" />
{:else if kind === 'video'}
  <Film {size} aria-hidden="true" />
{:else}
  <File {size} aria-hidden="true" />
{/if}
