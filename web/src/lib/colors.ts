/**
 * Concrete values for CSS tokens, for canvases and Mermaid, which cannot read `var()`.
 * `light-dark()` is only resolved in computed style, so a custom property's text is no use here:
 * the value is set on a hidden probe element and read back as the browser draws it.
 */
let probe: HTMLSpanElement | null = null;

function resolve(property: 'color' | 'fontFamily', value: string): string {
  if (!probe) {
    probe = document.createElement('span');
    probe.setAttribute('aria-hidden', 'true');
    probe.style.cssText = 'position:absolute;visibility:hidden;pointer-events:none;width:0;height:0;overflow:hidden';
    document.body.append(probe);
  }
  probe.style[property] = value;
  return getComputedStyle(probe)[property];
}

let pixel: CanvasRenderingContext2D | null = null;

/**
 * A computed colour as `rgb()`. A browser answers a colour written in `oklch()` in `oklch()`, which
 * Mermaid's colour parser does not read; a canvas pixel is sRGB whatever the colour was written in.
 * The alpha is taken from the text and the colour drawn without it: a pixel that is nearly clear
 * does not give its colour back exactly.
 */
function toRgb(color: string): string {
  if (color.startsWith('rgb')) return color;
  pixel ??= document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  if (!pixel) return color;
  const alpha = /\s*\/\s*([\d.]+)(%?)\s*\)$/.exec(color);
  // A colour the canvas does not read leaves the style as it was: black, not the colour before.
  pixel.fillStyle = '#000';
  pixel.fillStyle = alpha ? `${color.slice(0, alpha.index)})` : color;
  pixel.fillRect(0, 0, 1, 1);
  const [r, g, b] = pixel.getImageData(0, 0, 1, 1).data;
  if (!alpha) return `rgb(${r}, ${g}, ${b})`;
  return `rgba(${r}, ${g}, ${b}, ${Number(alpha[1]) / (alpha[2] ? 100 : 1)})`;
}

/** The colour a token (`var(--text)`) resolves to under the current scheme, as `rgb()`. */
export function colorOf(token: string): string {
  return toRgb(resolve('color', token));
}

/** The font list a token (`var(--font-text)`) resolves to. */
export function fontOf(token: string): string {
  return resolve('fontFamily', token);
}
