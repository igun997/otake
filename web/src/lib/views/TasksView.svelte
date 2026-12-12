<script lang="ts">
  // Everything the agent does, did and is going to do, with where each stands: as a board with
  // a column per status, or as one list. What needs a person comes first in both.
  import { CalendarClock } from '@lucide/svelte';
  import { api, type Task, type TaskStatus } from '../api';
  import { agent } from '../stores/agent.svelte';
  import { schedules } from '../stores/schedules.svelte';
  import { session } from '../stores/session.svelte';
  import { tasks } from '../stores/tasks.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import { formatTime, relativeTime } from '../util';
  import ViewHeader from './ViewHeader.svelte';

  const STATUSES: { id: TaskStatus; label: string; tone: string; empty: string }[] = [
    { id: 'needs_action', label: 'Needs action', tone: 'chip-warn', empty: 'Nothing waits for you.' },
    { id: 'running', label: 'Running', tone: 'chip-accent', empty: 'Nothing runs now.' },
    { id: 'scheduled', label: 'Scheduled', tone: '', empty: 'No schedule has a time to come.' },
    { id: 'done', label: 'Done', tone: 'chip-ok', empty: 'Nothing is done yet.' },
    { id: 'failed', label: 'Failed', tone: 'chip-danger', empty: 'Nothing failed.' },
  ];
  const STATUS = new Map(STATUSES.map((status) => [status.id, status]));
  /** Cards a column shows before it is asked for the rest. */
  const COLUMN_FIRST = 12;

  const VIEW_KEY = 'otake.tasks.view';
  type Layout = 'board' | 'list';
  // A phone has no room for five columns side by side: it starts on the list.
  let layout = $state<Layout>(
    localStorage.getItem(VIEW_KEY) === 'list' || (localStorage.getItem(VIEW_KEY) === null && viewport.compact) ? 'list' : 'board',
  );
  /** The status the list is narrowed to, or all of them. */
  let only = $state<TaskStatus | 'all'>('all');
  /** Columns shown whole. */
  let whole = $state<TaskStatus[]>([]);
  let busy = $state<string | null>(null);

  $effect(() => {
    void tasks.load();
  });

  function show(next: Layout): void {
    layout = next;
    localStorage.setItem(VIEW_KEY, next);
  }

  const columns = $derived(
    STATUSES.map((status) => ({ ...status, tasks: tasks.tasks.filter((task) => task.status === status.id) })),
  );
  const listed = $derived(only === 'all' ? columns.flatMap((column) => column.tasks) : tasks.tasks.filter((task) => task.status === only));

  function open(task: Task): void {
    if (task.kind === 'schedule' && task.schedule) {
      schedules.open(task.schedule.schedule);
      ui.go('schedules');
      return;
    }
    agent.spot = task.id;
    ui.go('agent');
  }

  async function act(task: Task, what: () => Promise<unknown>): Promise<void> {
    if (busy !== null) return;
    busy = task.id;
    try {
      await what();
      await tasks.load();
    } catch (err) {
      toasts.error(err);
    } finally {
      busy = null;
    }
  }

  /** When it started or is due, and who or what started it. */
  function about(task: Task): string {
    const when = task.kind === 'schedule' ? `Due ${relativeTime(task.at)}` : relativeTime(task.at);
    const who = task.schedule ? '' : (task.by?.name ?? '');
    return who ? `${when} · ${who}` : when;
  }
</script>

