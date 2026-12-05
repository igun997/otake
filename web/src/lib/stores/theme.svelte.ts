import { readStorage, writeStorage } from '../storage';

export type Theme = 'dark' | 'light';
const KEY = 'otake.theme';

class ThemeStore {
  value = $state<Theme>('dark');

  constructor() {
    this.apply(readStorage(KEY) === 'light' ? 'light' : 'dark');
  }

  set(theme: Theme): void {
    this.apply(theme);
    writeStorage(KEY, theme);
  }

  toggle(): void {
    this.set(this.value === 'dark' ? 'light' : 'dark');
  }

  private apply(theme: Theme): void {
    this.value = theme;
    document.documentElement.dataset.theme = theme;
  }
}

export const theme = new ThemeStore();
