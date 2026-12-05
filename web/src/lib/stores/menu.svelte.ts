export type MenuAction = { label: string; run: () => void; danger?: boolean; disabled?: boolean };
export type MenuEntry = MenuAction | 'separator';

export type MenuRequest = { x: number; y: number; items: MenuEntry[]; returnFocus: HTMLElement | null };

/** One context menu for the whole app, opened at a point (mouse or keyboard). */
class MenuStore {
  request = $state<MenuRequest | null>(null);

  open(x: number, y: number, items: MenuEntry[]): void {
    const active = document.activeElement;
    this.request = { x, y, items, returnFocus: active instanceof HTMLElement ? active : null };
  }

  /** Opens the menu next to an element, for keyboard users (Shift+F10 / Menu key). */
  openAt(el: HTMLElement, items: MenuEntry[]): void {
    const r = el.getBoundingClientRect();
    this.request = { x: r.left + 8, y: r.bottom, items, returnFocus: el };
  }

  close(): void {
    this.request = null;
  }
}

export const menu = new MenuStore();