{#snippet card(task: Task, chip: boolean)}
  {@const status = STATUS.get(task.status)}
  <article class="task" aria-label={task.title}>
    <div class="task-head">
      <button type="button" class="task-title" onclick={() => open(task)}>{task.title || task.ask}</button>
      {#if chip && status}<span class="chip {status.tone}">{status.label}</span>{/if}
    </div>
    <p class="task-meta" title={formatTime(task.at)}>{about(task)}</p>
    {#if task.schedule}
      <p class="task-meta from">
        <CalendarClock size={13} aria-hidden="true" />
        <span>{task.kind === 'schedule' && task.when ? task.when : task.schedule.title}</span>
      </p>
    {/if}
    {#if task.question}
      <p class="task-says">{task.question.text}</p>
    {:else if task.error}
      <p class="task-says bad">{task.error}</p>
    {:else if task.needs}
      <p class="task-says">{task.needs}</p>
    {/if}
    {#if task.status === 'needs_action'}
      <div class="task-actions">
        {#if task.question}
          {#if session.admin}
            <button
              type="button"
              class="btn btn-sm btn-primary"
              disabled={busy !== null}
              onclick={() => act(task, () => api.agentAnswer(task.id, true))}
            >
              Allow
            </button>
            <button
              type="button"
              class="btn btn-sm"
              disabled={busy !== null}
              onclick={() => act(task, () => api.agentAnswer(task.id, false))}
            >
              Do not allow
            </button>
          {:else}
            <span class="task-meta">An admin has to answer.</span>
          {/if}
        {:else}
          {#if task.changes > 0}
            <button type="button" class="btn btn-sm btn-primary" onclick={() => open(task)}>
              Review {task.changes} {task.changes === 1 ? 'change' : 'changes'}
            </button>
          {/if}
          {#if session.canWrite}
            <button
              type="button"
              class="btn btn-sm btn-ghost"
              disabled={busy !== null}
              onclick={() => act(task, () => api.agentDismiss(task.id))}
            >
              {task.changes > 0 ? 'Leave them' : 'I have seen it'}
            </button>
          {/if}
        {/if}
      </div>
    {/if}
  </article>
{/snippet}

<div class="tasks-page">
  <ViewHeader>
    {#snippet title()}Tasks{/snippet}
    {#snippet actions()}
      <div class="segmented" role="group" aria-label="How the tasks are shown">
        <label class="segment">
          <input type="radio" name="tasks-layout" checked={layout === 'board'} onchange={() => show('board')} />
          Board
        </label>
        <label class="segment">
          <input type="radio" name="tasks-layout" checked={layout === 'list'} onchange={() => show('list')} />
          List
        </label>
      </div>
    {/snippet}
  </ViewHeader>

  <div class="body">
    <header class="intro">
      <h1>Tasks</h1>
      <p class="muted">What the agent was asked to do, by a person or by a schedule, and where each stands.</p>
    </header>

    {#if tasks.error}
      <p class="notice notice-error" role="alert">{tasks.error}</p>
    {:else if !tasks.loaded}
      <p class="muted" role="status"><span class="spinner"></span> Loading…</p>
    {:else if tasks.tasks.length === 0}
      <div class="card none">
        <p>No tasks yet.</p>
        <p class="muted">Ask the agent for something, or make a schedule, and it shows here.</p>
        <div class="none-actions">
          <button type="button" class="btn" onclick={() => ui.go('agent')}>Open the agent</button>
          <button type="button" class="btn btn-ghost" onclick={() => ui.go('schedules')}>Schedules</button>
        </div>
      </div>
    {:else if layout === 'board'}
      <div class="board">
        {#each columns as column (column.id)}
          {@const shown = whole.includes(column.id) ? column.tasks : column.tasks.slice(0, COLUMN_FIRST)}
          <section class="column" aria-labelledby="col-{column.id}">
            <h2 id="col-{column.id}">
              <span>{column.label}</span>
              <span class="num">{column.tasks.length}</span>
            </h2>
            {#if column.tasks.length === 0}
              <p class="column-empty">{column.empty}</p>
            {:else}
              <ul class="cards">
                {#each shown as task (task.id)}
                  <li>{@render card(task, false)}</li>
                {/each}
              </ul>
              {#if shown.length < column.tasks.length}
                <button type="button" class="btn btn-sm btn-ghost" onclick={() => (whole = [...whole, column.id])}>
                  Show all {column.tasks.length}
                </button>
              {/if}
            {/if}
          </section>
        {/each}
      </div>
    {:else}
      <div class="filters" role="group" aria-label="Status">
        <button type="button" class="filter" aria-pressed={only === 'all'} onclick={() => (only = 'all')}>
          All <span class="num">{tasks.tasks.length}</span>
        </button>
        {#each columns as column (column.id)}
          <button type="button" class="filter" aria-pressed={only === column.id} onclick={() => (only = column.id)}>
            {column.label} <span class="num">{column.tasks.length}</span>
          </button>
        {/each}
      </div>
      {#if listed.length === 0}
        <p class="muted">{STATUS.get(only === 'all' ? 'done' : only)?.empty}</p>
      {:else}
        <ul class="card list">
          {#each listed as task (task.id)}
            <li>{@render card(task, true)}</li>
          {/each}
        </ul>
      {/if}
    {/if}
  </div>
</div>

<style>
  .tasks-page {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .body {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 16px;
    overflow-y: auto;
    padding: 24px;
  }

  .intro h1 {
    font-size: 24px;
    letter-spacing: -0.01em;
  }

  .intro p {
    margin: 4px 0 0;
  }

  /* Five columns side by side where there is room; where there is not, they are scrolled sideways. */
  .board {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(196px, 1fr);
    gap: 12px;
    align-items: start;
    overflow-x: auto;
    padding-bottom: 8px;
    scroll-snap-type: x proximity;
  }

  .column {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
    padding: 10px;
    border-radius: var(--radius-xl);
    background: var(--bg-sunken);
    scroll-snap-align: start;
  }

  .column h2 {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 2px 4px;
    font-size: 13px;
    font-weight: 600;
  }

  .column h2 .num {
    color: var(--text-muted);
    font-weight: 400;
  }

  .column-empty {
    margin: 0;
    padding: 4px;
    color: var(--text-muted);
    font-size: 13px;
  }

  .cards,
  .list {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .cards {
    gap: 8px;
  }

  .cards .task {
    padding: 10px 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--bg-elev);
  }

  .list > li + li {
    border-top: 1px solid var(--border);
  }

  .list .task {
    padding: 12px 16px;
  }

  .task {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .task-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }

  .task-title {
    min-width: 0;
    padding: 0;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    font-weight: 600;
    text-align: start;
    overflow-wrap: anywhere;
    cursor: pointer;
  }

  .task-title:hover {
    text-decoration: underline;
  }

  .task-meta {
    margin: 0;
    color: var(--text-muted);
    font-size: 12px;
  }

  .task-meta.from {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
  }

  .task-meta.from span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .task-says {
    margin: 2px 0 0;
    font-size: 13px;
    overflow-wrap: anywhere;
  }

  .task-says.bad {
    color: var(--danger);
  }

  .task-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-top: 6px;
  }

  .filters {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .filter {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 30px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: 999px;
    background: none;
    color: var(--text-muted);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }

  .filter:hover {
    background: var(--bg-hover);
    color: var(--text);
  }

  .filter[aria-pressed='true'] {
    border-color: transparent;
    background: var(--accent-soft);
    color: var(--text);
  }

  .filter .num {
    color: var(--text-muted);
  }

  .none {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-width: 520px;
    padding: 20px;
  }

  .none p {
    margin: 0;
  }

  .none-actions {
    display: flex;
    gap: 8px;
    margin-top: 12px;
  }

  @media (max-width: 720px) {
    .body {
      padding: 16px;
    }

    .board {
      grid-auto-columns: minmax(78%, 1fr);
    }
  }
</style>
