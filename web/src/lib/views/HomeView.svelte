<script lang="ts">
  // Home: the day in a band (the figures of the workspace), then what waits for a person, the
  // views the agent built and someone pinned, and what changed since yesterday.
  import { CalendarDays, Plus, Upload } from '@lucide/svelte';
  import { createNote, openDaily, openPath, processMedia, uploadFiles } from '../actions';
  import RunCard from '../agent/RunCard.svelte';
  import type { Briefing } from '../api';
  import { agent } from '../stores/agent.svelte';
  import { briefing } from '../stores/briefing.svelte';
  import PluginView from '../plugins/PluginView.svelte';
  import { pluginsStore } from '../stores/plugins.svelte';
  import { session } from '../stores/session.svelte';
  import { ui } from '../stores/ui.svelte';
  import { viewport } from '../stores/viewport.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import ActivityList from '../ui/ActivityList.svelte';
  import JobProgress from '../ui/JobProgress.svelte';
  import { basename } from '../util';

  // The figures are asked for while home is on screen, and again when the workspace changes.
  $effect(() => {
    briefing.watching = true;
    void briefing.load();
    return () => {
      briefing.watching = false;
    };
  });

  const data = $derived(briefing.data);
  /** Before the first answer the band holds its three places, so nothing jumps when they fill. */
  const figures = $derived<{ label: string; value: number | null }[]>(
    data?.figures ?? ['Action items', 'Spellings to check', 'Not transcribed'].map((label) => ({ label, value: null })),
  );
  const media = $derived(workspace.status?.media);

  const now = new Date();
  const day = new Intl.DateTimeFormat(undefined, { weekday: 'long', day: 'numeric', month: 'long' }).format(now);
  const hello = now.getHours() < 12 ? 'Good morning' : now.getHours() < 18 ? 'Good afternoon' : 'Good evening';
  const person = $derived(session.user?.name.trim().split(/\s+/)[0] ?? '');

  let picker = $state<HTMLInputElement>();

  function pickFiles(event: Event): void {
    const input = event.currentTarget as HTMLInputElement;
    const files = [...(input.files ?? [])];
    input.value = '';
    if (files.length > 0) void uploadFiles(files);
  }

  /** Opens a recording on its spellings: the file, and its details beside it. */
  function review(path: string): void {
    openPath(path);
    if (viewport.compact) ui.drawer = 'right';
    else ui.rightOpen = true;
  }

  function act(item: Briefing['waiting'][number]): void {
    if (item.act === 'review') review(item.path);
    else void processMedia(item.path);
  }
</script>

