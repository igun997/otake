/**
 * What the window is like. `compact` is a phone-sized window: the sidebar and the details panel
 * no longer fit beside the page, so they become drawers over it (views/Shell.svelte).
 */
export const COMPACT_QUERY = '(max-width: 767px)';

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
