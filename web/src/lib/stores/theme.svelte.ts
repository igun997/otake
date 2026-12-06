import { readStorage, removeStorage, writeStorage } from '../storage';

/** What is rendered. */
export type Theme = 'dark' | 'light';
/** What the user chose: `system` follows the operating system and stores nothing. */
export type ThemeChoice = 'system' | Theme;

const KEY = 'otake.theme';
const systemDark = window.matchMedia('(prefers-color-scheme: dark)');

function stored(): ThemeChoice {
  const value = readStorage(KEY);
  return value === 'light' || value === 'dark' ? value : 'system';
}

/**
 * The color scheme. CSS reads it from `color-scheme` alone (styles/theme.css): the choice
 * is written to <meta name="color-scheme">, which boot.js already set before the first paint.
 */
class ThemeStore {
  choice = $state<ThemeChoice>(stored());
  #systemDark = $state(systemDark.matches);

  constructor() {
    this.#apply();
    systemDark.addEventListener('change', (event) => {
      this.#systemDark = event.matches;
    });
    // Another window of the app changed it.
    window.addEventListener('storage', (event) => {
      if (event.key !== KEY) return;
      this.choice = stored();
      this.#apply();
    });
  }

  /** The scheme on screen; canvases and diagrams, which CSS cannot restyle, redraw from it. */
  get value(): Theme {
    if (this.choice !== 'system') return this.choice;
    return this.#systemDark ? 'dark' : 'light';
  }

  set(choice: ThemeChoice): void {
    this.choice = choice;
    if (choice === 'system') removeStorage(KEY);
    else writeStorage(KEY, choice);
    this.#apply();
  }

  /** To the opposite of what is on screen. Landing on the system's own scheme unpins. */
  toggle(): void {
    const target: Theme = this.value === 'dark' ? 'light' : 'dark';
    const system: Theme = this.#systemDark ? 'dark' : 'light';
    this.set(target === system ? 'system' : target);
  }

  #apply(): void {
    const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
    if (meta) meta.content = this.choice === 'system' ? 'light dark' : this.choice;
  }
}

export const theme = new ThemeStore();
