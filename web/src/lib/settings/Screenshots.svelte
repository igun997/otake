<script lang="ts">
  import { ChevronLeft, ChevronRight } from '@lucide/svelte';

  // The screenshots of a listed plugin, one at a time. The track scrolls by itself (touch, wheel,
  // keyboard); the buttons and the dots only ask it to scroll, and what is current is read back
  // from where it rests.
  let { pictures, name }: { pictures: string[]; name: string } = $props();

  let track = $state<HTMLDivElement>();
  let previous = $state<HTMLButtonElement>();
  let next = $state<HTMLButtonElement>();
  let current = $state(0);
  // Read out once scrolling rests on another screenshot; empty until a person scrolls.
  let status = $state('');
  // Screenshots that did not load are left out.
  let broken = $state<string[]>([]);

  const shown = $derived(pictures.filter((src) => !broken.includes(src)));

  let settled = 0;
  // The screenshot a button or a dot asked for, until scrolling rests.
  let asked: number | null = null;
  let frame = 0;
  let quiet: ReturnType<typeof setTimeout> | undefined;

  function slides(): HTMLElement[] {
    return track ? (Array.from(track.children) as HTMLElement[]) : [];
  }

  /** The screenshot nearest the middle of the track. */
  function nearest(): number {
    const el = track;
    if (!el) return 0;
    const middle = el.scrollLeft + el.clientWidth / 2;
    let best = 0;
    let least = Infinity;
    slides().forEach((slide, i) => {
      const away = Math.abs(slide.offsetLeft + slide.offsetWidth / 2 - middle);
      if (away < least) {
        least = away;
        best = i;
      }
    });
    return best;
  }

  function go(index: number): void {
    const el = track;
    const slide = slides()[index];
    if (!el || !slide) return;
    asked = index;
    current = index;
    el.scrollTo({ left: slide.offsetLeft - (el.clientWidth - slide.offsetWidth) / 2 });
  }

  /** A click builds on the screenshot already being scrolled to. */
  function step(by: number): void {
    go(Math.min(Math.max((asked ?? current) + by, 0), shown.length - 1));
  }

  function onScroll(): void {
    // Browsers without scrollend: scrolling rests when no scroll came for a moment.
    if (!('onscrollend' in window)) {
      clearTimeout(quiet);
      quiet = setTimeout(rest, 120);
    }
    if (asked !== null || frame !== 0) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      const now = nearest();
      if (now !== current) current = now;
    });
  }

  function rest(): void {
    asked = null;
    const now = nearest();
    current = now;
    if (now !== settled) {
      settled = now;
      status = `Screenshot ${now + 1} of ${shown.length}`;
    }
    // A button that just went off under the focus hands it to the other one.
    const active = document.activeElement;
    if (active === previous && now === 0) next?.focus();
    else if (active === next && now === shown.length - 1) previous?.focus();
  }
</script>

{#if shown.length > 0}
  <section class="shots" aria-roledescription="carousel" aria-label="Screenshots of {name}">
    {#if shown.length > 1}
      <div class="controls">
        <button
          bind:this={previous}
          type="button"
          class="icon-btn arrow"
          aria-label="Previous screenshot"
          disabled={current === 0}
          onclick={() => step(-1)}
        >
          <ChevronLeft size={18} aria-hidden="true" />
        </button>
        <button
          bind:this={next}
          type="button"
          class="icon-btn arrow"
          aria-label="Next screenshot"
          disabled={current === shown.length - 1}
          onclick={() => step(1)}
        >
          <ChevronRight size={18} aria-hidden="true" />
        </button>
      </div>
    {/if}

    <!-- A scrolling region is reached by keyboard to be scrolled by it. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div
      bind:this={track}
      class="track"
      tabindex="0"
      role="group"
      aria-label="Screenshots"
      onscroll={onScroll}
      onscrollend={rest}
    >
      {#each shown as src, i (src)}
        <div class="slide" role="group" aria-roledescription="slide" aria-label="{i + 1} of {shown.length}">
          <img
            {src}
            alt="Screenshot {i + 1} of {name}"
            loading={i === 0 ? 'eager' : 'lazy'}
            decoding="async"
            onerror={() => (broken = [...broken, src])}
          />
        </div>
      {/each}
    </div>

    <p class="sr-only" role="status" aria-live="polite">{status}</p>

    {#if shown.length > 1}
      <nav class="dots" aria-label="Choose a screenshot">
        {#each shown as src, i (src)}
          <button
            type="button"
            class="dot"
            aria-label="Go to screenshot {i + 1}"
            aria-current={current === i ? 'true' : undefined}
            onclick={() => go(i)}
          ></button>
        {/each}
      </nav>
    {/if}
  </section>
{/if}

<style>
  .shots {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .track {
    position: relative;
    display: flex;
    gap: 12px;
    overflow-x: auto;
    scroll-snap-type: x mandatory;
    /* A scroll that reaches an end stays here; the page still scrolls the other way. */
    overscroll-behavior-x: contain;
    touch-action: manipulation;
    border-radius: var(--radius);
    scrollbar-width: none;
  }

  .track:focus-visible {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }

  @media (prefers-reduced-motion: no-preference) {
    .track {
      scroll-behavior: smooth;
    }
  }

  .slide {
    display: flex;
    flex: 0 0 100%;
    align-items: center;
    justify-content: center;
    aspect-ratio: 16 / 10;
    overflow: hidden;
    scroll-snap-align: center;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-callout);
  }

  .slide img {
    display: block;
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  /* Over the two edges of the track; the track stays scrollable between them. */
  .controls {
    position: absolute;
    z-index: 1;
    inset: 0 8px 32px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    pointer-events: none;
  }

  .arrow {
    width: 32px;
    height: 32px;
    border-radius: 999px;
    background: var(--bg);
    box-shadow: var(--shadow-card);
    color: var(--text);
    pointer-events: auto;
    touch-action: manipulation;
  }

  .arrow:disabled {
    visibility: hidden;
  }

  .dots {
    display: flex;
    justify-content: center;
    min-height: 24px;
  }

  /* A dot is 8px to the eye and 24px to the finger. */
  .dot {
    position: relative;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
  }

  .dot::before {
    content: '';
    position: absolute;
    top: 8px;
    left: 8px;
    width: 8px;
    height: 8px;
    border-radius: 999px;
    background: var(--text-faint, var(--text-muted));
    opacity: 0.55;
    transition:
      left var(--transition),
      width var(--transition);
  }

  /* The current one is wider as well as darker: not told by colour alone. */
  .dot[aria-current='true']::before {
    left: 4px;
    width: 16px;
    background: var(--text);
    opacity: 1;
  }

  .dot:focus-visible {
    outline: 2px solid var(--focus);
    outline-offset: -2px;
    border-radius: 999px;
  }
</style>
