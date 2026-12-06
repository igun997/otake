import DOMPurify from 'dompurify';
import type { Mermaid, MermaidConfig } from 'mermaid';
import { colorOf, fontOf } from '../colors';
import { theme } from '../stores/theme.svelte';

/** Page colours Mermaid draws with, as the theme's CSS custom properties name them. */
const COLOR_VARS = {
  bg: '--bg',
  bgSidebar: '--bg-sidebar',
  bgElev: '--bg-elev',
  bgHover: '--bg-hover',
  border: '--border',
  borderStrong: '--border-strong',
  text: '--text',
  textMuted: '--text-muted',
  textFaint: '--text-faint',
  accent: '--accent',
  accentStrong: '--accent-strong',
  accentContrast: '--accent-contrast',
  link: '--link',
  danger: '--danger',
  warn: '--warn',
  ok: '--ok',
  graphAttach: '--graph-attach',
} as const;

type Colors = Record<keyof typeof COLOR_VARS, string>;

/** The current theme: a key that changes with any colour, the background, and Mermaid's configuration. */
export type DiagramTheme = { key: string; background: string; config: MermaidConfig };

/** A rendered diagram. `id` is the id Mermaid gave the SVG root and every reference inside it uses. */
export type Rendered = { svg: string; id: string; themeKey: string };

function themeConfig(colors: Colors, font: string, darkMode: boolean): MermaidConfig {
  const c = colors;
  return {
    // Diagram text is never HTML: labels are SVG text, and strict mode keeps directives from relaxing this.
    securityLevel: 'strict',
    startOnLoad: false,
    htmlLabels: false,
    // Without this Mermaid appends its own "Syntax error in text" SVG to the document on failure.
    suppressErrorRendering: true,
    theme: 'base',
    // The default look draws a drop shadow under every node.
    look: 'classic',
    darkMode,
    fontFamily: font,
    themeVariables: {
      background: c.bg,
      fontFamily: font,
      // Nodes sit on the sidebar tone, outlined in the strong hairline; edges are muted text.
      primaryColor: c.bgSidebar,
      primaryTextColor: c.text,
      primaryBorderColor: c.borderStrong,
      secondaryColor: c.bgHover,
      secondaryTextColor: c.text,
      secondaryBorderColor: c.borderStrong,
      tertiaryColor: c.bgHover,
      tertiaryTextColor: c.text,
      tertiaryBorderColor: c.border,
      mainBkg: c.bgSidebar,
      nodeBorder: c.borderStrong,
      nodeTextColor: c.text,
      lineColor: c.textMuted,
      defaultLinkColor: c.textMuted,
      textColor: c.text,
      titleColor: c.text,
      labelColor: c.text,
      labelTextColor: c.text,
      edgeLabelBackground: c.bg,
      clusterBkg: c.bgSidebar,
      clusterBorder: c.border,
      noteBkgColor: c.bgSidebar,
      noteTextColor: c.text,
      noteBorderColor: c.borderStrong,
      actorBkg: c.bgSidebar,
      actorBorder: c.borderStrong,
      actorTextColor: c.text,
      actorLineColor: c.textMuted,
      signalColor: c.text,
      signalTextColor: c.text,
      labelBoxBkgColor: c.bgSidebar,
      labelBoxBorderColor: c.borderStrong,
      loopTextColor: c.textMuted,
      activationBkgColor: c.bgHover,
      activationBorderColor: c.borderStrong,
      sequenceNumberColor: c.accentContrast,
      transitionColor: c.textMuted,
      transitionLabelColor: c.text,
      specialStateColor: c.accent,
      classText: c.text,
      sectionBkgColor: c.bgSidebar,
      sectionBkgColor2: c.bg,
      altSectionBkgColor: c.bg,
      gridColor: c.border,
      todayLineColor: c.warn,
      taskBkgColor: c.accent,
      taskBorderColor: c.accentStrong,
      taskTextColor: c.accentContrast,
      taskTextLightColor: c.text,
      taskTextDarkColor: c.text,
      taskTextOutsideColor: c.text,
      activeTaskBkgColor: c.link,
      activeTaskBorderColor: c.link,
      doneTaskBkgColor: c.textFaint,
      doneTaskBorderColor: c.textMuted,
      critBkgColor: c.danger,
      critBorderColor: c.danger,
      errorBkgColor: c.danger,
      errorTextColor: c.bg,
      pie1: c.accent,
      pie2: c.link,
      pie3: c.warn,
      pie4: c.ok,
      pie5: c.danger,
      pie6: c.graphAttach,
      pie7: c.accentStrong,
      pie8: c.textMuted,
      pie9: c.borderStrong,
      pie10: c.textFaint,
      pie11: c.bgHover,
      pie12: c.bgSidebar,
      pieTitleTextColor: c.text,
      pieSectionTextColor: c.accentContrast,
      pieLegendTextColor: c.text,
      pieStrokeColor: c.bg,
      pieOuterStrokeColor: c.borderStrong,
      pieOpacity: '1',
      git0: c.accent,
      git1: c.link,
      git2: c.warn,
      git3: c.ok,
      git4: c.danger,
      git5: c.graphAttach,
      git6: c.textMuted,
      git7: c.accentStrong,
      gitBranchLabel0: c.accentContrast,
      gitBranchLabel1: c.accentContrast,
      gitBranchLabel2: c.accentContrast,
      gitBranchLabel3: c.accentContrast,
      gitBranchLabel4: c.accentContrast,
      gitBranchLabel5: c.accentContrast,
      gitBranchLabel6: c.accentContrast,
      gitBranchLabel7: c.accentContrast,
    },
  };
}

