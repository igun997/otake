import { toasts } from '../stores/toasts.svelte';
import { currentTheme } from './mermaid';

/** Export at this density, so a PNG stays sharp on high-resolution screens. */
const PNG_SCALE = 2;

/** The SVG as a standalone document. The diagram carries its own colours, so it needs nothing from the page. */
export function svgDocument(svg: SVGSVGElement): string {
  const copy = svg.cloneNode(true) as SVGSVGElement;
  copy.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
  return new XMLSerializer().serializeToString(copy);
}

export function downloadBlob(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  // The browser reads the blob when the click starts the download; the delay keeps slow starts working.
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function downloadSvg(svg: SVGSVGElement): void {
  downloadBlob(new Blob([svgDocument(svg)], { type: 'image/svg+xml' }), 'diagram.svg');
}

function loadImage(url: string): Promise<HTMLImageElement> {
  const { promise, resolve, reject } = Promise.withResolvers<HTMLImageElement>();
  const image = new Image();
  image.onload = () => resolve(image);
  image.onerror = () => reject(new Error('The diagram could not be drawn as an image.'));
  image.src = url;
  return promise;
}

function canvasToPng(canvas: HTMLCanvasElement): Promise<Blob> {
  const { promise, resolve, reject } = Promise.withResolvers<Blob>();
  canvas.toBlob((blob) => {
    if (blob) resolve(blob);
    else reject(new Error('The PNG could not be created.'));
  }, 'image/png');
  return promise;
}

/**
 * Draws the diagram at twice its size on the theme background. The SVG is self-contained (no
 * external resources, no HTML labels), so the canvas stays readable and toBlob does not refuse it.
 */
export async function downloadPng(svg: SVGSVGElement): Promise<void> {
  const { width, height } = svg.viewBox.baseVal;
  const url = URL.createObjectURL(new Blob([svgDocument(svg)], { type: 'image/svg+xml' }));
  try {
    const image = await loadImage(url);
    const canvas = document.createElement('canvas');
    canvas.width = Math.ceil(width * PNG_SCALE);
    canvas.height = Math.ceil(height * PNG_SCALE);
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('This browser cannot draw the diagram.');
    ctx.fillStyle = currentTheme().background;
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
    downloadBlob(await canvasToPng(canvas), 'diagram.png');
  } catch (err) {
    if (err instanceof DOMException && err.name === 'SecurityError') {
      throw new Error('This diagram refers to an external resource, so it cannot be exported as PNG.');
    }
    throw err;
  } finally {
    URL.revokeObjectURL(url);
  }
}

export async function copySource(source: string): Promise<void> {
  await navigator.clipboard.writeText(source);
  toasts.show('Diagram source copied.', 'ok');
}
