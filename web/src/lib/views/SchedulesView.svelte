<script lang="ts">
  // The schedules of the workspace: requests the agent runs by itself. As a calendar of a
  // month, with what runs on each day and what ran, or as a list of the schedules themselves.
  import { CalendarClock, ChevronLeft, ChevronRight, Play, Plus } from '@lucide/svelte';
  import { api, type Schedule, type TaskStatus } from '../api';
  import ScheduleDialog from '../dialogs/ScheduleDialog.svelte';
  import { agent } from '../stores/agent.svelte';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { schedules } from '../stores/schedules.svelte';
  import { session } from '../stores/session.svelte';
  import { tasks } from '../stores/tasks.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { ui } from '../stores/ui.svelte';
  import { formatTime, relativeTime } from '../util';
  import ViewHeader from './ViewHeader.svelte';

  const VIEW_KEY = 'otake.schedules.view';
  type Layout = 'calendar' | 'list';
  let layout = $state<Layout>(localStorage.getItem(VIEW_KEY) === 'list' ? 'list' : 'calendar');

  function show(next: Layout): void {
    layout = next;
    localStorage.setItem(VIEW_KEY, next);
  }

  const WEEKDAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
  const monthName = new Intl.DateTimeFormat(undefined, { month: 'long', year: 'numeric' });
  const dayName = new Intl.DateTimeFormat(undefined, { weekday: 'long', day: 'numeric', month: 'long' });
  // Twenty-four hours, as the schedules themselves say their times.
  const clock = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });

  /** A day of this machine's calendar, as a key. */
  const keyOf = (d: Date): string => `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`;
  const today = new Date();
  /** The first day of the month on screen. */
  let month = $state(new Date(today.getFullYear(), today.getMonth(), 1));
  let picked = $state(keyOf(today));

  /** The days the grid shows: whole weeks from Monday, around the month. */
  const cells = $derived.by(() => {
    const lead = (month.getDay() + 6) % 7;
    const inMonth = new Date(month.getFullYear(), month.getMonth() + 1, 0).getDate();
    const count = Math.ceil((lead + inMonth) / 7) * 7;
    return Array.from({ length: count }, (_, i) => new Date(month.getFullYear(), month.getMonth(), 1 - lead + i));
  });

  $effect(() => {
    const first = cells[0];
    const last = cells.at(-1);
    if (!first || !last) return;
    void schedules.load(first.getTime(), new Date(last.getFullYear(), last.getMonth(), last.getDate() + 1).getTime());
  });
  $effect(() => {
    void tasks.load();
    return () => schedules.leave();
  });

  type Entry = { at: number; title: string; schedule: string; run: string | null; status: TaskStatus };
  const STATUS: Record<TaskStatus, { label: string; tone: string }> = {
    scheduled: { label: 'Scheduled', tone: '' },
    running: { label: 'Running', tone: 'chip-accent' },
    needs_action: { label: 'Needs action', tone: 'chip-warn' },
    done: { label: 'Done', tone: 'chip-ok' },
    failed: { label: 'Failed', tone: 'chip-danger' },
  };

  /** What runs and what ran, by day: the times to come of every schedule, and the runs schedules started. */
  const byDay = $derived.by(() => {
    const titles = new Map(schedules.all.map((schedule) => [schedule.id, schedule.title]));
    const entries: Entry[] = [];
    for (const due of schedules.page?.occurrences ?? []) {
      entries.push({ at: due.at, title: titles.get(due.schedule) ?? 'Schedule', schedule: due.schedule, run: null, status: 'scheduled' });
    }
    for (const task of tasks.tasks) {
      if (task.kind !== 'run' || !task.schedule) continue;
      entries.push({ at: task.at, title: task.schedule.title, schedule: task.schedule.schedule, run: task.id, status: task.status });
    }
    entries.sort((a, b) => a.at - b.at);
    const days = new Map<string, Entry[]>();
    for (const entry of entries) {
      const key = keyOf(new Date(entry.at));
      const list = days.get(key);
      if (list) list.push(entry);
      else days.set(key, [entry]);
    }
    return days;
  });

  const pickedDay = $derived(cells.find((cell) => keyOf(cell) === picked) ?? null);
  const pickedEntries = $derived(byDay.get(picked) ?? []);

  function move(by: number): void {
    month = new Date(month.getFullYear(), month.getMonth() + by, 1);
  }

  function toToday(): void {
    month = new Date(today.getFullYear(), today.getMonth(), 1);
    picked = keyOf(today);
  }

  function openEntry(entry: Entry): void {
    if (entry.run) {
      agent.spot = entry.run;
      ui.go('agent');
    } else {
      schedules.open(entry.schedule);
    }
  }

  /** What a schedule's runs may do by themselves, in a few words each. */
  function allowed(schedule: Schedule): string[] {
    const grants = schedule.grants;
    const out: string[] = [];
    if (grants.changes) out.push('Changes files');
    if (grants.browser) out.push('Uses the browser');
    for (const name of grants.secrets) out.push(`Signs in with ${name}`);
    for (const id of grants.plugins) out.push(pluginsStore.items.find((plugin) => plugin.id === id)?.name ?? id);
    return out;
  }

  let busy = $state<string | null>(null);

  async function act(id: string, what: () => Promise<unknown>): Promise<void> {
    if (busy !== null) return;
    busy = id;
    try {
      await what();
      schedules.stale();
    } catch (err) {
      toasts.error(err);
    } finally {
      busy = null;
    }
  }

  async function runNow(schedule: Schedule): Promise<void> {
    await act(schedule.id, async () => {
      const run = await api.scheduleRun(schedule.id);
      agent.spot = run.id;
      ui.go('agent');
    });
  }
