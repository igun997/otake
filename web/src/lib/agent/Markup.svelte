<script lang="ts">
  import { untrack } from 'svelte';
  import { X } from '@lucide/svelte';
  import { uploadEntries } from '../actions';
  import { api } from '../api';
  import { agent } from '../stores/agent.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import Modal from '../ui/Modal.svelte';
  import { basename } from '../util';
  import {
    asked,
    ends,
    finished,
    MOST_DRAWINGS,
    MOST_NOTE,
    paint,
    type Drawing,
    type Kind,
    type Point,
  } from './markup';

  let {
    open = $bindable(false),
    path,
    kind,
    time = 0,
    to,
  }: {
    open?: boolean;
    /** The video or the picture, in the workspace. */
    path: string;
    kind: 'video' | 'image';
    /** Where the video stood when the person chose to mark it up, in seconds. */
    time?: number;
    /** The agent the drawings go to: the one that made the answer. */
    to: string;
  } = $props();

  const TOOLS: { kind: Kind; name: string; hint: string }[] = [
    { kind: 'area', name: 'Area', hint: 'Drag around the part that is wrong or lacking.' },
    { kind: 'arrow', name: 'Arrow', hint: 'Drag from where something is to where it should go.' },
    { kind: 'line', name: 'Line', hint: 'Draw the path something should follow.' },
  ];
  /** The stage is 1000 units wide; its height follows the frame. */
  const WIDE = 1000;

  let tool = $state<Kind>('area');
  let drawings = $state<Drawing[]>([]);
  let stroke = $state<Point[] | null>(null);
  // The dialog is made anew for each frame a person marks up: it starts where the player stood.
  let at = $state(untrack(() => time));
  let length = $state(0);
  let size = $state<{ width: number; height: number } | null>(null);
  /** The frame is on screen: a video has to arrive at its time first. */
  let ready = $state(false);
  let sending = $state(false);
  let video = $state<HTMLVideoElement>();
  let picture = $state<HTMLImageElement>();
  let surface = $state<SVGSVGElement>();
  /** How wide the stage is on screen, in pixels. */
  let shown = $state(0);
  let nextKey = 0;

  const name = $derived(agent.agents.find((known) => known.id === to)?.name ?? 'the agent');
  // The file as it is now: a video rendered again under its old name is not the one the browser kept.
  const source = $derived.by(() => {
    const changed = workspace.entry(path)?.mtime;
    return changed === undefined ? api.rawUrl(path) : `${api.rawUrl(path)}&v=${changed}`;
  });
  const tall = $derived(size ? (WIDE * size.height) / size.width : WIDE);
  // A number and an arrow's head keep their size on screen whatever the size of the stage.
  const px = $derived(shown > 0 ? WIDE / shown : 1);
  const hint = $derived(TOOLS.find((known) => known.kind === tool)?.hint ?? '');
  const full = $derived(drawings.length >= MOST_DRAWINGS);

  function loaded(): void {
    if (kind === 'video' && video) {
      size = { width: video.videoWidth, height: video.videoHeight };
      length = Number.isFinite(video.duration) ? video.duration : 0;
      video.currentTime = Math.min(at, Math.max(0, length - 0.05));
    } else if (picture) {
      size = { width: picture.naturalWidth, height: picture.naturalHeight };
      ready = true;
    }
  }

  function seek(event: Event & { currentTarget: HTMLInputElement }): void {
    at = Number(event.currentTarget.value);
    ready = false;
    if (video) video.currentTime = at;
  }

  function pointOf(event: PointerEvent): Point {
    const box = surface?.getBoundingClientRect();
    if (!box || box.width === 0 || box.height === 0) return { x: 0, y: 0 };
    const within = (value: number): number => Math.min(1, Math.max(0, value));
    return { x: within((event.clientX - box.left) / box.width), y: within((event.clientY - box.top) / box.height) };
  }

  function press(event: PointerEvent): void {
    if (!ready || full || sending || event.button !== 0) return;
    surface?.setPointerCapture(event.pointerId);
    stroke = [pointOf(event)];
  }

  function move(event: PointerEvent): void {
    if (!stroke) return;
    const point = pointOf(event);
    const [first, last] = ends(stroke);
    if (Math.hypot(point.x - last.x, point.y - last.y) < 0.004) return;
    // An arrow is its two ends; an area and a line are what the pointer went through.
    stroke = tool === 'arrow' ? [first, point] : [...stroke, point];
  }

  function release(): void {
    if (!stroke) return;
    const points = finished(tool, stroke);
    stroke = null;
    if (points) drawings = [...drawings, { key: nextKey++, kind: tool, points, note: '' }];
  }

  function remove(key: number): void {
    drawings = drawings.filter((drawing) => drawing.key !== key);
  }

  const plot = (points: Point[]): string => points.map((point) => `${point.x * WIDE},${point.y * tall}`).join(' ');

  /** The head of an arrow as a triangle at its end. */
  function head(points: Point[]): string {
    const [from, to] = ends(points);
    const [fx, fy, tx, ty] = [from.x * WIDE, from.y * tall, to.x * WIDE, to.y * tall];
    const angle = Math.atan2(ty - fy, tx - fx);
    const long = 15 * px;
    const corner = (turn: number): string =>
      `${tx - long * Math.cos(angle + turn)},${ty - long * Math.sin(angle + turn)}`;
    return `${tx + 5 * px * Math.cos(angle)},${ty + 5 * px * Math.sin(angle)} ${corner(-0.5)} ${corner(0.5)}`;
  }

  /** The frame with the drawings on it, as a picture the agent is sent. */
  async function frame(): Promise<File | null> {
    const source = kind === 'video' ? video : picture;
    if (!source || !size) return null;
    const scale = Math.min(1, 1600 / Math.max(size.width, size.height));
    const canvas = document.createElement('canvas');
    canvas.width = Math.round(size.width * scale);
    canvas.height = Math.round(size.height * scale);
    const context = canvas.getContext('2d');
    if (!context) return null;
    context.drawImage(source, 0, 0, canvas.width, canvas.height);
    paint(context, canvas.width, canvas.height, drawings);
    const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/jpeg', 0.88));
    if (!blob) return null;
    const stem = basename(path).replace(/\.[^.]+$/, '');
    return new File([blob], `${stem} marked ${Date.now().toString(36)}.jpg`, { type: 'image/jpeg' });
  }

  async function send(): Promise<void> {
    if (drawings.length === 0 || sending || agent.busy) return;
    sending = true;
    try {
      const marked = await frame();
      const stored = marked ? await uploadEntries([marked]) : [];
      const attached = stored[0]?.path;
      if (!attached) {
        toasts.show('The marked frame could not be saved.', 'error');
        return;
      }
      agent.who = to;
      const text = asked(path, kind === 'video' ? at : null, drawings);
      if (await agent.run(text, [attached])) open = false;
    } finally {
      sending = false;
    }
  }
