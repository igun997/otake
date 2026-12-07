<script lang="ts">
  import { createLinkedNote, openLink, openPath } from '../actions';
  import { mountDiagrams } from '../diagram/mount';
  import { renderNote } from '../markdown/render';
  import type { NoteDoc } from '../stores/docs.svelte';
  import { theme } from '../stores/theme.svelte';
  import { ui } from '../stores/ui.svelte';
  import { errorMessage, noteTitle } from '../util';

  // A note on screen, or a saved version of one (the revision viewer passes its text).
  let { doc }: { doc: Pick<NoteDoc, 'path' | 'text'> } = $props();

  let html = $state('');
  let error = $state('');
  let container = $state<HTMLDivElement>();

  // Renders the buffer. Links and embeds are resolved by the render pipeline.
  $effect(() => {
    const text = doc.text;
    const path = doc.path;
    let current = true;
    renderNote(text, path).then(
      (out) => {
        if (!current) return;
        html = out;
        error = '';
      },
      (err: unknown) => {
        if (current) error = errorMessage(err);
      },
    );
    return () => {
      current = false;
    };
  });

  // Diagrams are drawn once the HTML is in the page, and again when the theme changes.
  $effect(() => {
    void html;
    void theme.value;
    if (container) mountDiagrams(container);
  });

  // The page already shows the file name as its title: a note that opens with the same
  // words as a first-level heading would say them twice.
  $effect(() => {
    void html;
    const first = container?.querySelector<HTMLElement>('.markdown > h1');
    if (!first) return;
    const before = first.previousElementSibling;
    const opens = before === null || (before.matches('.properties') && before.previousElementSibling === null);
    first.hidden = opens && first.textContent?.trim().toLowerCase() === noteTitle(doc.path).toLowerCase();
  });

  /** The heading or line at or above `line`, skipping headings inside embedded notes. */
  function elementForLine(root: HTMLElement, line: number): HTMLElement | null {
    let best: HTMLElement | null = null;
    let bestLine = -1;
    for (const el of root.querySelectorAll<HTMLElement>('[data-line]')) {
      if (el.closest('.embed-note')) continue;
      const l = Number(el.dataset.line);
      if (l <= line && l > bestLine) {
        best = el;
        bestLine = l;
      }
    }
    return best;
  }

  $effect(() => {
    const req = ui.scrollRequest;
    void html;
    const root = container;
    if (!req || req.path !== doc.path || !root || !html) return;
    ui.scrollRequest = null;
    const target = elementForLine(root, req.line);
    if (target && !target.hidden) target.scrollIntoView({ block: 'start' });
    else root.closest<HTMLElement>('.note-scroll')?.scrollTo({ top: 0 });
  });

  // Internal links, unresolved links and tags are plain anchors; this handles them.
  function onClick(event: MouseEvent): void {
    const target = event.target as HTMLElement | null;
    const el = target?.closest<HTMLElement>('[data-link], [data-open], [data-create], [data-tag]');
    if (!el || !container?.contains(el)) return;
    event.preventDefault();
    if (el.dataset.link !== undefined) void openLink(el.dataset.link, doc.path);
    else if (el.dataset.open) openPath(el.dataset.open);
    else if (el.dataset.create) void createLinkedNote(el.dataset.create);
    else if (el.dataset.tag) ui.showTag(el.dataset.tag);
  }
  // Internal links, unresolved links and tags are anchors; this delegated listener handles them.
  $effect(() => {
    const el = container;
    if (!el) return;
    el.addEventListener('click', onClick);
    return () => el.removeEventListener('click', onClick);
  });
</script>

<div class="reader" bind:this={container}>
  {#if error}
    <p class="danger-text" role="alert">{error}</p>
  {/if}
  <article class="markdown">{@html html}</article>
</div>
