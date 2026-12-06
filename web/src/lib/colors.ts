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

/** The colour a token (`var(--text)`) resolves to under the current scheme, as `rgb()`. */
export function colorOf(token: string): string {
  return resolve('color', token);
}

/** The font list a token (`var(--font-text)`) resolves to. */
export function fontOf(token: string): string {
  return resolve('fontFamily', token);
}
