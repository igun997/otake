<script lang="ts">
  // The form of a schedule: what the agent is asked, when, and what its runs may do with no
  // person there. What it is not allowed is not done: the run stops and waits under Tasks.
  import { api, type Grants, type Schedule, type ScheduleDraft, type SchedulePage, type When } from '../api';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { prompts } from '../stores/prompts.svelte';
  import { schedules } from '../stores/schedules.svelte';
  import { session } from '../stores/session.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import Modal from '../ui/Modal.svelte';
  import { errorMessage } from '../util';

  let { schedule, page, onclose }: { schedule: Schedule | null; page: SchedulePage; onclose: () => void } = $props();

  const DAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'];
  const UNITS = [
    { id: 'minutes', label: 'minutes', minutes: 1 },
    { id: 'hours', label: 'hours', minutes: 60 },
    { id: 'days', label: 'days', minutes: 1440 },
  ] as const;
  type Unit = (typeof UNITS)[number]['id'];

  const pad = (n: number): string => String(n).padStart(2, '0');
  /** A moment as the value of a date and time control: the fields of this machine's clock. */
  function controlValue(ms: number): string {
    const d = new Date(ms);
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
  }

  // The form starts from the schedule being changed, or from "every day at eight".
  // svelte-ignore state_referenced_locally
  const from = schedule?.when ?? ({ kind: 'daily', time: '08:00' } satisfies When);
  // svelte-ignore state_referenced_locally
  let title = $state(schedule?.title ?? '');
  // svelte-ignore state_referenced_locally
  let ask = $state(schedule?.ask ?? '');
  // svelte-ignore state_referenced_locally
  let scope = $state(schedule?.scope ?? '');
  let kind = $state<When['kind']>(from.kind);
  let time = $state('time' in from ? from.time : '08:00');
  let once = $state(controlValue(from.kind === 'once' ? from.at : Date.now() + 3_600_000));
  let days = $state<number[]>(from.kind === 'weekly' ? [...from.days] : [1]);
  let day = $state(from.kind === 'monthly' ? from.day : 1);
  const everyUnit: Unit =
    from.kind !== 'every' ? 'hours' : from.minutes % 1440 === 0 ? 'days' : from.minutes % 60 === 0 ? 'hours' : 'minutes';
  let unit = $state<Unit>(everyUnit);
  let count = $state(from.kind === 'every' ? from.minutes / (UNITS.find((u) => u.id === everyUnit)?.minutes ?? 60) : 2);

  // svelte-ignore state_referenced_locally
  let changes = $state(schedule?.grants.changes ?? false);
  // svelte-ignore state_referenced_locally
  let browser = $state(schedule?.grants.browser ?? false);
  // svelte-ignore state_referenced_locally
  let secrets = $state<string[]>([...(schedule?.grants.secrets ?? [])]);
  // svelte-ignore state_referenced_locally
  let plugins = $state<string[]>([...(schedule?.grants.plugins ?? [])]);

  let saving = $state(false);
  let error = $state('');

  const may = $derived(page.may_grant);
  /** What can be ticked: what the person may give, and what the schedule already holds. */
  const secretChoices = $derived([...new Set([...may.secrets, ...(schedule?.grants.secrets ?? [])])].sort());
  const pluginChoices = $derived([...new Set([...may.plugins, ...(schedule?.grants.plugins ?? [])])].sort());
  const pluginName = (id: string): string => pluginsStore.items.find((plugin) => plugin.id === id)?.name ?? id;

  /** The server's clock when it is not this machine's: times of day are the server's. */
  const serverClock = $derived.by(() => {
    if (page.offset_minutes === -new Date().getTimezoneOffset()) return '';
    const sign = page.offset_minutes < 0 ? '-' : '+';
    const abs = Math.abs(page.offset_minutes);
    return `UTC${sign}${pad(Math.floor(abs / 60))}:${pad(abs % 60)}`;
  });

  function toggle(list: string[], name: string, on: boolean): string[] {
    return on ? [...list.filter((item) => item !== name), name] : list.filter((item) => item !== name);
  }

  function when(): When {
    switch (kind) {
      case 'once':
        return { kind, at: new Date(once).getTime() };
      case 'daily':
        return { kind, time };
      case 'weekly':
        return { kind, days: [...days].sort((a, b) => a - b), time };
      case 'monthly':
        return { kind, day, time };
      case 'every':
        return { kind, minutes: Math.round(count * (UNITS.find((u) => u.id === unit)?.minutes ?? 60)) };
    }
  }

  async function save(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (saving) return;
    error = '';
    if (kind === 'weekly' && days.length === 0) {
      error = 'Pick at least one day of the week.';
      return;
    }
    const grants: Grants = { changes, browser, secrets, plugins };
    const draft: ScheduleDraft = { title: title.trim(), ask: ask.trim(), scope: scope.trim(), when: when(), grants };
    saving = true;
    try {
      if (schedule) await api.scheduleUpdate(schedule.id, draft);
      else await api.scheduleCreate(draft);
      schedules.stale();
      onclose();
    } catch (err) {
      error = errorMessage(err);
    } finally {
      saving = false;
    }
  }

  async function remove(): Promise<void> {
    if (!schedule) return;
    const ok = await prompts.confirm({
      title: 'Remove this schedule?',
      message: `"${schedule.title}" runs no more. What its runs did stays.`,
      okLabel: 'Remove',
      danger: true,
    });
    if (!ok) return;
    try {
      await api.scheduleRemove(schedule.id);
      schedules.stale();
      onclose();
    } catch (err) {
      toasts.error(err);
    }
  }
