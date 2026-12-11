<script lang="ts">
  // A PDF as a column of its pages, drawn here rather than by the browser's own viewer, so it
  // looks the same in every browser and on a phone. Pages are drawn only while they are near
  // the window; each has its text over it, so the text can be selected, copied and found.
  import { MoveHorizontal, ZoomIn, ZoomOut } from '@lucide/svelte';
  import type { PDFDocumentLoadingTask, PDFDocumentProxy, RenderTask, TextLayer } from 'pdfjs-dist';

  type Source = { url: string } | { data: ArrayBuffer };
  let { source, title }: { source: Source; title: string } = $props();

  type Library = typeof import('pdfjs-dist');
  type Size = { width: number; height: number };
  type Drawn = { scale: number; task?: RenderTask; layer?: TextLayer };

  /** A PDF point is a 72nd of an inch; a CSS pixel a 96th. */
  const CSS_PER_POINT = 96 / 72;
  const ZOOMS = [0.5, 0.75, 1, 1.25, 1.5, 2, 3];
  const [SMALLEST, LARGEST] = [0.5, 3];
  const GAP = 16;
  /** A canvas larger than this is drawn at fewer device pixels: phones refuse larger ones. */
  const MAX_CANVAS_PIXELS = 16_000_000;

  let library: Library | null = null;
  let doc = $state.raw<PDFDocumentProxy | null>(null);
  let sizes = $state.raw<Size[]>([]);
  let failure = $state<string | null>(null);
  let zoom = $state<number | 'fit'>('fit');
  let scroller = $state<HTMLDivElement>();
  let available = $state(0);
  let current = $state(1);

  const widest = $derived(Math.max(1, ...sizes.map((size) => size.width)) * CSS_PER_POINT);
  const scale = $derived(
    zoom === 'fit' ? Math.min(3, Math.max(0.25, (available - 2 * GAP) / widest)) : zoom,
  );

  const hosts = new Map<number, HTMLElement>();
  const near = new Set<number>();
  const drawn = new Map<number, Drawn>();

  async function load(): Promise<Library> {
    if (library) return library;
    const [pdfjs, worker] = await Promise.all([
      import('pdfjs-dist'),
      import('pdfjs-dist/build/pdf.worker.min.mjs?url'),
    ]);
    pdfjs.GlobalWorkerOptions.workerSrc = worker.default;
    library = pdfjs;
    return pdfjs;
  }

  function reason(error: unknown): string {
    const name = error instanceof Error ? error.name : '';
    if (name === 'PasswordException') return 'This PDF is protected by a password. Download it to open it.';
    if (name === 'InvalidPDFException') return 'This file is not a PDF that can be read.';
    return error instanceof Error && error.message ? error.message : 'The pages could not be shown.';
  }

  $effect(() => {
    const opening = source;
    let stopped = false;
    let task: PDFDocumentLoadingTask | undefined;
    doc = null;
    sizes = [];
    failure = null;
    (async () => {
      try {
        const pdfjs = await load();
        if (stopped) return;
        task = pdfjs.getDocument({
          // The bytes are handed over to the worker: a copy keeps the caller's.
          ...('url' in opening ? { url: opening.url, withCredentials: true } : { data: opening.data.slice(0) }),
          cMapUrl: '/pdfjs/cmaps/',
          cMapPacked: true,
          standardFontDataUrl: '/pdfjs/standard_fonts/',
        });
        const opened = await task.promise;
        if (stopped) return;
        // Every page is taken to be as large as the first until it says otherwise.
        const first = (await opened.getPage(1)).getViewport({ scale: 1 });
        if (stopped) return;
        sizes = Array.from({ length: opened.numPages }, () => ({ width: first.width, height: first.height }));
        doc = opened;
        for (let number = 2; number <= opened.numPages; number++) {
          const view = (await opened.getPage(number)).getViewport({ scale: 1 });
          if (stopped) return;
          const known = sizes[number - 1];
          if (known?.width !== view.width || known.height !== view.height) {
            sizes = sizes.map((size, at) => (at === number - 1 ? { width: view.width, height: view.height } : size));
          }
        }
      } catch (error) {
        if (!stopped) failure = reason(error);
      }
    })();
    return () => {
      stopped = true;
      forget();
      void task?.destroy();
    };
  });

  function forget() {
    for (const state of drawn.values()) {
      state.task?.cancel();
      state.layer?.cancel();
    }
    drawn.clear();
    near.clear();
  }

  async function draw(index: number) {
    const host = hosts.get(index);
    const pdfjs = library;
    const from = doc;
    if (!host || !pdfjs || !from) return;
    const wanted = scale;
    const had = drawn.get(index);
    if (had?.scale === wanted) return;
    const state: Drawn = { scale: wanted };
    drawn.set(index, state);
    if (had) {
      // One canvas takes one drawing at a time: the old one ends first.
      had.layer?.cancel();
      had.task?.cancel();
      await had.task?.promise.catch(() => {});
    }
    const page = await from.getPage(index + 1);
    if (drawn.get(index) !== state) return;
    const viewport = page.getViewport({ scale: wanted * CSS_PER_POINT });
    const canvas = host.querySelector('canvas');
    const text = host.querySelector<HTMLElement>('.textLayer');
    if (!canvas || !text) return;
    const area = viewport.width * viewport.height;
    const ratio = Math.min(window.devicePixelRatio || 1, Math.sqrt(MAX_CANVAS_PIXELS / area));
    canvas.width = Math.floor(viewport.width * ratio);
    canvas.height = Math.floor(viewport.height * ratio);
    state.task = page.render({
      canvas,
      viewport,
      transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0],
    });
    try {
      await state.task.promise;
    } catch {
      // Cancelled: a newer drawing or the end of the view took over.
      return;
    }
    if (drawn.get(index) !== state) return;
    text.replaceChildren();
    text.style.setProperty('--total-scale-factor', String(wanted * CSS_PER_POINT));
    state.layer = new pdfjs.TextLayer({ textContentSource: page.streamTextContent(), container: text, viewport });
    await state.layer.render().catch(() => {});
  }

  /** A page that scrolled far away gives its picture back: a long file holds a few screens of them. */
  function release(index: number) {
    const state = drawn.get(index);
    if (!state) return;
    state.task?.cancel();
    state.layer?.cancel();
    drawn.delete(index);
    const host = hosts.get(index);
    const canvas = host?.querySelector('canvas');
    if (canvas) canvas.width = canvas.height = 0;
    host?.querySelector('.textLayer')?.replaceChildren();
  }

  let watcher: IntersectionObserver | undefined;

  $effect(() => {
    const root = scroller;
    if (!root) return;
    const seen = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const index = Number((entry.target as HTMLElement).dataset.page);
          if (entry.isIntersecting) {
            near.add(index);
            void draw(index);
          } else {
            near.delete(index);
            release(index);
          }
        }
      },
      // A screen more above and below, so a page is there before it scrolls in.
      { root, rootMargin: '100% 0px' },
    );
    watcher = seen;
    for (const host of hosts.values()) seen.observe(host);
    const sized = new ResizeObserver((entries) => (available = entries[0]?.contentRect.width ?? available));
    sized.observe(root);
    return () => {
      watcher = undefined;
      seen.disconnect();
      sized.disconnect();
    };
  });

  // Another scale: the pages near the window are drawn anew, sharp at their new size.
  $effect(() => {
    void scale;
    if (!doc) return;
    for (const index of near) void draw(index);
  });

  function page(host: HTMLElement, index: number) {
    hosts.set(index, host);
    watcher?.observe(host);
    return {
      destroy() {
        watcher?.unobserve(host);
        hosts.delete(index);
        near.delete(index);
        release(index);
      },
    };
  }

  function step(direction: 1 | -1) {
    const now = scale;
    const next =
      direction === 1
        ? ZOOMS.find((level) => level > now + 1e-4)
        : [...ZOOMS].reverse().find((level) => level < now - 1e-4);
    if (next !== undefined) zoom = next;
  }

  function located() {
    const root = scroller;
    if (!root) return;
    // At the end the last page is the one being read, however little of the window it takes.
    if (root.scrollTop + root.clientHeight >= root.scrollHeight - 2) {
      current = Math.max(1, sizes.length);
      return;
    }
    // Else it is the page a third of the way down the window.
    const line = root.scrollTop + root.clientHeight / 3;
    let top = GAP;
    let found = sizes.length;
    for (const [index, size] of sizes.entries()) {
      const bottom = top + size.height * CSS_PER_POINT * scale + GAP;
      if (line < bottom) {
        found = index + 1;
        break;
      }
      top = bottom;
    }
    current = Math.max(1, found);
  }
