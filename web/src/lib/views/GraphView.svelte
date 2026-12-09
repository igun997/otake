<script lang="ts">
  import { untrack } from 'svelte';
  import {
    forceCenter,
    forceCollide,
    forceLink,
    forceManyBody,
    forceSimulation,
    type Simulation,
    type SimulationLinkDatum,
    type SimulationNodeDatum,
  } from 'd3-force';
  import { createLinkedNote, openPath } from '../actions';
  import { api, type GraphNode, type GraphResponse } from '../api';
  import { colorOf } from '../colors';
  import { agent } from '../stores/agent.svelte';
  import { tabs } from '../stores/tabs.svelte';
  import { theme } from '../stores/theme.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { errorMessage, isWithin } from '../util';

  // `within`: only the notes under this folder (a folder's page shows its own graph).
  let { within = '' }: { within?: string } = $props();

  /** `fact` is set on what the agent remembers: a node of its own kind, tied to the files it rests on. */
  type GNode = SimulationNodeDatum & GraphNode & { degree: number; fact?: string };
  type GLink = SimulationLinkDatum<GNode> & { embed: boolean };

  /** How much of a remembered fact its label shows. */
  const FACT_LABEL = 32;

  const MIN_ZOOM = 0.2;
  const MAX_ZOOM = 4;
  const FIT_PADDING = 60;
  /** Width kept free right of the graph for the label of the rightmost node. */
  const LABEL_ROOM = 150;
  /** With this few notes every label is drawn at any zoom: there is room, and dots alone say nothing. */
  const ALWAYS_LABELLED = 40;
  /** A handful of notes is not blown up to fill the canvas. */
  const MAX_FIT_ZOOM = 1.5;
  const SETTLE_TICKS = 300;

  let host = $state<HTMLDivElement>();
  let canvas = $state<HTMLCanvasElement>();
  let loading = $state(true);
  let empty = $state(false);

  // Simulation and view state. Not reactive: the canvas is redrawn explicitly.
  let nodes: GNode[] = [];
  let links: GLink[] = [];
  let adjacency = new Map<string, Set<string>>();
  let sim: Simulation<GNode, GLink> | null = null;
  let width = 0;
  let height = 0;
  let scale = 1;
  let panX = 0;
  let panY = 0;
  let hovered: GNode | null = null;
  let dragging: GNode | null = null;
  let panFrom: { x: number; y: number } | null = null;
  let travelled = 0;
  /** Where the pointer went down: a press that ends near it is a tap on a note. */
  let downAt = { x: 0, y: 0 };
  let frame = 0;
  let fitPending = true;

  function radiusOf(node: GNode): number {
    return 4 + Math.min(node.degree, 12) * 0.7;
  }

  function schedule(): void {
    if (frame) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      draw();
    });
  }

  function cssColors(): Record<
    'note' | 'attach' | 'missing' | 'memory' | 'edge' | 'hot' | 'label' | 'bg' | 'accent',
    string
  > {
    return {
      note: colorOf('var(--graph-note)'),
      attach: colorOf('var(--graph-attach)'),
      missing: colorOf('var(--graph-missing)'),
      memory: colorOf('var(--graph-memory)'),
      edge: colorOf('var(--graph-edge)'),
      hot: colorOf('var(--graph-edge-hot)'),
      label: colorOf('var(--text-muted)'),
      bg: colorOf('var(--bg)'),
      accent: colorOf('var(--text)'),
    };
  }

  function draw(): void {
    const ctx = canvas?.getContext('2d');
    if (!ctx) return;
    const dpr = window.devicePixelRatio || 1;
    const colors = cssColors();
    const activePath = tabs.activeFile;
    const focus = hovered?.id ?? null;
    const focusNeighbors = focus ? (adjacency.get(focus) ?? new Set<string>()) : null;

    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, width, height);
    ctx.translate(width / 2 + panX, height / 2 + panY);
    ctx.scale(scale, scale);

    for (const link of links) {
      const s = link.source as GNode;
      const t = link.target as GNode;
      if (s.x === undefined || t.x === undefined || s.y === undefined || t.y === undefined) continue;
      const hot = focus !== null && (s.id === focus || t.id === focus);
      ctx.strokeStyle = hot ? colors.hot : colors.edge;
      ctx.lineWidth = (hot ? 1.5 : 1) / scale;
      ctx.setLineDash(link.embed ? [4 / scale, 3 / scale] : []);
      ctx.beginPath();
      ctx.moveTo(s.x, s.y);
      ctx.lineTo(t.x, t.y);
      ctx.stroke();
    }
    ctx.setLineDash([]);

    for (const node of nodes) {
      if (node.x === undefined || node.y === undefined) continue;
      const lit = focus === null || node.id === focus || (focusNeighbors?.has(node.id) ?? false);
      const r = radiusOf(node);
      ctx.globalAlpha = lit ? 1 : 0.25;
      ctx.beginPath();
      if (node.fact !== undefined) {
        // A memory is a diamond: told from a note by its shape, not by its colour alone.
        ctx.moveTo(node.x, node.y - r - 1);
        ctx.lineTo(node.x + r + 1, node.y);
        ctx.lineTo(node.x, node.y + r + 1);
        ctx.lineTo(node.x - r - 1, node.y);
        ctx.closePath();
        ctx.fillStyle = colors.memory;
        ctx.fill();
      } else if (node.exists) {
        ctx.arc(node.x, node.y, r, 0, Math.PI * 2);
        ctx.fillStyle = node.kind === 'note' ? colors.note : colors.attach;
        ctx.fill();
      } else {
        ctx.arc(node.x, node.y, r, 0, Math.PI * 2);
        ctx.fillStyle = colors.bg;
        ctx.fill();
        ctx.strokeStyle = colors.missing;
        ctx.lineWidth = 1.5 / scale;
        ctx.setLineDash([3 / scale, 2 / scale]);
        ctx.stroke();
        ctx.setLineDash([]);
      }
      if (node.id === activePath) {
        ctx.beginPath();
        ctx.arc(node.x, node.y, r + 3 / scale, 0, Math.PI * 2);
        ctx.strokeStyle = colors.accent;
        ctx.lineWidth = 2 / scale;
        ctx.stroke();
      }
      if (scale > 0.6 || nodes.length <= ALWAYS_LABELLED || node === hovered || node.id === activePath) {
        ctx.font = `${12 / scale}px ${getComputedStyle(document.body).fontFamily}`;
        ctx.fillStyle = colors.label;
        ctx.fillText(node.title, node.x + r + 3 / scale, node.y + 4 / scale);
      }
    }
    ctx.globalAlpha = 1;
  }

  /** Canvas pixel -> graph coordinates. */
  function toWorld(clientX: number, clientY: number): { x: number; y: number } {
    const rect = canvas?.getBoundingClientRect();
    const left = rect?.left ?? 0;
    const top = rect?.top ?? 0;
    return {
      x: (clientX - left - width / 2 - panX) / scale,
      y: (clientY - top - height / 2 - panY) / scale,
    };
  }

  function nodeAt(point: { x: number; y: number }): GNode | null {
    for (let i = nodes.length - 1; i >= 0; i--) {
      const node = nodes[i];
      if (!node || node.x === undefined || node.y === undefined) continue;
      const dx = node.x - point.x;
      const dy = node.y - point.y;
      const reach = radiusOf(node) + 4 / scale;
      if (dx * dx + dy * dy <= reach * reach) return node;
    }
    return null;
  }

  function buildSimulation(graph: GraphResponse): void {
    sim?.stop();
    const degree = new Map<string, number>();
    for (const edge of graph.edges) {
      degree.set(edge.source, (degree.get(edge.source) ?? 0) + 1);
      degree.set(edge.target, (degree.get(edge.target) ?? 0) + 1);
    }
    nodes = graph.nodes.map((n) => ({ ...n, degree: degree.get(n.id) ?? 0 }));
    const known = new Set(nodes.map((n) => n.id));
    links = graph.edges
      .filter((e) => known.has(e.source) && known.has(e.target))
      .map((e) => ({ source: e.source, target: e.target, embed: e.embed }));

    adjacency = new Map();
    for (const link of links) {
      const s = link.source as string;
      const t = link.target as string;
      if (!adjacency.has(s)) adjacency.set(s, new Set());
      if (!adjacency.has(t)) adjacency.set(t, new Set());
      adjacency.get(s)?.add(t);
      adjacency.get(t)?.add(s);
    }

    empty = nodes.length === 0;
    sim = forceSimulation<GNode>(nodes)
      .force(
        'link',
        forceLink<GNode, GLink>(links)
          .id((d) => d.id)
          .distance(70),
      )
      .force('charge', forceManyBody<GNode>().strength(-180))
      .force('center', forceCenter(0, 0))
      .force(
        'collide',
        forceCollide<GNode>().radius((d) => radiusOf(d) + 14),
      )
      .on('tick', schedule);
    // Lay the graph out before the first frame, so the first view already fits all of it.
    sim.tick(SETTLE_TICKS);
    if (fitPending && fitView()) fitPending = false;
    if (document.hidden) sim.stop();
  }

  /** The graph as the server gives it, cut to `within`, with what the agent remembers as nodes of its own. */
  function shaped(graph: GraphResponse): GraphResponse {
    const nodes = within === '' ? [...graph.nodes] : graph.nodes.filter((node) => isWithin(node.id, within));
    const known = new Set(nodes.map((node) => node.id));
    const edges = graph.edges.filter((edge) => known.has(edge.source) && known.has(edge.target));
    const memoryId = (id: string): string => `\u0000memory:${id}`;
    const shown = new Set<string>();
    for (const memory of graph.memories ?? []) {
      const sources = memory.sources.filter((path) => known.has(path));
      // Inside a folder a memory shows only when it rests on a file of that folder.
      if (within !== '' && sources.length === 0) continue;
      const id = memoryId(memory.id);
      shown.add(memory.id);
      const title = memory.fact.length > FACT_LABEL ? `${memory.fact.slice(0, FACT_LABEL - 1)}…` : memory.fact;
      nodes.push({ id, title, kind: 'other', exists: true, fact: memory.fact } as GraphNode);
      for (const source of sources) edges.push({ source: id, target: source, embed: false });
    }
    // What the engine's own graph links: memories that belong together. Each pair once, dashed.
    for (const memory of graph.memories ?? []) {
      if (!shown.has(memory.id)) continue;
      for (const other of memory.related ?? []) {
        if (shown.has(other) && memory.id < other) {
          edges.push({ source: memoryId(memory.id), target: memoryId(other), embed: true });
        }
      }
    }
    return { nodes, edges, memories: [] };
  }

  async function load(): Promise<void> {
    loading = true;
    try {
      buildSimulation(shaped(await api.graph()));
    } catch (err) {
      toasts.show(errorMessage(err), 'error');
    } finally {
      loading = false;
    }
  }

  function resize(): void {
    if (!host || !canvas) return;
    width = host.clientWidth;
    height = host.clientHeight;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.max(1, Math.floor(width * dpr));
    canvas.height = Math.max(1, Math.floor(height * dpr));
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
    schedule();
  }

  function open(node: GNode): void {
    if (node.fact !== undefined) toasts.show(node.fact, 'info');
    else if (node.exists) openPath(node.id);
    else void createLinkedNote(node.title);
  }

  /** Every finger or pen on the canvas, by pointer id. One pointer pans or drags a note; two pinch. */
  const pointers = new Map<number, { x: number; y: number }>();
  /** The gap and midpoint of the two fingers at the last step of a pinch. */
  let pinch: { gap: number; x: number; y: number } | null = null;

  function gapOf(a: { x: number; y: number }, b: { x: number; y: number }): number {
    return Math.hypot(a.x - b.x, a.y - b.y);
  }

  /** Sets the zoom to `next` and keeps the graph point under the screen point (client coordinates) in place. */
  function zoomTo(next: number, clientX: number, clientY: number): void {
    const rect = canvas?.getBoundingClientRect();
    if (!rect) return;
    const px = clientX - rect.left - width / 2;
    const py = clientY - rect.top - height / 2;
    const clamped = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, next));
    const ratio = clamped / scale;
    panX = px - (px - panX) * ratio;
    panY = py - (py - panY) * ratio;
    scale = clamped;
  }

  /** Lets go of the note being dragged, if any: it settles back into the layout. */
  function releaseNode(): void {
    if (!dragging) return;
    dragging.fx = null;
    dragging.fy = null;
    dragging = null;
    sim?.alphaTarget(0);
  }

  function onPointerDown(event: PointerEvent): void {
    canvas?.setPointerCapture(event.pointerId);
    pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    if (pointers.size === 2) {
      // A second finger makes a pinch: a note the first finger holds is let go, and the pair is never a tap.
      releaseNode();
      panFrom = null;
      travelled = Infinity;
      const [a, b] = [...pointers.values()];
      if (a && b) pinch = { gap: gapOf(a, b), x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
      return;
    }
    if (pointers.size > 2) return;
    const node = nodeAt(toWorld(event.clientX, event.clientY));
    travelled = 0;
    downAt = { x: event.clientX, y: event.clientY };
    if (node) {
      dragging = node;
      node.fx = node.x;
      node.fy = node.y;
      sim?.alphaTarget(0.3).restart();
    } else {
      panFrom = { x: event.clientX, y: event.clientY };
    }
  }

  function onPointerMove(event: PointerEvent): void {
    if (pointers.has(event.pointerId)) pointers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    if (pinch) {
      const [a, b] = [...pointers.values()];
      if (!a || !b) return;
      const gap = gapOf(a, b);
      const mid = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
      // The view moves with the fingers' midpoint, then zooms by how far the fingers spread or close.
      panX += mid.x - pinch.x;
      panY += mid.y - pinch.y;
      if (pinch.gap > 0) zoomTo(scale * (gap / pinch.gap), mid.x, mid.y);
      pinch = { gap, x: mid.x, y: mid.y };
      schedule();
      return;
    }
    if (dragging) {
      const point = toWorld(event.clientX, event.clientY);
      dragging.fx = point.x;
      dragging.fy = point.y;
      // A tap is a press that stays put, so what counts is how far the finger is from where it went down.
      travelled = Math.hypot(event.clientX - downAt.x, event.clientY - downAt.y);
      schedule();
      return;
    }
    if (panFrom) {
      const dx = event.clientX - panFrom.x;
      const dy = event.clientY - panFrom.y;
      panX += dx;
      panY += dy;
      panFrom = { x: event.clientX, y: event.clientY };
      travelled += Math.abs(dx) + Math.abs(dy);
      schedule();
      return;
    }
    const node = nodeAt(toWorld(event.clientX, event.clientY));
    if (node !== hovered) {
      hovered = node;
      if (canvas) canvas.style.cursor = node ? 'pointer' : 'grab';
      schedule();
    }
  }

  function onPointerUp(event: PointerEvent): void {
    pointers.delete(event.pointerId);
    if (pinch) {
      // The finger still down does not pan or tap until it is lifted and put down again.
      if (pointers.size < 2) pinch = null;
      return;
    }
    if (dragging) {
      const node = dragging;
      releaseNode();
      if (travelled < 4) open(node);
    }
    panFrom = null;
  }

  // Wheel zoom around the pointer. Needs a non-passive listener to stop page scrolling.
  $effect(() => {
    const el = canvas;
    if (!el) return;
    const onWheel = (event: WheelEvent): void => {
      event.preventDefault();
      zoomTo(scale * Math.exp(-event.deltaY * 0.0015), event.clientX, event.clientY);
      schedule();
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  });

  // Keep the canvas sized to its host.
  $effect(() => {
    const el = host;
    if (!el) return;
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(el);
    return () => observer.disconnect();
  });

  // Stop the simulation while the page is hidden; resume when it is shown again.
  $effect(() => {
    const onVisibility = (): void => {
      if (document.hidden) sim?.stop();
      else sim?.alpha(0.3).restart();
    };
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      document.removeEventListener('visibilitychange', onVisibility);
      sim?.stop();
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
    };
  });

  // Redraw with the new colours when the theme or the active tab changes.
  $effect(() => {
    void theme.value;
    void tabs.activeKey;
    schedule();
  });

  // Reload the graph when files are added, removed or renamed, and when the agent finished a
  // run: it may have remembered something.
  $effect(() => {
    void workspace.entries;
    void agent.runs.filter((run) => run.state === 'done').length;
    untrack(() => void load());
  });

  /** Centres the graph and zooms it so every node fits the canvas with a margin. False while there is nothing to fit. */
  function fitView(): boolean {
    if (nodes.length === 0 || width === 0) return false;
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const node of nodes) {
      if (node.x === undefined || node.y === undefined) continue;
      const r = radiusOf(node);
      minX = Math.min(minX, node.x - r);
      maxX = Math.max(maxX, node.x + r);
      minY = Math.min(minY, node.y - r);
      maxY = Math.max(maxY, node.y + r);
    }
    // Labels are drawn right of their node at a fixed screen size: keep room for them. A phone's
    // canvas is too narrow for the full margins: there they take a share of its width instead.
    const pad = Math.min(FIT_PADDING, width * 0.08);
    const room = Math.min(LABEL_ROOM, width * 0.3);
    const fitX = (width - 2 * pad - room) / Math.max(maxX - minX, 1);
    const fitY = (height - 2 * pad) / Math.max(maxY - minY, 1);
    scale = Math.min(MAX_FIT_ZOOM, Math.max(MIN_ZOOM, Math.min(fitX, fitY)));
    panX = -((minX + maxX) / 2) * scale - room / 2;
    panY = -((minY + maxY) / 2) * scale;
    schedule();
    return true;
  }

  function resetView(): void {
    if (!fitView()) {
      scale = 1;
      panX = 0;
      panY = 0;
      schedule();
    }
  }
