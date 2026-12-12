import { api, type Task } from '../api';
import { debounce, errorMessage } from '../util';

/**
 * Everything the agent of the workspace on screen does, did and is going to do: its runs, each
 * with where it stands, and the next time of every schedule. Loaded with the workspace, so that
 * the sidebar can say how many need a person, and again whenever the server tells of a run.
 */
class TasksStore {
  tasks = $state.raw<Task[]>([]);
  loaded = $state(false);
  /** Why they could not be loaded, or "". */
  error = $state('');
  #seq = 0;

  /** How many need a person now. */
  needing = $derived(this.tasks.filter((task) => task.status === 'needs_action').length);

  async load(): Promise<void> {
    const seq = ++this.#seq;
    try {
      const page = await api.tasks();
      if (seq !== this.#seq) return;
      this.tasks = page.tasks;
      this.error = '';
    } catch (err) {
      if (seq === this.#seq) this.error = errorMessage(err);
    } finally {
      if (seq === this.#seq) this.loaded = true;
    }
  }

  /** A run or a schedule changed. One load for a burst of events. */
  stale = debounce(() => void this.load(), 300);

  reset(): void {
    this.#seq++;
    this.tasks = [];
    this.loaded = false;
    this.error = '';
  }
}

export const tasks = new TasksStore();
