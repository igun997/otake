import { mount, unmount } from 'svelte';
import DiagramDialog from '../dialogs/DiagramDialog.svelte';
import { toasts } from '../stores/toasts.svelte';
import { errorMessage } from '../util';
import { copySource, downloadPng, downloadSvg } from './export';
import { currentTheme, renderDiagram, type Rendered } from './mermaid';

/** Rendered diagrams kept per theme, so showing the same note again does not render it again. */
const CACHE_LIMIT = 48;

/** Lucide icon bodies for the toolbar; the toolbar wraps them in an inline SVG of its own. */
const ICON = {
  expand:
    '<polyline points="15 3 21 3 21 9"/><polyline points="9 21 3 21 3 15"/><line x1="21" x2="14" y1="3" y2="10"/><line x1="3" x2="10" y1="21" y2="14"/>',
  copy: '<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>',
  download: '<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" x2="12" y1="15" y2="3"/>',
  image:
    '<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>',
} as const;

const cache = new Map<string, Rendered>();
const state = new WeakMap<HTMLElement, { themeKey: string; token: number }>();
let tokenSeq = 0;
let idSeq = 0;

/** A document-unique id for an SVG on this page. Rendered ids are replaced with these, so copies never collide. */
function nextDomId(): string {
  idSeq += 1;
  return `otake-diagram-${idSeq}`;
}

/** The theme and the source together: a diagram is drawn once per theme, and the separator keeps the pair unambiguous. */
function cacheKey(themeKey: string, source: string): string {
  return `${themeKey}\u0000${source}`;
}

function remember(key: string, rendered: Rendered): void {
  cache.set(key, rendered);
  if (cache.size > CACHE_LIMIT) {
    const oldest = cache.keys().next().value;
    if (oldest !== undefined) cache.delete(oldest);
  }
}

/** The area that holds the diagram, a pending note, or the error box. Created on first use. */
function viewOf(figure: HTMLElement): HTMLElement {
  const existing = figure.querySelector<HTMLElement>(':scope > .diagram-view');
  if (existing) return existing;
  const view = document.createElement('div');
  view.className = 'diagram-view';
  view.tabIndex = 0;
  view.setAttribute('role', 'group');
  view.setAttribute('aria-label', 'Diagram');
  figure.prepend(view);
  return view;
}

function svgOf(figure: HTMLElement): SVGSVGElement {
  const svg = viewOf(figure).querySelector('svg');
  if (!svg) throw new Error('The diagram is not rendered yet.');
  return svg;
}

/** How far a diagram may shrink to fit its column before it scrolls sideways instead. */
const MIN_SCALE = 0.6;

/** At its natural size when it fits; a wider diagram shrinks to the column, down to MIN_SCALE, then scrolls. */
function fitToContent(svg: SVGSVGElement): void {
  const { width, height } = svg.viewBox.baseVal;
  if (width <= 0 || height <= 0) return;
  svg.removeAttribute('height');
  svg.setAttribute('width', String(width));
  svg.style.width = `${width}px`;
  svg.style.maxWidth = '100%';
  svg.style.minWidth = `${Math.round(width * MIN_SCALE)}px`;
  svg.style.height = 'auto';
}

function showPending(figure: HTMLElement): void {
  figure.dataset.state = 'pending';
  const note = document.createElement('p');
  note.className = 'diagram-pending';
  note.textContent = 'Rendering diagram…';
  viewOf(figure).replaceChildren(note);
  setToolbar(figure, 'none');
}

function place(figure: HTMLElement, rendered: Rendered, source: string): void {
  // Mermaid's id is replaced so the SVG and its inner references are unique on the page.
  viewOf(figure).innerHTML = rendered.svg.replaceAll(rendered.id, nextDomId());
  const svg = viewOf(figure).querySelector('svg');
  if (!svg) {
    showError(figure, source, 'Mermaid produced no SVG.');
    return;
  }
  fitToContent(svg);
  figure.dataset.state = 'ready';
  setToolbar(figure, 'full');
}