/**
 * Reads the theme as Mermaid needs it: concrete colours for the scheme on screen. Called before
 * every render, so a theme change is picked up.
 */
export function currentTheme(): DiagramTheme {
  const colors = {} as Colors;
  for (const name of Object.keys(COLOR_VARS) as (keyof Colors)[]) {
    colors[name] = colorOf(`var(${COLOR_VARS[name]})`);
  }
  const font = fontOf('var(--font-text)');
  const darkMode = theme.value === 'dark';
  return {
    key: `${darkMode ? 'dark' : 'light'}\u0000${font}\u0000${Object.values(colors).join('\u0000')}`,
    background: colors.bg,
    config: themeConfig(colors, font, darkMode),
  };
}

let mermaidLoad: Promise<Mermaid> | null = null;

/** Imports Mermaid on first use, so a note without diagrams never downloads it. A failed import can be retried. */
function loadMermaid(): Promise<Mermaid> {
  mermaidLoad ??= import('mermaid').then(
    (mod) => mod.default,
    (err: unknown) => {
      mermaidLoad = null;
      throw err;
    },
  );
  return mermaidLoad;
}

// Mermaid keeps shared state while it renders, so renders run one after another.
let queue: Promise<unknown> = Promise.resolve();
let appliedKey = '';
let renderSeq = 0;

/**
 * Sanitizes the SVG Mermaid produced. Strict mode already sanitizes, and this pass keeps the SVG
 * output inside the same rule even if a Mermaid version changes that. Styles must survive: the
 * diagram's colours are a `<style>` element inside the SVG.
 */
function sanitizeSvg(svg: string): string {
  return DOMPurify.sanitize(svg, {
    USE_PROFILES: { svg: true, svgFilters: true },
    ADD_TAGS: ['style'],
  });
}

/**
 * Renders one diagram under the theme current when its turn comes. Rejects with Mermaid's own
 * message when the source is invalid. Nothing is added to the document.
 */
export function renderDiagram(source: string): Promise<Rendered> {
  const run = queue.then(async (): Promise<Rendered> => {
    const mermaid = await loadMermaid();
    const current = currentTheme();
    if (current.key !== appliedKey) {
      mermaid.initialize(current.config);
      appliedKey = current.key;
    }
    renderSeq += 1;
    const id = `otake-render-${renderSeq}`;
    const { svg } = await mermaid.render(id, source);
    return { svg: sanitizeSvg(svg), id, themeKey: current.key };
  });
  queue = run.catch(() => undefined);
  return run;
}
