<script lang="ts">
  import { tick, untrack } from 'svelte';
  import type { Snippet } from 'svelte';
  import { menu } from '../stores/menu.svelte';

  // A panel that slides in over the page from one edge of a phone-sized window (styles/drawer.css).
  // It is a manual popover, not a modal dialog: menus and prompts opened from inside it are shown
  // outside it and must stay usable, which a modal dialog would forbid. So this component does what
  // a modal does: the caller makes the rest of the page inert while `open`, Escape closes the
  // drawer, and focus goes back to where it was.
  let {
    open,
    side = 'left',
    label,
    trigger,
    onclose,
    children,
  }: {
    open: boolean;
    side?: 'left' | 'right';
    /** What a screen reader calls the drawer. */
    label: string;
    /** Selector of the button that opens the drawer: focus returns to it when the drawer closes. */
    trigger: string;
    /** The drawer left the screen: a swipe, a tap beside it, Escape, or `open` turned false. */
    onclose: () => void;
    children: Snippet;
  } = $props();

  let drawer = $state<HTMLDivElement>();
  let scroller = $state<HTMLDivElement>();
  let sheet = $state<HTMLDivElement>();
  /** The popover is showing: from the call that shows it until the panel has left the screen. */
  let shown = $state(false);

  /** Where the scroller stands when the drawer is open, and when it is closed. */
  function stops(el: HTMLDivElement): { open: number; closed: number } {
    const end = el.scrollWidth - el.clientWidth;
    return side === 'left' ? { open: 0, closed: end } : { open: end, closed: 0 };
  }

  async function slideIn(): Promise<void> {
    const el = drawer;
    const scroll = scroller;
    if (!el || !scroll || shown) return;
    el.showPopover();
    shown = true;
    // The left drawer must start at its closed stop, which is the far end of the scroller. Where
    // CSS cannot place it there, jump there first, and let two frames pass so the jump is applied
    // before the scroll that brings the panel in.
    if (side === 'left' && !CSS.supports('scroll-initial-target', 'nearest')) {
      scroll.scrollTo({ left: stops(scroll).closed, behavior: 'instant' });
      await new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done())));
    }
    if (!shown) return;
    scroll.scrollTo({ left: stops(scroll).open, behavior: 'auto' });
    // Without motion nothing scrolls past the observer's thresholds on the way in.
    sheet?.querySelector<HTMLElement>('[autofocus]')?.focus({ preventScroll: true });
  }

  /** Slides the panel out. The popover is hidden once it has left the screen (`left`). */
  function slideOut(): void {
    const scroll = scroller;
    if (!scroll || !shown) return;
    scroll.scrollTo({ left: stops(scroll).closed, behavior: 'auto' });
  }

  /** The panel has left the screen, however it got there. */
  function left(): void {
    if (!shown) return;
    shown = false;
    const inside = drawer?.contains(document.activeElement) ?? false;
    drawer?.hidePopover();
    drawer?.style.removeProperty('--drawer-backdrop');
    onclose();
    // Back to the button that opens it, unless the way out already put focus somewhere else
    // (a file was opened, a dialog took over). Only once the page under the drawer takes
    // input again: until then that button cannot be focused.
    void tick().then(() => {
      const now = document.activeElement;
      if (inside || now === null || now === document.body) {
        document.querySelector<HTMLElement>(trigger)?.focus({ preventScroll: true });
      }
    });
  }

  // Follow `open`. Only `open` is tracked: the drawer also closes by itself, and tells its owner.
  $effect(() => {
    const want = open;
    untrack(() => {
      if (want) void slideIn();
      else slideOut();
    });
  });

  // The panel's own position is the truth about open and closed: a swipe, a scroll made here and
  // the snap that ends either all pass through it.
  $effect(() => {
    const root = drawer;
    const panel = sheet;
    if (!root || !panel) return;
    const visible = 1 / window.innerWidth;
    const observer = new IntersectionObserver(
      (entries) => {
        // Several positions may arrive at once: only the last one is where the panel is now.
        const entry = entries.at(-1);
        if (entry && entry.intersectionRatio < visible) left();
      },
      { root, threshold: [visible, 1] },
    );
    observer.observe(panel);
    return () => observer.disconnect();
  });

  // Where a scroll timeline cannot drive the dim, the scroll position is written by hand.
  $effect(() => {
    const root = drawer;
    const scroll = scroller;
    const panel = sheet;
    if (!root || !scroll || !panel || CSS.supports('animation-timeline: scroll()')) return;
    const write = (): void => {
      const gone = Math.abs(scroll.scrollLeft - stops(scroll).open) / panel.offsetWidth;
      root.style.setProperty('--drawer-backdrop', String(Math.max(0, Math.min(1, 1 - gone))));
    };
    scroll.addEventListener('scroll', write, { passive: true });
    return () => scroll.removeEventListener('scroll', write);
  });

  // Escape closes the drawer, unless it is closing something inside it first: a menu, a rename.
  $effect(() => {
    if (!shown) return;
    const onKey = (event: KeyboardEvent): void => {
      if (event.key !== 'Escape' || event.defaultPrevented || menu.request) return;
      const target = event.target;
      if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) return;
      if (document.querySelector('dialog[open]')) return;
      slideOut();
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  });

  // A tap beside the panel closes it. The drawer fills the window, so that tap lands on the
  // scroller, not on a backdrop.
  function onClick(event: MouseEvent): void {
    if (event.target instanceof Node && !sheet?.contains(event.target)) slideOut();
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
  bind:this={drawer}
  class="drawer drawer-{side}"
  popover="manual"
  role="dialog"
  aria-label={label}
  aria-modal={shown ? 'true' : undefined}
  tabindex="-1"
  onclick={onClick}
>
  <div class="drawer-scroller" bind:this={scroller}>
    <div class="drawer-sheet" bind:this={sheet}>
      {@render children()}
    </div>
  </div>
</div>
