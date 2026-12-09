/**
 * What the window is like. `compact` is a phone-sized window: the sidebar and the details panel
 * no longer fit beside the page, so they become drawers over it (views/Shell.svelte). A phone
 * held sideways is wide but too short for the sidebar's list, so it counts as well; a short
 * window on a desktop, with a mouse, does not.
 */
export const COMPACT_QUERY = '(max-width: 767px), ((max-height: 540px) and (pointer: coarse))';

class Viewport {
  compact = $state(false);

  constructor() {
    if (typeof window === 'undefined') return;
    const query = window.matchMedia(COMPACT_QUERY);
    this.compact = query.matches;
    query.addEventListener('change', (event) => {
      this.compact = event.matches;
    });
  }
}

export const viewport = new Viewport();