</script>

<div class="schedules-page">
  <ViewHeader>
    {#snippet title()}Schedules{/snippet}
    {#snippet actions()}
      <div class="segmented" role="group" aria-label="How the schedules are shown">
        <label class="segment">
          <input type="radio" name="schedules-layout" checked={layout === 'calendar'} onchange={() => show('calendar')} />
          Calendar
        </label>
        <label class="segment">
          <input type="radio" name="schedules-layout" checked={layout === 'list'} onchange={() => show('list')} />
          List
        </label>
      </div>
    {/snippet}
  </ViewHeader>

  <div class="body">
    <header class="intro">
      <div>
        <h1>Schedules</h1>
        <p class="muted">Requests the agent runs by itself, at the times you set.</p>
      </div>
      {#if session.canWrite}
        <button type="button" class="btn btn-primary" disabled={!schedules.page} onclick={() => (schedules.editing = 'new')}>
          <Plus size={16} aria-hidden="true" /> New schedule
        </button>
      {/if}
    </header>

    {#if schedules.error}
      <p class="notice notice-error" role="alert">{schedules.error}</p>
    {:else if !schedules.page}
      <p class="muted" role="status"><span class="spinner"></span> Loading…</p>
    {:else if layout === 'calendar'}
      <div class="calendar-area">
        <section class="calendar" aria-label="Calendar">
          <div class="month-bar">
            <h2 aria-live="polite">{monthName.format(month)}</h2>
            <div class="month-nav">
              <button type="button" class="btn btn-sm" onclick={toToday}>Today</button>
              <button type="button" class="icon-btn" aria-label="Month before" title="Month before" onclick={() => move(-1)}>
                <ChevronLeft size={18} aria-hidden="true" />
              </button>
              <button type="button" class="icon-btn" aria-label="Month after" title="Month after" onclick={() => move(1)}>
                <ChevronRight size={18} aria-hidden="true" />
              </button>
            </div>
          </div>
          <div class="grid" role="grid" aria-label={monthName.format(month)}>
            <div class="week head" role="row">
              {#each WEEKDAYS as name (name)}
                <span role="columnheader">{name}</span>
              {/each}
            </div>
            {#each { length: cells.length / 7 } as _, week (week)}
              <div class="week" role="row">
                {#each cells.slice(week * 7, week * 7 + 7) as cell (cell.getTime())}
                  {@const key = keyOf(cell)}
                  {@const entries = byDay.get(key) ?? []}
                  <div role="gridcell" class="cell-wrap">
                    <button
                      type="button"
                      class="cell"
                      class:outside={cell.getMonth() !== month.getMonth()}
                      class:today={key === keyOf(today)}
                      aria-pressed={key === picked}
                      aria-label="{dayName.format(cell)}, {entries.length} {entries.length === 1 ? 'run' : 'runs'}"
                      onclick={() => (picked = key)}
                    >
                      <span class="date">{cell.getDate()}</span>
                      <span class="entries" aria-hidden="true">
                        {#each entries.slice(0, 2) as entry (entry.at + entry.schedule)}
                          <span class="entry {entry.status}">
                            <span class="dot"></span>
                            <span class="entry-text">{clock.format(entry.at)} {entry.title}</span>
                          </span>
                        {/each}
                        {#if entries.length > 2}
                          <span class="more">{entries.length - 2} more</span>
                        {/if}
                      </span>
                    </button>
                  </div>
                {/each}
              </div>
            {/each}
          </div>
        </section>

        <section class="day card" aria-labelledby="day-title">
          <h2 id="day-title">{pickedDay ? dayName.format(pickedDay) : 'Pick a day'}</h2>
          {#if pickedEntries.length === 0}
            <p class="muted">Nothing runs on this day.</p>
          {:else}
            <ul class="day-list">
              {#each pickedEntries as entry (entry.at + entry.schedule)}
                <li>
                  <button type="button" class="day-entry" onclick={() => openEntry(entry)}>
                    <span class="time">{clock.format(entry.at)}</span>
                    <span class="day-title">{entry.title}</span>
                    <span class="chip {STATUS[entry.status].tone}">{STATUS[entry.status].label}</span>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        </section>
      </div>
      {#if schedules.all.length === 0}
        <p class="muted">No schedule yet. Make one here, or ask the agent: "Every Monday at 8, write a summary of last week."</p>
      {/if}
    {:else if schedules.all.length === 0}
      <div class="card none">
        <p>No schedule yet.</p>
        <p class="muted">
          Make one here, or ask the agent in plain words: "Every Monday at 8, write a summary of last week."
        </p>
      </div>
    {:else}
      <ul class="card list">
        {#each schedules.all as schedule (schedule.id)}
          {@const may = allowed(schedule)}
          <li class="schedule" class:off={!schedule.enabled}>
            <div class="schedule-main">
              <button type="button" class="schedule-title" onclick={() => (schedules.editing = schedule)}>
                {schedule.title}
              </button>
              <p class="schedule-when"><CalendarClock size={14} aria-hidden="true" /> {schedule.text}</p>
              <p class="schedule-meta">
                {#if !schedule.enabled}
                  Switched off
                {:else if schedule.next}
                  <span title={formatTime(schedule.next)}>Next {relativeTime(schedule.next)}</span>
                {:else}
                  Runs no more
                {/if}
                {#if schedule.last}
                  · <span title={formatTime(schedule.last)}>last ran {relativeTime(schedule.last)}</span>
                {/if}
                {#if schedule.by_agent}· made by the agent{schedule.by ? ` for ${schedule.by.name}` : ''}{:else if schedule.by}· by {schedule.by.name}{/if}
              </p>
              <p class="schedule-may">
                {#if may.length === 0}
                  <span class="chip">Reads and answers only</span>
                {:else}
                  {#each may as text (text)}<span class="chip chip-accent">{text}</span>{/each}
                {/if}
              </p>
              {#if schedule.note}
                <p class="notice notice-warn" role="note">{schedule.note}</p>
              {/if}
            </div>
            {#if session.canWrite}
              <div class="schedule-actions">
                <label class="on" title={schedule.enabled ? 'Switch off' : 'Switch on'}>
                  <span class="switch">
                    <input
                      type="checkbox"
                      checked={schedule.enabled}
                      disabled={busy !== null}
                      aria-label="{schedule.title} runs"
                      onchange={(event) => {
                        const enabled = event.currentTarget.checked;
                        void act(schedule.id, () => api.scheduleUpdate(schedule.id, { enabled }));
                      }}
                    />
                  </span>
                </label>
                <button type="button" class="btn btn-sm" disabled={busy !== null || agent.busy} onclick={() => runNow(schedule)}>
                  <Play size={14} aria-hidden="true" /> Run now
                </button>
                <button type="button" class="btn btn-sm btn-ghost" onclick={() => (schedules.editing = schedule)}>Change</button>
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</div>

{#if schedules.editing !== null && schedules.page}
  {#key schedules.editing === 'new' ? 'new' : schedules.editing.id}
    <ScheduleDialog
      schedule={schedules.editing === 'new' ? null : schedules.editing}
      page={schedules.page}
      onclose={() => (schedules.editing = null)}
    />
  {/key}
{/if}

<style>
  .schedules-page {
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

  .intro {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: 12px;
  }

  .intro h1 {
    font-size: 24px;
    letter-spacing: -0.01em;
  }

  .intro p {
    margin: 4px 0 0;
  }

  .calendar-area {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(240px, 300px);
    gap: 16px;
    align-items: start;
  }

  .calendar {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  .month-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .month-bar h2,
  .day h2 {
    font-size: 16px;
    font-weight: 600;
  }

  .month-nav {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .grid {
    display: flex;
    flex-direction: column;
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    overflow: hidden;
  }

  .week {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
  }

  .week + .week {
    border-top: 1px solid var(--border);
  }

  .week.head span {
    padding: 6px 8px;
    color: var(--text-muted);
    font-size: 12px;
    font-weight: 500;
  }

  .cell-wrap {
    min-width: 0;
  }

  .cell-wrap + .cell-wrap {
    border-inline-start: 1px solid var(--border);
  }

  .cell {
    display: flex;
    flex-direction: column;
    gap: 4px;
    width: 100%;
    min-height: 92px;
    padding: 6px;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    text-align: start;
    cursor: pointer;
  }

  .cell:hover {
    background: var(--bg-hover);
  }

  .cell[aria-pressed='true'] {
    background: var(--accent-soft);
  }

  .cell:focus-visible {
    outline: 2px solid var(--focus);
    outline-offset: -2px;
  }

  .cell.outside .date {
    color: var(--text-faint);
  }

  .date {
    display: inline-grid;
    align-self: flex-start;
    place-items: center;
    min-width: 24px;
    height: 24px;
    padding: 0 4px;
    border-radius: 999px;
    font-size: 13px;
  }

  .cell.today .date {
    background: var(--accent);
    color: var(--accent-contrast);
    font-weight: 600;
  }

  .entries {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .entry {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    font-size: 12px;
  }

  .entry-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
  }

  .entry.done .dot {
    background: var(--ok);
  }

  .entry.failed .dot {
    background: var(--danger);
  }

  .entry.needs_action .dot {
    background: var(--warn);
  }

  .more {
    color: var(--text-muted);
    font-size: 12px;
  }

  .day {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 16px;
  }

  .day p {
    margin: 0;
  }

  .day-list,
  .list {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .day-entry {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-height: 40px;
    padding: 6px 8px;
    margin-inline: -8px;
    border: 0;
    border-radius: var(--radius);
    background: none;
    color: var(--text);
    font: inherit;
    text-align: start;
    cursor: pointer;
  }

  .day-entry:hover {
    background: var(--bg-hover);
  }

  .time {
    color: var(--text-muted);
    font-size: 13px;
    font-variant-numeric: tabular-nums;
  }

  .day-title {
    overflow-wrap: anywhere;
  }

  .schedule {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 14px 16px;
  }

  .schedule + .schedule {
    border-top: 1px solid var(--border);
  }

  .schedule-main {
    display: flex;
    flex: 1 1 280px;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }

  .schedule-main p {
    margin: 0;
  }

  .schedule-title {
    align-self: flex-start;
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

  .schedule-title:hover {
    text-decoration: underline;
  }

  .schedule.off .schedule-title,
  .schedule.off .schedule-when {
    color: var(--text-muted);
  }

  .schedule-when {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 14px;
  }

  .schedule-meta {
    color: var(--text-muted);
    font-size: 12px;
  }

  .schedule-may {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-top: 2px;
  }

  .schedule-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .on {
    display: inline-flex;
    align-items: center;
    min-height: 28px;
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

  /* A narrow window: the day's runs go under the calendar, and a day shows marks, not words. */
  @media (max-width: 900px) {
    .calendar-area {
      grid-template-columns: minmax(0, 1fr);
    }
  }

  @media (max-width: 720px) {
    .body {
      padding: 16px;
    }

    .cell {
      align-items: center;
      min-height: 56px;
      padding: 4px 2px;
    }

    .entries {
      flex-direction: row;
      justify-content: center;
      gap: 3px;
    }

    .entry-text,
    .more {
      display: none;
    }
  }
</style>
