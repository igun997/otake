<script lang="ts">
  // The bar of places at the foot of a phone-sized window: home, the files, the agent in the
  // middle, search and the person.
  import { CircleUserRound, Folder, House, Search } from '@lucide/svelte';
  import { ui, type Place } from '../stores/ui.svelte';
  import Logo from '../ui/Logo.svelte';

  /** A file or a folder's page counts as being among the files, and the pages opened from the person's screen as that screen. */
  const here = $derived<Place>(
    ui.place === 'view' ? 'files' : ui.place === 'tasks' || ui.place === 'schedules' ? 'you' : ui.place,
  );
</script>

<nav class="places" aria-label="Places">
  <button type="button" class="place" aria-current={here === 'home' ? 'page' : undefined} onclick={() => ui.go('home')}>
    <House size={22} aria-hidden="true" />
    <span>Home</span>
  </button>
  <button type="button" class="place" aria-current={here === 'files' ? 'page' : undefined} onclick={() => ui.go('files')}>
    <Folder size={22} aria-hidden="true" />
    <span>Files</span>
  </button>
  <button
    type="button"
    class="agent"
    aria-label="Agent"
    aria-current={here === 'agent' ? 'page' : undefined}
    onclick={() => ui.go('agent')}
  >
    <Logo size={26} />
  </button>
  <button type="button" class="place" onclick={() => ui.focusSearch()}>
    <Search size={22} aria-hidden="true" />
    <span>Search</span>
  </button>
  <button type="button" class="place" aria-current={here === 'you' ? 'page' : undefined} onclick={() => ui.go('you')}>
    <CircleUserRound size={22} aria-hidden="true" />
    <span>You</span>
  </button>
</nav>

<style>
  .places {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    align-items: center;
    flex: none;
    padding: 4px max(4px, env(safe-area-inset-right, 0px)) max(4px, env(safe-area-inset-bottom, 0px))
      max(4px, env(safe-area-inset-left, 0px));
    border-top: 1px solid var(--border);
    background: var(--bg);
  }

  .place {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    min-height: 48px;
    padding: 0;
    border: 0;
    border-radius: var(--radius);
    background: none;
    color: var(--text-muted);
    font-size: 12px;
    font-weight: 500;
    -webkit-tap-highlight-color: transparent;
  }

  /* Where you are: the accent, and a mark above the icon, so colour is not the only sign. */
  .place[aria-current='page'] {
    color: var(--accent-text);
  }

  .place[aria-current='page']::before {
    content: '';
    position: absolute;
    inset: 0 auto auto 50%;
    width: 20px;
    translate: -50% 0;
    border-top: 2px solid currentColor;
    border-radius: 1px;
  }

  .agent {
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    margin: 0 auto;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: var(--accent);
    color: var(--accent-contrast);
    transition:
      background-color var(--transition),
      scale 150ms ease-out;
    -webkit-tap-highlight-color: transparent;
  }

  .agent[aria-current='page'] {
    background: var(--band);
    color: var(--on-band);
  }

  .agent:active {
    scale: 0.97;
  }

  @media (prefers-reduced-motion: reduce) {
    .agent:active {
      scale: 1;
    }
  }
</style>
