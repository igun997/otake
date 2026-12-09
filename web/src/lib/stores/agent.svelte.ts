import { SvelteSet } from 'svelte/reactivity';
import { api, ApiError, type Run } from '../api';
import { errorMessage } from '../util';
import { toasts } from './toasts.svelte';
import { ui } from './ui.svelte';

/**
 * The agent of the workspace on screen: its runs (oldest first), what its composer holds, and
 * the folder it is asked about. The server tells of every change to a run with an `agent`
 * event; this store then fetches that run again.
 */
class AgentStore {
  runs = $state.raw<Run[]>([]);
  /** False when no chat model is set up: the composer then says so. */
  ready = $state(true);
  suggestions = $state.raw<string[]>([]);
  loaded = $state(false);
  /** Why the runs could not be loaded, or "". */
  error = $state('');
  /** What the composer holds: the dock, the sheet and the page share it. */
  draft = $state('');
  /** "" for the whole workspace, else the folder the agent is asked about. */
  scope = $state('');
  /** Incremented to move focus into the composer. */
  focusSeq = $state(0);
  /** A run ended while its conversation was not on screen: the dock says so until it is. */
  news = $state(false);
  /** Runs that came in or changed while this page was open: their parts arrive one by one. */
  fresh = new SvelteSet<string>();
  /** A request is on its way to the server. */
  #sending = $state(false);

  busy = $derived(this.#sending || this.runs.some((run) => run.state === 'running'));
  pinned = $derived(this.runs.filter((run) => run.pinned).reverse());

  async load(): Promise<void> {
    try {
      const state = await api.agent();
      this.runs = state.runs;
      this.ready = state.ready;
      this.suggestions = state.suggestions;
      this.error = '';
    } catch (err) {
      this.error = errorMessage(err);
    } finally {
      this.loaded = true;
    }
  }

  /** Hands the agent a request: the draft of the composer, or `ask`. */
  async run(ask?: string): Promise<boolean> {
    const text = (ask ?? this.draft).trim();
    if (text === '' || this.busy || !this.ready) return false;
    this.#sending = true;
    try {
      const run = await api.agentRun(text, this.scope);
      this.fresh.add(run.id);
      this.put(run);
      if (ask === undefined) this.draft = '';
      return true;
    } catch (err) {
      toasts.error(err);
      return false;
    } finally {
      this.#sending = false;
    }
  }

  /** The server said this run changed. */
  async changed(id: string): Promise<void> {
    try {
      const before = this.runs.find((known) => known.id === id);
      const run = await api.agentRunGet(id);
      // A run that someone else started arrives like one of our own.
      if (!before || run.state === 'running') this.fresh.add(id);
      if (before?.state === 'running' && run.state !== 'running' && !ui.agentShown) this.news = true;
      this.put(run);
    } catch (err) {
      if (err instanceof ApiError && err.status === 404) this.runs = this.runs.filter((run) => run.id !== id);
    }
  }

  /** Does the ticked changes of a run's plan. */
  async apply(id: string, items: number[]): Promise<void> {
    try {
      this.put(await api.agentApply(id, items));
    } catch (err) {
      toasts.error(err);
    }
  }

  async pin(id: string, pinned: boolean): Promise<void> {
    try {
      this.put(await api.agentPin(id, pinned));
    } catch (err) {
      toasts.error(err);
    }
  }

  async remove(id: string): Promise<void> {
    try {
      await api.agentRemove(id);
      this.runs = this.runs.filter((run) => run.id !== id);
    } catch (err) {
      toasts.error(err);
    }
  }

  /** Points the agent at a folder ("" for the whole workspace) and puts the cursor in the composer. */
  ask(scope: string): void {
    this.scope = scope;
    this.focusSeq++;
  }

  reset(): void {
    this.runs = [];
    this.ready = true;
    this.suggestions = [];
    this.loaded = false;
    this.error = '';
    this.draft = '';
    this.news = false;
    this.scope = '';
    this.fresh.clear();
  }

  private put(run: Run): void {
    const at = this.runs.findIndex((known) => known.id === run.id);
    this.runs = at < 0 ? [...this.runs, run] : this.runs.with(at, run);
  }
}

export const agent = new AgentStore();
