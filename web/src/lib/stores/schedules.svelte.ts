import { api, type Schedule, type SchedulePage } from '../api';
import { debounce, errorMessage } from '../util';

/**
 * The schedules of the workspace on screen, and the times they run in the span the calendar
 * shows. Loaded when the page of schedules asks, and again when the server tells of a change.
 */
class SchedulesStore {
  page = $state.raw<SchedulePage | null>(null);
  /** Why they could not be loaded, or "". */
  error = $state('');
  /** The schedule whose form is open, `new` for a fresh one, or null. */
  editing = $state<Schedule | 'new' | null>(null);
  /** A schedule to open as soon as the list is here: asked for from another page. */
  #wanted: string | null = null;
  /** The span asked for last, unix ms. */
  #span: [number, number] | null = null;
  #seq = 0;

  get all(): Schedule[] {
    return this.page?.schedules ?? [];
  }

  /** Loads the schedules and what runs between `from` and `to` (unix ms). */
  async load(from: number, to: number): Promise<void> {
    this.#span = [from, to];
    const seq = ++this.#seq;
    try {
      const page = await api.schedules(from, to);
      if (seq !== this.#seq) return;
      this.page = page;
      this.error = '';
      if (this.#wanted !== null) {
        this.editing = page.schedules.find((schedule) => schedule.id === this.#wanted) ?? null;
        this.#wanted = null;
      }
    } catch (err) {
      if (seq === this.#seq) this.error = errorMessage(err);
    }
  }

  /** A schedule or a run changed: the span on screen is asked for again. Nothing is on screen: nothing is asked. */
  stale = debounce(() => {
    if (this.#span) void this.load(...this.#span);
  }, 300);

  /** Opens the form of a schedule, now or when the list arrives. */
  open(id: string): void {
    const found = this.all.find((schedule) => schedule.id === id);
    if (found) this.editing = found;
    else this.#wanted = id;
  }

  /** The page of schedules left the screen. */
  leave(): void {
    this.#span = null;
  }

  reset(): void {
    this.#seq++;
    this.page = null;
    this.error = '';
    this.editing = null;
    this.#wanted = null;
    this.#span = null;
  }
}

export const schedules = new SchedulesStore();