</script>

<div class="graph" bind:this={host}>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <canvas
    bind:this={canvas}
    aria-label="Graph of notes, their links and what the agent remembers. Drag to pan, scroll to zoom, click a note to open it."
    onpointerdown={onPointerDown}
    onpointermove={onPointerMove}
    onpointerup={onPointerUp}
    onpointercancel={onPointerUp}
    onpointerleave={() => {
      if (!dragging && !panFrom && hovered) {
        hovered = null;
        schedule();
      }
    }}
  ></canvas>

  {#if loading}
    <p class="status"><span class="spinner"></span> Loading graph…</p>
  {:else if empty}
    <p class="status muted">No notes or links yet.</p>
  {/if}

  <div class="tools">
    <button class="chip-btn" onclick={resetView}>Reset view</button>
  </div>
</div>

<style>
  .graph {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    background: var(--bg);
  }

  canvas {
    display: block;
    cursor: grab;
    touch-action: none;
  }

  .status {
    position: absolute;
    left: max(16px, env(safe-area-inset-left, 0px));
    top: 12px;
    margin: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
  }

  /* A floating control: a menu-like chip over the canvas. */
  .tools {
    position: absolute;
    right: max(12px, env(safe-area-inset-right, 0px));
    bottom: max(12px, env(safe-area-inset-bottom, 0px));
  }

  .chip-btn {
    height: 28px;
    padding: 0 10px;
    border: 0;
    border-radius: var(--radius);
    background: var(--bg-elev);
    box-shadow: var(--shadow);
    color: var(--text);
    font: inherit;
    font-size: var(--font-size-ui);
    font-weight: 500;
  }

  .chip-btn:hover {
    background: var(--bg-hover);
  }

  .chip-btn:active {
    background: var(--bg-active);
  }

  /* A finger: Reset view is a 44 px button. Mouse sizes stay above. */
  @media (pointer: coarse) {
    .chip-btn {
      height: var(--target-size);
      padding: 0 16px;
      font-size: 14px;
    }
  }
</style>