</script>

<!-- At the top of the window: notes are added below the frame, and a dialog in the middle would
     move the frame under the pointer each time. -->
<Modal bind:open title="Mark up {basename(path)}" width="lg" align="top">
  <div class="markup">
    <div class="tools">
      <div class="segmented" role="radiogroup" aria-label="What to draw">
        {#each TOOLS as known (known.kind)}
          <label class="segment">
            <input type="radio" name="markup-tool" checked={tool === known.kind} onchange={() => (tool = known.kind)} />
            <span>{known.name}</span>
          </label>
        {/each}
      </div>
      <p class="hint">{full ? `At most ${MOST_DRAWINGS} drawings go in one request.` : hint}</p>
    </div>

    <div class="stage" style:--ratio={size ? `${size.width} / ${size.height}` : '16 / 9'} bind:clientWidth={shown}>
      {#if kind === 'video'}
        <video
          bind:this={video}
          src={source}
          muted
          playsinline
          preload="auto"
          onloadedmetadata={loaded}
          onloadeddata={() => (ready = !video?.seeking)}
          onseeked={() => (ready = true)}
        ></video>
      {:else}
        <img bind:this={picture} src={source} alt="" onload={loaded} />
      {/if}
      <svg
        bind:this={surface}
        class="surface"
        class:idle={!ready || full}
        viewBox="0 0 {WIDE} {tall}"
        preserveAspectRatio="none"
        role="img"
        aria-label="{drawings.length} drawings on the frame"
        onpointerdown={press}
        onpointermove={move}
        onpointerup={release}
        onpointercancel={release}
      >
        {#each drawings as drawing, index (drawing.key)}
          {@const [start] = ends(drawing.points)}
          <g class="drawing">
            {#if drawing.kind === 'area'}
              <polygon class="edge" points={plot(drawing.points)} />
              <polygon class="ink fill" points={plot(drawing.points)} />
            {:else}
              <polyline class="edge" points={plot(drawing.points)} />
              <polyline class="ink" points={plot(drawing.points)} />
            {/if}
            {#if drawing.kind === 'arrow'}
              <polygon class="tip" points={head(drawing.points)} />
            {/if}
            <circle class="badge" cx={start.x * WIDE} cy={start.y * tall} r={11 * px} />
            <text class="number" x={start.x * WIDE} y={start.y * tall} font-size={13 * px}>{index + 1}</text>
          </g>
        {/each}
        {#if stroke && stroke.length > 1}
          <polyline class="edge" points={plot(stroke)} />
          <polyline class="ink" points={plot(stroke)} />
        {/if}
      </svg>
    </div>

    {#if kind === 'video' && length > 0}
      <label class="time">
        <span>Frame at {at.toFixed(2)} s</span>
        <input type="range" min="0" max={Math.max(0, length - 0.05)} step="0.01" value={at} oninput={seek} />
      </label>
    {/if}

    {#if drawings.length > 0}
      <ol class="notes">
        {#each drawings as drawing, index (drawing.key)}
          <li>
            <span class="count" aria-hidden="true">{index + 1}</span>
            <label class="note">
              <span class="sr-only">Note for drawing {index + 1}, {drawing.kind === 'area' ? 'an area' : drawing.kind === 'arrow' ? 'an arrow' : 'a line'}</span>
              <input
                class="input"
                type="text"
                maxlength={MOST_NOTE}
                bind:value={drawing.note}
                placeholder={drawing.kind === 'area' ? 'What is wrong or lacking here' : 'What should go or move this way'}
              />
            </label>
            <button type="button" class="icon-btn" aria-label="Remove drawing {index + 1}" onclick={() => remove(drawing.key)}>
              <X size={16} aria-hidden="true" />
            </button>
          </li>
        {/each}
      </ol>
    {/if}

    <footer class="foot">
      <p class="hint" role="status">
        {#if agent.busy && !sending}
          {name} is working. Send when it is done.
        {:else if drawings.length === 0}
          Draw on the frame, then say what each drawing means.
        {/if}
      </p>
      <button type="button" class="btn" onclick={() => (open = false)}>Cancel</button>
      <button type="button" class="btn btn-primary" disabled={drawings.length === 0 || sending || agent.busy} onclick={send}>
        {sending ? 'Sending…' : `Send to ${name}`}
      </button>
    </footer>
  </div>
</Modal>

<style>
  .markup {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }

  .tools {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 14px;
  }

  .hint {
    flex: 1;
    min-width: 0;
    font-size: 13px;
    color: var(--text-muted);
  }

  /* As wide as the dialog allows and never taller than most of the window, whatever the shape
     of the frame: the width is what gives, so the frame keeps its ratio. */
  .stage {
    position: relative;
    align-self: center;
    aspect-ratio: var(--ratio);
    inline-size: min(100%, calc(min(56dvh, 560px) * (var(--ratio))));
    border-radius: var(--radius);
    overflow: hidden;
    background: var(--bg-sunken);
  }

  .stage video,
  .stage img {
    display: block;
    inline-size: 100%;
    block-size: 100%;
  }

  .surface {
    position: absolute;
    inset: 0;
    inline-size: 100%;
    block-size: 100%;
    cursor: crosshair;
    /* The pointer draws here: the page must not scroll or zoom under a finger. */
    touch-action: none;
    user-select: none;
  }

  .surface.idle {
    cursor: default;
  }

  .edge,
  .ink {
    fill: none;
    stroke-linecap: round;
    stroke-linejoin: round;
    vector-effect: non-scaling-stroke;
  }

  /* A white edge under the colour keeps a drawing readable on any frame. */
  .edge {
    stroke: #fff;
    stroke-width: 7px;
  }

  .ink {
    stroke: #e11d48;
    stroke-width: 3.5px;
  }

  .ink.fill {
    fill: rgb(225 29 72 / 0.14);
  }

  .tip {
    fill: #e11d48;
    stroke: #fff;
    stroke-width: 2px;
    vector-effect: non-scaling-stroke;
  }

  .badge {
    fill: #e11d48;
    stroke: #fff;
    stroke-width: 2px;
    vector-effect: non-scaling-stroke;
  }

  .number {
    fill: #fff;
    font-weight: 700;
    text-anchor: middle;
    dominant-baseline: central;
    pointer-events: none;
  }

  .time {
    display: flex;
    align-items: center;
    gap: 12px;
    font-size: 13px;
    color: var(--text-muted);
  }

  .time span {
    flex: none;
    font-variant-numeric: tabular-nums;
  }

  .time input {
    flex: 1;
    min-width: 0;
    accent-color: var(--accent);
  }

  .notes {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .notes li {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .count {
    flex: none;
    display: grid;
    place-items: center;
    inline-size: 24px;
    block-size: 24px;
    border-radius: 50%;
    background: #e11d48;
    color: #fff;
    font-size: 13px;
    font-weight: 700;
  }

  .note {
    flex: 1;
    min-width: 0;
  }

  .note .input {
    inline-size: 100%;
  }

  .foot {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