<div class="home">
  <div class="page">
    <header class="band">
      <p class="day">{day} · {workspace.name}</p>
      <h1>{hello}{person ? `, ${person}` : ''}</h1>
      <dl class="figures">
        {#each figures as figure (figure.label)}
          <div>
            <dt>{figure.label}</dt>
            <dd class="num">{figure.value ?? '–'}</dd>
          </div>
        {/each}
      </dl>
    </header>

    {#if briefing.error !== '' && !data}
      <div class="notice notice-error" role="alert">
        <span>{briefing.error}</span>
        <button type="button" class="btn btn-sm" onclick={() => briefing.load()}>Try again</button>
      </div>
    {/if}

    {#if session.canWrite}
      <ul class="quick">
        <li>
          <button type="button" class="card tile" onclick={() => createNote('')}>
            <Plus size={20} aria-hidden="true" />
            <span>New note</span>
          </button>
        </li>
        <li>
          <button type="button" class="card tile" onclick={() => picker?.click()}>
            <Upload size={20} aria-hidden="true" />
            <span>Upload</span>
          </button>
          <input bind:this={picker} type="file" multiple hidden onchange={pickFiles} />
        </li>
        <li>
          <button type="button" class="card tile" onclick={openDaily}>
            <CalendarDays size={20} aria-hidden="true" />
            <span>Today</span>
          </button>
        </li>
      </ul>
    {/if}

    {#if media?.processing}
      <section aria-labelledby="home-working">
        <h2 id="home-working">Working on</h2>
        <div class="card job">
          <JobProgress
            name={basename(media.processing)}
            progress={media.progress}
            stages={media.stages ?? []}
            stage={media.stage ?? null}
          />
        </div>
      </section>
    {/if}

    {#each agent.pinned as run (run.id)}
      <RunCard {run} view />
    {/each}
    {#each pluginsStore.inPlace('home') as item (`${item.plugin.id}/${item.view.id}`)}
      <div class="card plugin-card">
        <PluginView plugin={item.plugin.id} view={item.view.id} live />
      </div>
    {/each}

    {#if data?.tasks && data.tasks.length > 0}
      <section aria-labelledby="home-tasks">
        <h2 id="home-tasks">The agent needs you</h2>
        <ul class="card waiting">
          {#each data.tasks as task (task.id)}
            <li>
              <span class="waiting-text">
                <span class="waiting-title">{task.title || task.ask}</span>
                <span class="waiting-file">
                  {task.schedule ? `${task.schedule.title} · ` : ''}{task.question?.text ?? task.error ?? task.needs ?? ''}
                </span>
              </span>
              <button type="button" class="link" onclick={() => ui.go('tasks')}>Open</button>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if data && data.waiting.length > 0}
      <section aria-labelledby="home-waiting">
        <h2 id="home-waiting">Waiting for you</h2>
        <ul class="card waiting">
          {#each data.waiting as item (item.path + item.act)}
            <li>
              <span class="waiting-text">
                <span class="waiting-title">{item.title}</span>
                <span class="waiting-file">{basename(item.path)}</span>
              </span>
              {#if item.act === 'review' || session.canWrite}
                <button type="button" class="link" onclick={() => act(item)}>
                  {item.act === 'review' ? 'Review' : 'Transcribe'}
                </button>
              {/if}
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if data && data.since.length > 0}
      <section aria-labelledby="home-since">
        <h2 id="home-since">{data.recent ? 'Since yesterday' : 'Latest changes'}</h2>
        <div class="card"><ActivityList items={data.since} /></div>
      </section>
    {:else if data && data.waiting.length === 0}
      <!-- No history yet: a new, empty workspace, or a folder of notes that was just opened. -->
      <section class="card first">
        {#if workspace.entries.length === 0}
          <p>Nothing here yet.</p>
          <p class="muted">Write a note or upload a file, and this page starts to fill.</p>
        {:else}
          <p>Nothing has changed yet.</p>
          <p class="muted">What is written, uploaded or transcribed from now on is listed here.</p>
        {/if}
      </section>
    {/if}
  </div>
</div>

<style>
  .home {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    background: var(--bg-page);
    container: home / inline-size;
  }

  .page {
    display: flex;
    flex-direction: column;
    gap: 16px;
    max-width: 760px;
    margin: 0 auto;
    padding: 24px 24px 32px;
  }

  /* The band: the day's figures on the deepest teal, the only large type in the app. */
  .band {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 32px;
    border-radius: var(--radius-xl);
    background: var(--band);
    color: var(--on-band);
  }

  .day {
    font-size: 13px;
    color: var(--on-band-muted);
  }

  h1 {
    font-size: 28px;
    letter-spacing: -0.015em;
    line-height: 1.2;
  }

  .figures {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 16px;
    margin: 20px 0 0;
  }

  /* The number first to the eye, its label first to a screen reader. */
  .figures > div {
    display: flex;
    flex-direction: column-reverse;
    justify-content: flex-end;
    gap: 6px;
    padding-top: 12px;
    border-top: 1px solid rgb(255 255 255 / 0.16);
  }

  .figures dt {
    font-size: 13px;
    line-height: 1.3;
    color: var(--on-band-muted);
  }

  .figures dd {
    margin: 0;
    font-size: 48px;
    font-weight: 600;
    line-height: 1;
    letter-spacing: -0.03em;
  }

  section {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }

  h2 {
    padding: 8px 4px 0;
    font-size: 15px;
  }

  .quick {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .tile {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 10px;
    width: 100%;
    height: 100%;
    min-height: 76px;
    padding: 12px;
    border: 1px solid transparent;
    font-weight: 500;
    text-align: start;
    transition:
      background-color var(--transition),
      scale 150ms ease-out;
  }

  .tile > :global(svg) {
    color: var(--accent-text);
  }

  .tile:hover {
    background: color-mix(in oklab, var(--bg), var(--text) 4%);
  }

  .tile:active {
    scale: 0.97;
  }

  .job,
  .plugin-card {
    padding: 16px;
  }

  .waiting {
    margin: 0;
    padding: 4px 16px;
    list-style: none;
  }

  .waiting > li {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 56px;
    padding: 8px 0;
    border-bottom: 1px solid var(--border);
  }

  .waiting > li:last-child {
    border-bottom: 0;
  }

  .waiting-text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .waiting-title {
    font-weight: 500;
  }

  .waiting-file {
    font-size: 13px;
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .link {
    flex: none;
    min-height: var(--target-size);
    padding: 0 4px;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--accent-text);
    font-weight: 600;
  }

  .link:hover {
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .first {
    padding: 20px;
  }

  /* A phone: the band runs edge to edge under the status bar. */
  @container home (max-width: 560px) {
    .page {
      gap: 12px;
      padding: 0 16px 24px;
    }

    .band {
      margin: 0 -16px;
      padding: max(28px, calc(env(safe-area-inset-top, 0px) + 16px)) 20px 20px;
      border-radius: 0;
    }

    h1 {
      font-size: 24px;
    }

    .figures {
      gap: 12px;
      margin-top: 16px;
    }

    .figures dt {
      font-size: 12px;
    }

    .figures dd {
      font-size: 40px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .tile:active {
      scale: 1;
    }
  }
</style>