</script>

<Modal open title={schedule ? 'Change the schedule' : 'New schedule'} width="md" {onclose}>
  <form class="stack" onsubmit={save}>
    <label class="field">
      <span>What should the agent do?</span>
      <textarea
        class="input ask"
        name="ask"
        rows="4"
        required
        maxlength="6000"
        bind:value={ask}
        placeholder="Open the sales dashboard, take a picture of it and write this week's figures into Reports."
      ></textarea>
    </label>

    <label class="field">
      <span>Name (optional)</span>
      <input class="input" name="title" maxlength="80" bind:value={title} placeholder="Weekly sales report" />
    </label>

    <fieldset class="group">
      <legend>When</legend>
      <div class="when">
        <label class="field">
          <span>How often</span>
          <select class="select" name="kind" bind:value={kind}>
            <option value="once">Once</option>
            <option value="daily">Every day</option>
            <option value="weekly">Every week</option>
            <option value="monthly">Every month</option>
            <option value="every">Every few hours</option>
          </select>
        </label>

        {#if kind === 'once'}
          <label class="field">
            <span>Date and time</span>
            <input class="input" type="datetime-local" name="once" required bind:value={once} />
          </label>
        {:else if kind === 'every'}
          <label class="field">
            <span>Every</span>
            <input class="input" type="number" name="count" min="1" max="10080" step="1" required bind:value={count} />
          </label>
          <label class="field">
            <span>Unit</span>
            <select class="select" name="unit" bind:value={unit}>
              {#each UNITS as option (option.id)}
                <option value={option.id}>{option.label}</option>
              {/each}
            </select>
          </label>
        {:else}
          {#if kind === 'monthly'}
            <label class="field">
              <span>Day of the month</span>
              <input class="input" type="number" name="day" min="1" max="31" step="1" required bind:value={day} />
            </label>
          {/if}
          <label class="field">
            <span>Time</span>
            <input class="input" type="time" name="time" required bind:value={time} />
          </label>
        {/if}
      </div>

      {#if kind === 'weekly'}
        <div class="weekdays" role="group" aria-label="Days of the week">
          {#each DAYS as name, index (name)}
            <label class="tick day">
              <input
                type="checkbox"
                name="days"
                value={index + 1}
                checked={days.includes(index + 1)}
                onchange={(event) =>
                  (days = event.currentTarget.checked ? [...days, index + 1] : days.filter((d) => d !== index + 1))}
              />
              <span>{name.slice(0, 3)}<span class="sr-only">{name.slice(3)}</span></span>
            </label>
          {/each}
        </div>
      {/if}
      {#if kind === 'monthly' && day > 28}
        <p class="field-hint">A month without day {day} runs on its last day.</p>
      {/if}
      {#if kind === 'every'}
        <p class="field-hint">Every 15 minutes at the least.</p>
      {/if}
      {#if serverClock && kind !== 'once' && kind !== 'every'}
        <p class="field-hint">The time is the server's clock ({serverClock}), not this device's.</p>
      {/if}
    </fieldset>

    <fieldset class="group">
      <legend>What it may do without asking</legend>
      <p class="field-hint">
        Nobody is there when a schedule runs. It always reads the workspace and answers. Anything else it does only
        when it is ticked here; what is not ticked stops and waits for you under Tasks.
      </p>
      <label class="tick">
        <input type="checkbox" name="changes" bind:checked={changes} disabled={!may.changes && !changes} />
        <span>Change the workspace: write, move and remove files</span>
      </label>
      {#if page.browser || browser}
        <label class="tick">
          <input type="checkbox" name="browser" bind:checked={browser} disabled={!may.browser && !browser} />
          <span>Use the browser on the sites of this workspace</span>
        </label>
      {/if}
      {#each secretChoices as name (name)}
        <label class="tick">
          <input
            type="checkbox"
            name="secrets"
            value={name}
            checked={secrets.includes(name)}
            disabled={!may.secrets.includes(name) && !secrets.includes(name)}
            onchange={(event) => (secrets = toggle(secrets, name, event.currentTarget.checked))}
          />
          <span>Sign in with <strong>{name}</strong> from the vault</span>
        </label>
      {/each}
      {#each pluginChoices as id (id)}
        <label class="tick">
          <input
            type="checkbox"
            name="plugins"
            value={id}
            checked={plugins.includes(id)}
            disabled={!may.plugins.includes(id) && !plugins.includes(id)}
            onchange={(event) => (plugins = toggle(plugins, id, event.currentTarget.checked))}
          />
          <span>Let the plugin <strong>{pluginName(id)}</strong> make its changes</span>
        </label>
      {/each}
      {#if !session.admin}
        <p class="field-hint">The browser, plugins and secrets that ask first are an admin's to give.</p>
      {/if}
    </fieldset>

    <label class="field">
      <span>Only in this folder (optional)</span>
      <input class="input" name="scope" bind:value={scope} placeholder="The whole workspace" autocapitalize="none" spellcheck="false" />
    </label>

    {#if error}
      <p class="notice notice-error" role="alert">{error}</p>
    {/if}

    <div class="dialog-actions">
      {#if schedule}
        <button type="button" class="btn btn-ghost danger-text remove" onclick={remove}>Remove</button>
      {/if}
      <button type="button" class="btn btn-ghost" onclick={onclose}>Cancel</button>
      <button type="submit" class="btn btn-primary" disabled={saving}>
        {schedule ? 'Save changes' : 'Make the schedule'}
      </button>
    </div>
  </form>
</Modal>

<style>
  .ask {
    min-height: 96px;
    resize: vertical;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
    margin: 0;
    padding: 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  .group legend {
    padding: 0 6px;
    font-size: 13px;
    font-weight: 600;
  }

  .when {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
    gap: 10px;
  }

  .weekdays {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
  }

  .tick {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    min-height: 28px;
    font-size: 14px;
    cursor: pointer;
  }

  .tick input {
    flex: none;
    margin-top: 4px;
  }

  .tick:has(input:disabled) {
    color: var(--text-muted);
    cursor: default;
  }

  .remove {
    margin-inline-end: auto;
  }
</style>