</script>

<div class="pdf-pages">
  {#if failure}
    <p class="notice notice-error" role="alert">{failure}</p>
  {:else if !doc}
    <p class="muted waiting" role="status"><span class="spinner"></span> Opening…</p>
  {:else}
    <div class="bar" role="toolbar" aria-label="Pages of {title}">
      <button type="button" class="icon-btn" aria-label="Zoom out" title="Zoom out" disabled={scale <= SMALLEST} onclick={() => step(-1)}>
        <ZoomOut size={16} aria-hidden="true" />
      </button>
      <span class="level">{Math.round(scale * 100)}%</span>
      <button type="button" class="icon-btn" aria-label="Zoom in" title="Zoom in" disabled={scale >= LARGEST} onclick={() => step(1)}>
        <ZoomIn size={16} aria-hidden="true" />
      </button>
      <button type="button" class="icon-btn" aria-label="Fit the width" title="Fit the width" aria-pressed={zoom === 'fit'} onclick={() => (zoom = 'fit')}>
        <MoveHorizontal size={16} aria-hidden="true" />
      </button>
      <span class="count muted">Page {current} of {sizes.length}</span>
    </div>
  {/if}
  <!-- The scroller is there from the start, so its width is known before the first page is sized. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex: a scrolling region is reached and scrolled with the keyboard -->
  <div class="scroller" bind:this={scroller} onscroll={located} tabindex="0" role="group" aria-label={title}>
    {#if doc}
      {#each sizes as size, index (index)}
        {@const width = size.width * CSS_PER_POINT * scale}
        {@const height = size.height * CSS_PER_POINT * scale}
        <div
          class="sheet"
          class:later={index > 0}
          data-page={index}
          style:width="{width}px"
          style:height="{height}px"
          style:contain-intrinsic-size="auto {width}px auto {height}px"
          use:page={index}
        >
          <canvas aria-label="Page {index + 1}"></canvas>
          <div class="textLayer"></div>
        </div>
      {/each}
    {/if}
  </div>
</div>

<style>
  .pdf-pages {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-elev);
  }

  .waiting,
  .pdf-pages > .notice {
    margin: 24px;
  }

  .bar {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 4px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--bg);
  }

  .level {
    min-width: 4ch;
    text-align: center;
    font-variant-numeric: tabular-nums;
  }

  .count {
    margin-left: auto;
    font-variant-numeric: tabular-nums;
  }

  .scroller {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
    /* Room below the last page: the ask bar floats over the end of the window. */
    padding: 16px 16px 96px;
  }

  /* A page wider than the window scrolls sideways from its left edge, not from its middle. */
  .sheet {
    position: relative;
    flex: none;
    margin-inline: auto;
    background: white;
    box-shadow: 0 1px 3px rgb(0 0 0 / 0.18);
  }

  /* Pages below the first are laid out only when they come near: each holds hundreds of text runs. */
  .sheet.later {
    content-visibility: auto;
  }

  /* The page's own text sizes hold: the app evens out the x-height of its fonts
     (font-size-adjust), which a canvas inherits and which would shrink the fonts of a PDF. */
  canvas {
    display: block;
    width: 100%;
    height: 100%;
    font-size-adjust: none;
  }

  /* The text of a page, over its picture: invisible, there to be selected and found.
     The rules pdf.js gives for it, without what only its own viewer uses. */
  .textLayer {
    color-scheme: only light;
    position: absolute;
    inset: 0;
    overflow: clip;
    line-height: 1;
    text-align: initial;
    letter-spacing: normal;
    word-spacing: normal;
    text-size-adjust: none;
    font-size-adjust: none;
    forced-color-adjust: none;
    transform-origin: 0 0;
    --min-font-size: 1;
    --text-scale-factor: calc(var(--total-scale-factor) * var(--min-font-size));
    --min-font-size-inv: calc(1 / var(--min-font-size));
  }

  .textLayer :global(:is(span, br)) {
    color: transparent;
    position: absolute;
    white-space: pre;
    cursor: text;
    transform-origin: 0% 0%;
    user-select: text;
  }

  .textLayer > :global(:not(.markedContent)),
  .textLayer :global(.markedContent span:not(.markedContent)) {
    --font-height: 0;
    font-size: calc(var(--text-scale-factor) * var(--font-height));
    --scale-x: 1;
    --rotate: 0deg;
    transform: rotate(var(--rotate)) scaleX(var(--scale-x)) scale(var(--min-font-size-inv));
  }

  .textLayer :global(.markedContent) {
    display: contents;
  }

  .textLayer :global(::selection) {
    background: color-mix(in srgb, AccentColor, transparent 50%);
    color: transparent;
  }
</style>
