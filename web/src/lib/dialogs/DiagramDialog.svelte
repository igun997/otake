<script lang="ts">
  import { RotateCcw, ZoomIn, ZoomOut } from '@lucide/svelte';
  import Modal from '../ui/Modal.svelte';

  // The SVG is the sanitized copy made by the diagram renderer, with its own id.
  let { svg, onclose }: { svg: string; onclose: () => void } = $props();

  const MIN_SCALE = 0.1;
  const MAX_SCALE = 8;
  const FIT_MAX_SCALE = 2;
  const PAN_STEP = 40;

  let open = $state(true);
  let viewport = $state<HTMLDivElement>();
  let stage = $state<HTMLDivElement>();
  let scale = $state(1);
  let x = $state(0);
  let y = $state(0);
  let dragging = $state(false);
  let drag: { id: number; startX: number; startY: number; originX: number; originY: number } | null = null;

  const percent = $derived(Math.round(scale * 100));

  /** Shows the whole diagram, centred; small diagrams grow, up to twice their size. */
  function fit(): void {
    const svgEl = stage?.querySelector('svg');
    if (!viewport || !svgEl) return;
    const { width, height } = svgEl.viewBox.baseVal;
    if (width <= 0 || height <= 0) return;
    const vw = viewport.clientWidth;
    const vh = viewport.clientHeight;
    scale = Math.min(vw / width, vh / height, FIT_MAX_SCALE);
    x = (vw - width * scale) / 2;
    y = (vh - height * scale) / 2;
  }

  /** Zooms by `factor` keeping the point (px, py) of the viewport in place. */
  function zoomAt(px: number, py: number, factor: number): void {
    const next = Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale * factor));
    const ratio = next / scale;
    x = px - (px - x) * ratio;
    y = py - (py - y) * ratio;
    scale = next;
  }

  function zoomCentre(factor: number): void {
    if (!viewport) return;
    zoomAt(viewport.clientWidth / 2, viewport.clientHeight / 2, factor);
  }

  // The dialog is laid out after this component mounts; fitting in the next frame measures the real viewport.
  $effect(() => {
    if (viewport && stage) requestAnimationFrame(fit);
  });

  // Wheel zoom needs a non-passive listener so the page does not scroll behind the diagram.
  $effect(() => {
    const el = viewport;
    if (!el) return;
    const onWheel = (event: WheelEvent): void => {
      event.preventDefault();
      const rect = el.getBoundingClientRect();
      zoomAt(event.clientX - rect.left, event.clientY - rect.top, Math.exp(-event.deltaY * 0.0015));
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  });

  function onPointerDown(event: PointerEvent): void {
    if (event.button !== 0 || !viewport) return;
    drag = { id: event.pointerId, startX: event.clientX, startY: event.clientY, originX: x, originY: y };
    dragging = true;
    viewport.setPointerCapture(event.pointerId);
  }

  function onPointerMove(event: PointerEvent): void {
    if (!drag || drag.id !== event.pointerId) return;
    x = drag.originX + event.clientX - drag.startX;
    y = drag.originY + event.clientY - drag.startY;
  }

  function onPointerEnd(event: PointerEvent): void {
    if (drag?.id !== event.pointerId) return;
    drag = null;
    dragging = false;
  }

  // Keyboard: + and - zoom, 0 fits, arrows pan. Escape closes the dialog (handled by the native dialog).
  function onKeydown(event: KeyboardEvent): void {
    switch (event.key) {
      case '+':
      case '=':
        zoomCentre(1.25);
        break;
      case '-':
      case '_':
        zoomCentre(0.8);
        break;
      case '0':
        fit();
        break;
      case 'ArrowLeft':
        x += PAN_STEP;
        break;
      case 'ArrowRight':
        x -= PAN_STEP;
        break;
      case 'ArrowUp':
        y += PAN_STEP;
        break;
      case 'ArrowDown':
        y -= PAN_STEP;
        break;
      default:
        return;
    }
    event.preventDefault();
  }
</script>

<Modal bind:open title="Diagram" width="lg" bare {onclose}>
  <div class="diagram-dialog">
    <div class="controls" role="toolbar" aria-label="Zoom">
      <button type="button" class="icon-btn" aria-label="Zoom out" title="Zoom out (-)" onclick={() => zoomCentre(0.8)}>
        <ZoomOut size={16} aria-hidden="true" />
      </button>
      <span class="zoom" aria-live="polite">{percent}%</span>
      <button type="button" class="icon-btn" aria-label="Zoom in" title="Zoom in (+)" onclick={() => zoomCentre(1.25)}>
        <ZoomIn size={16} aria-hidden="true" />
      </button>
      <button type="button" class="icon-btn" aria-label="Fit to view" title="Fit to view (0)" onclick={fit}>
        <RotateCcw size={16} aria-hidden="true" />
      </button>
    </div>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions: the pan and zoom surface is the keyboard target for its own controls -->
    <div
      class="viewport"
      class:dragging
      bind:this={viewport}
      role="application"
      tabindex="0"
      aria-label="Diagram viewer. Drag or use the arrow keys to pan; plus and minus zoom; 0 fits the diagram."
      onpointerdown={onPointerDown}
      onpointermove={onPointerMove}
      onpointerup={onPointerEnd}
      onpointercancel={onPointerEnd}
      onkeydown={onKeydown}
    >
      <div class="stage" bind:this={stage} style:transform="translate({x}px, {y}px) scale({scale})">
        {@html svg}
      </div>
    </div>
  </div>
</Modal>

<style>
  .diagram-dialog {
    position: relative;
    display: flex;
    flex-direction: column;
    height: min(72dvh, 720px);
    min-height: 0;
    background: var(--bg);
  }

  .controls {
    position: absolute;
    top: 12px;
    left: 12px;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 4px;
    border-radius: var(--radius-lg);
    background: var(--bg-elev);
    box-shadow: var(--shadow);
  }

  .zoom {
    min-width: 48px;
    text-align: center;
    font-size: 12px;
    color: var(--text-muted);
    font-variant-numeric: tabular-nums;
  }

  .viewport {
    position: relative;
    flex: 1 1 auto;
    min-height: 0;
    overflow: hidden;
    background: var(--bg);
    cursor: grab;
    touch-action: none;
  }

  .viewport.dragging {
    cursor: grabbing;
  }

  .viewport:focus-visible {
    outline: none;
    box-shadow: var(--focus-ring);
  }

  .stage {
    position: absolute;
    top: 0;
    left: 0;
    transform-origin: 0 0;
  }

  .stage :global(svg) {
    display: block;
    max-width: none;
  }

  /* A phone: the diagram takes the rest of the window. A touch screen: the zoom buttons are 44 px
     targets, so they keep 8 px apart. */
  @media (max-width: 767px) {
    .diagram-dialog {
      flex: 1 1 auto;
      height: auto;
    }
  }

  @media (pointer: coarse) {
    .controls {
      gap: 8px;
    }
  }
</style>
