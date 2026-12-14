import { SvelteSet } from "svelte/reactivity";
import { api, ApiError, type PluginAgent, type Run } from "../api";
import { uploadEntries } from "../actions";
import { errorMessage } from "../util";
import { toasts } from "./toasts.svelte";
import { ui } from "./ui.svelte";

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
  /** The agents plugins bring to this workspace. */
  agents = $state.raw<PluginAgent[]>([]);
  /** The agent the composer talks to: "" for the workspace's own, else the id of a plugin's. */
  who = $state("");
  loaded = $state(false);
  /** Why the runs could not be loaded, or "". */
  error = $state("");
  /** What the composer holds: the dock, the sheet and the page share it. */
  draft = $state("");
  /** "" for the whole workspace, else the folder the agent is asked about. */
  scope = $state("");
  /** Incremented to move focus into the composer. */
  focusSeq = $state(0);
  /** A run ended while its conversation was not on screen: the dock says so until it is. */
  news = $state(false);
  /** Runs that came in or changed while this page was open: their parts arrive one by one. */
  fresh = new SvelteSet<string>();
  /** A run to bring into sight when the conversation is next on screen. */
  spot = $state<string | null>(null);
  /** A request is on its way to the server. */
  #sending = $state(false);
  /** Files picked for the next request: `path` is empty while one is still being sent to the workspace. */
  attached = $state.raw<{ key: number; name: string; path: string }[]>([]);
  #nextKey = 0;

  busy = $derived(
    this.#sending || this.runs.some((run) => run.state === "running"),
  );
  /** The agent of a plugin the composer talks to, when it talks to one. */
  guest = $derived(this.agents.find((agent) => agent.id === this.who));
  /** The runs of the agent the composer talks to: each agent has its own thread. */
  thread = $derived(this.runs.filter((run) => (run.agent ?? "") === this.who));
  /** Requests to start from, for the agent the composer talks to. */
  picks = $derived(this.guest ? this.guest.suggestions : this.suggestions);
  pinned = $derived(this.runs.filter((run) => run.pinned).reverse());

  async load(): Promise<void> {
    try {
      const state = await api.agent();
      this.runs = state.runs;
      this.ready = state.ready;
      this.suggestions = state.suggestions;
      this.agents = state.agents ?? [];
      // An agent whose plugin was switched off is no longer there to talk to.
      if (!this.agents.some((agent) => agent.id === this.who)) this.who = "";
      this.error = "";
    } catch (err) {
      this.error = errorMessage(err);
    } finally {
      this.loaded = true;
    }
  }

  /** Puts the picked files in the workspace; the agent is told of them with the next request. */
  async attach(files: File[]): Promise<void> {
    const picked = files.map((file) => ({
      key: this.#nextKey++,
      name: file.name,
      path: "",
    }));
    this.attached = [...this.attached, ...picked];
    const stored = await Promise.all(
      files.map((file) => uploadEntries([file])),
    );
    const paths = new Map(
      picked.map((item, index) => [item.key, stored[index]?.[0]?.path ?? ""]),
    );
    // A file that did not arrive (too large, refused) is dropped: the uploads list says why.
    this.attached = this.attached
      .map((item) =>
        paths.has(item.key)
          ? { ...item, path: paths.get(item.key) ?? "" }
          : item,
      )
      .filter((item) => item.path !== "" || !paths.has(item.key));
  }

  detach(key: number): void {
    this.attached = this.attached.filter((item) => item.key !== key);
  }

  /** Whether a picked file is still on its way to the workspace. */
  sending = $derived(this.attached.some((item) => item.path === ""));

  /**
   * Hands the agent a request: the draft of the composer with the files picked for it, or `ask`
   * with the files `sent` names.
   */
  async run(ask?: string, sent: string[] = []): Promise<boolean> {
    const text = (ask ?? this.draft).trim();
    if (text === "" || this.busy || !this.ready || this.sending) return false;
    this.#sending = true;
    try {
      const attachments =
        ask === undefined ? this.attached.map((item) => item.path) : sent;
      const run = await api.agentRun(text, this.scope, attachments, this.who);
      this.fresh.add(run.id);
      this.put(run);
      if (ask === undefined) {
        this.draft = "";
        this.attached = [];
      }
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
      if (!before || run.state === "running") this.fresh.add(id);
      if (
        before?.state === "running" &&
        run.state !== "running" &&
        !ui.agentShown
      )
        this.news = true;
      this.put(run);
    } catch (err) {
      if (err instanceof ApiError && err.status === 404)
        this.runs = this.runs.filter((run) => run.id !== id);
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

  /** Nothing more is wanted of what the run left to do. */
  async dismiss(id: string): Promise<void> {
    try {
      this.put(await api.agentDismiss(id));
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
    this.error = "";
    this.draft = "";
    this.news = false;
    this.scope = "";
    this.fresh.clear();
  }

  private put(run: Run): void {
    const at = this.runs.findIndex((known) => known.id === run.id);
    this.runs = at < 0 ? [...this.runs, run] : this.runs.with(at, run);
  }
}

export const agent = new AgentStore();