/** The error box shows Mermaid's message and the source. Built with DOM calls, so no source text becomes markup. */
function showError(figure: HTMLElement, source: string, message: string): void {
  figure.dataset.state = 'error';
  const title = document.createElement('p');
  title.className = 'diagram-error-title';
  title.textContent = 'Diagram could not be rendered';
  const reason = document.createElement('pre');
  reason.className = 'diagram-error-message';
  reason.textContent = message;
  const code = document.createElement('pre');
  code.className = 'diagram-error-source';
  code.textContent = source;
  const box = document.createElement('div');
  box.className = 'diagram-error';
  box.append(title, reason, code);
  viewOf(figure).replaceChildren(box);
  setToolbar(figure, 'source');
}

function toolButton(label: string, paths: string, run: () => void | Promise<void>): HTMLButtonElement {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'diagram-btn';
  button.title = label;
  button.setAttribute('aria-label', label);
  button.innerHTML = `<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`;
  button.addEventListener('click', () => {
    Promise.resolve()
      .then(run)
      .catch((err: unknown) => toasts.show(errorMessage(err), 'error'));
  });
  return button;
}

/** "full": every action; "source": a failed diagram can still be copied; "none": nothing yet. */
function setToolbar(figure: HTMLElement, mode: 'full' | 'source' | 'none'): void {
  figure.querySelector(':scope > .diagram-toolbar')?.remove();
  if (mode === 'none') return;
  const source = (): string => decodeURIComponent(figure.dataset.mermaid ?? '');
  const buttons: HTMLButtonElement[] = [];
  if (mode === 'full') {
    buttons.push(toolButton('Expand', ICON.expand, () => openDialog(svgOf(figure))));
  }
  buttons.push(toolButton('Copy source', ICON.copy, () => copySource(source())));
  if (mode === 'full') {
    buttons.push(
      toolButton('Download SVG', ICON.download, () => downloadSvg(svgOf(figure))),
      toolButton('Download PNG', ICON.image, () => downloadPng(svgOf(figure))),
    );
  }
  const bar = document.createElement('div');
  bar.className = 'diagram-toolbar';
  bar.setAttribute('role', 'toolbar');
  bar.setAttribute('aria-label', 'Diagram actions');
  bar.append(...buttons);
  figure.append(bar);
}

/** Opens the diagram in a dialog with its own copy of the SVG, so both can stay in the document. */
function openDialog(svg: SVGSVGElement): void {
  const markup = svg.outerHTML.replaceAll(svg.id, nextDomId());
  const dialog = mount(DiagramDialog, {
    target: document.body,
    props: {
      svg: markup,
      onclose: () => {
        // The dialog reports its own close from inside an event; it is removed once that event is done.
        queueMicrotask(() => {
          void unmount(dialog);
        });
      },
    },
  });
}

function show(figure: HTMLElement, themeKey: string): void {
  const token = ++tokenSeq;
  state.set(figure, { themeKey, token });
  const source = decodeURIComponent(figure.dataset.mermaid ?? '');
  const hit = cache.get(cacheKey(themeKey, source));
  if (hit) {
    place(figure, hit, source);
    return;
  }
  // A theme change keeps the old drawing on screen until the new one is ready.
  if (!viewOf(figure).querySelector('svg')) showPending(figure);
  renderDiagram(source).then(
    (rendered) => {
      // A figure replaced by newer note HTML, or a newer request, must not overwrite what is current.
      if (!figure.isConnected || state.get(figure)?.token !== token) return;
      remember(cacheKey(rendered.themeKey, source), rendered);
      place(figure, rendered, source);
    },
    (err: unknown) => {
      if (!figure.isConnected || state.get(figure)?.token !== token) return;
      showError(figure, source, errorMessage(err));
    },
  );
}

/**
 * Draws the Mermaid diagrams of the Markdown placeholders in `root`. Call it after every insertion
 * of rendered note HTML, and again when the theme changes; a diagram is drawn once per theme.
 * Mermaid is imported only when a placeholder is present.
 */
export function mountDiagrams(root: HTMLElement): void {
  const figures = root.querySelectorAll<HTMLElement>('figure.diagram[data-mermaid]');
  if (figures.length === 0) return;
  const { key } = currentTheme();
  for (const figure of figures) {
    if (state.get(figure)?.themeKey === key) continue;
    show(figure, key);
  }
}
