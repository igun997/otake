import { api, type Briefing } from '../api';
import { debounce, errorMessage } from '../util';

/** Home's figures, what waits for a person, and what changed. Loaded while home is on screen. */
class BriefingStore {
  data = $state.raw<Briefing | null>(null);
  /** Why it could not be loaded, or "". */
  error = $state('');
  /** Home is on screen and wants fresh figures. */
  watching = $state(false);
  #seq = 0;

  async load(): Promise<void> {
    const seq = ++this.#seq;
    try {
      const data = await api.briefing();
      if (seq !== this.#seq) return;
      this.data = data;
      this.error = '';
    } catch (err) {
      if (seq === this.#seq) this.error = errorMessage(err);
    }
  }

  /** Something in the workspace changed: the figures may have. One load for a burst of events. */
  stale = debounce(() => {
    if (this.watching) void this.load();
  }, 400);

  reset(): void {
    this.#seq++;
    this.data = null;
    this.error = '';
  }
}

export const briefing = new BriefingStore();
