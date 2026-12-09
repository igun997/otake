<script lang="ts">
  // The rainbow that circles an edge while the agent works. It fills a wrapper that
  // is `position: relative; isolation: isolate` and sits behind the wrapper's other child, which
  // covers all but the ring. --ring-r is that child's corner radius, --ring-w the ring's width.
  let { on, glow = true }: { on: boolean; glow?: boolean } = $props();
</script>

<span class="busy-ring" class:on aria-hidden="true">
  {#if glow}<span class="halo"></span>{/if}
  <span class="edge"></span>
</span>

<style>
  .busy-ring {
    position: absolute;
    inset: 0;
    z-index: -1;
    border-radius: var(--ring-r, 24px);
    opacity: 0;
    pointer-events: none;
    /* It leaves faster than it comes. */
    transition: opacity 160ms ease-out;
  }

  .busy-ring.on {
    opacity: 1;
    transition-duration: 400ms;
  }

  .edge,
  .halo {
    position: absolute;
    inset: calc(var(--ring-w, 2px) * -1);
    border-radius: calc(var(--ring-r, 24px) + var(--ring-w, 2px));
    overflow: hidden;
  }

  /* A soft copy of the ring behind it. Blur is costly, so it is small and only while working. */
  .halo {
    filter: blur(12px);
    opacity: 0.5;
  }

  /* A square twice the box's width, so wider than its diagonal, turning about its centre: only
     transform moves. */
  .edge::before,
  .halo::before {
    content: '';
    position: absolute;
    top: 50%;
    left: 50%;
    width: 200%;
    aspect-ratio: 1;
    translate: -50% -50%;
    background: conic-gradient(
      from 0deg var(--in-oklch),
      oklch(0.74 0.19 25),
      oklch(0.84 0.17 85),
      oklch(0.82 0.19 150),
      oklch(0.8 0.14 200),
      oklch(0.7 0.18 265),
      oklch(0.72 0.22 325),
      oklch(0.74 0.19 25)
    );
  }

  /* Still for someone who asked for less motion: the colours alone say it is working. */
  @media (prefers-reduced-motion: no-preference) {
    .on .edge::before,
    .on .halo::before {
      animation: busy-turn 2.6s linear infinite;
    }
  }

  @keyframes busy-turn {
    to {
      rotate: 1turn;
    }
  }
</style>
