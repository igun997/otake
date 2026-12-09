/**
 * The modal dialogs that are open, in the order they opened. The last one is the one the person
 * is in: everything outside it takes no input and is not read out, so that dialog is where a
 * message must be shown (ui/Modal.svelte).
 */
class Modals {
  #open = $state<symbol[]>([]);

  get top(): symbol | undefined {
    return this.#open.at(-1);
  }

  opened(id: symbol): void {
    if (!this.#open.includes(id)) this.#open = [...this.#open, id];
  }

  closed(id: symbol): void {
    if (this.#open.includes(id)) this.#open = this.#open.filter((other) => other !== id);
  }
}

export const modals = new Modals();
