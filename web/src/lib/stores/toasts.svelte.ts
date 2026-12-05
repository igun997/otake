import { errorMessage } from '../util';

export type ToastKind = 'info' | 'ok' | 'error';
export type Toast = { id: number; message: string; kind: ToastKind };

class ToastStore {
  items = $state<Toast[]>([]);
  #next = 1;

  show(message: string, kind: ToastKind = 'info'): void {
    const id = this.#next++;
    this.items = [...this.items, { id, message, kind }];
    window.setTimeout(() => this.dismiss(id), kind === 'error' ? 7000 : 3500);
  }

  error(err: unknown): void {
    this.show(errorMessage(err), 'error');
  }

  dismiss(id: number): void {
    this.items = this.items.filter((t) => t.id !== id);
  }
}

export const toasts = new ToastStore();
