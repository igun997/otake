import { HighlightStyle, syntaxHighlighting } from '@codemirror/language';
import { EditorView } from '@codemirror/view';
import { tags } from '@lezer/highlight';
import { frontMatterTag } from './front-matter';

/** Source-mode Markdown: the reader's heading sizes and weights, faint marks, underlined links. */
const markdownHighlight = HighlightStyle.define([
  { tag: tags.heading1, fontSize: '1.875em', fontWeight: '600', lineHeight: '1.3' },
  { tag: tags.heading2, fontSize: '1.5em', fontWeight: '600', lineHeight: '1.3' },
  { tag: tags.heading3, fontSize: '1.25em', fontWeight: '600', lineHeight: '1.3' },
  { tag: [tags.heading4, tags.heading5, tags.heading6], fontWeight: '600' },
  { tag: tags.heading, color: 'var(--text)' },
  { tag: tags.emphasis, fontStyle: 'italic' },
  { tag: tags.strong, fontWeight: '600' },
  { tag: tags.strikethrough, textDecoration: 'line-through' },
  { tag: tags.link, color: 'var(--text)', textDecoration: 'underline', textDecorationColor: 'var(--link-underline)' },
  { tag: tags.url, color: 'var(--text-faint)' },
  { tag: tags.monospace, fontFamily: 'var(--font-mono)', fontSize: '0.85em', color: 'var(--text)' },
  { tag: tags.quote, color: 'var(--text)' },
  { tag: tags.processingInstruction, color: 'var(--text-faint)' },
  { tag: tags.meta, color: 'var(--text-faint)' },
  {
    tag: frontMatterTag,
    color: 'var(--text-muted)',
    fontFamily: 'var(--font-mono)',
    fontSize: '0.875em',
    fontWeight: 'normal',
  },
]);

/** Layout and colours of the editor surface, all from the theme tokens. */
const editorTheme = EditorView.theme({
  // The page scrolls, not the editor: the title and the note share one column.
  '&': {
    height: 'auto',
    backgroundColor: 'transparent',
    color: 'var(--text)',
  },
  '.cm-scroller': {
    overflow: 'visible',
    fontFamily: 'var(--font-text)',
    fontSize: 'var(--font-size-text)',
    lineHeight: '1.5',
  },
  '.cm-content': {
    padding: '0',
    caretColor: 'var(--text)',
  },
  '.cm-line': {
    padding: '0',
  },
  '.cm-activeLine, .cm-activeLineGutter': {
    backgroundColor: 'transparent',
  },
  '&.cm-focused': {
    outline: 'none',
  },
  '.cm-content:focus, .cm-content:focus-visible': {
    outline: 'none',
    boxShadow: 'none',
  },
  '.cm-placeholder': {
    color: 'var(--text-faint)',
  },
  '.cm-cursor, .cm-dropCursor': {
    borderLeftColor: 'var(--text)',
  },
  '.cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection': {
    backgroundColor: 'var(--selection)',
  },
  '.cm-wikilink': {
    color: 'var(--text)',
    textDecoration: 'underline',
    textDecorationColor: 'var(--link-underline)',
  },
  '.cm-tag': {
    color: 'var(--text)',
    backgroundColor: 'var(--bg-tag)',
    borderRadius: 'var(--radius-sm)',
  },
  '.cm-panels': {
    backgroundColor: 'var(--bg-elev)',
    color: 'var(--text)',
    borderColor: 'var(--border)',
  },
  '.cm-panels.cm-panels-top': {
    borderBottom: '1px solid var(--border)',
  },
  // Search inputs and buttons match the shared `.input` and `.btn` controls.
  '.cm-search input, .cm-panel input': {
    height: '32px',
    padding: '0 10px',
    font: 'inherit',
    fontSize: 'var(--font-size-ui)',
    color: 'var(--text)',
    backgroundColor: 'var(--bg-input)',
    border: '1px solid var(--border-strong)',
    borderRadius: 'var(--radius)',
    minWidth: '0',
  },
  '.cm-search input:focus-visible, .cm-panel input:focus-visible': {
    boxShadow: 'var(--focus-ring)',
  },
  '.cm-panel button': {
    height: '32px',
    padding: '0 12px',
    font: 'inherit',
    fontSize: 'var(--font-size-ui)',
    fontWeight: '500',
    color: 'var(--text)',
    backgroundColor: 'transparent',
    // The editor's own buttons come with a gradient; these are the app's flat ones.
    backgroundImage: 'none',
    border: '1px solid var(--border-strong)',
    borderRadius: 'var(--radius)',
  },
  '.cm-panel button:hover': {
    backgroundColor: 'var(--bg-hover)',
  },
  '.cm-tooltip': {
    backgroundColor: 'var(--bg-elev)',
    color: 'var(--text)',
    border: '0',
    borderRadius: 'var(--radius-lg)',
    boxShadow: 'var(--shadow)',
  },
  // A Notion menu: 28px rows, 6px radius, the hover tone for the selected row.
  // CodeMirror's own rules are `.cm-tooltip.cm-tooltip-autocomplete > ul`;
  // anything less specific loses to them.
  '.cm-tooltip.cm-tooltip-autocomplete': {
    minWidth: '220px',
  },
  '.cm-tooltip.cm-tooltip-autocomplete > ul': {
    fontFamily: 'var(--font-ui)',
    fontSize: 'var(--font-size-ui)',
    padding: '4px',
  },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li': {
    display: 'flex',
    alignItems: 'center',
    gap: '8px',
    height: '28px',
    padding: '0 8px',
    lineHeight: '28px',
    borderRadius: 'var(--radius)',
    color: 'var(--text)',
  },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]': {
    backgroundColor: 'var(--bg-hover)',
    color: 'var(--text)',
  },
  '.cm-completionIcon': {
    color: 'var(--icon)',
    opacity: '1',
  },
  '.cm-completionDetail': {
    marginLeft: 'auto',
    paddingLeft: '12px',
    color: 'var(--text-muted)',
    fontStyle: 'normal',
    fontSize: '12px',
  },
  // A finger needs 44 px rows and fields; the mouse keeps the compact sizes above. The completion
  // list never wider than the window, so a long note name still fits a 360 px screen.
  '@media (pointer: coarse)': {
    '.cm-search input, .cm-panel input': {
      height: '44px',
      // Below 16 px, iOS zooms the page in when the field takes focus.
      fontSize: '16px',
    },
    '.cm-panel button': {
      height: '44px',
      padding: '0 16px',
    },
    // The find bar on a phone: each field takes a row of its own, the buttons and switches wrap
    // under it with room between them, and the close button keeps the top right corner.
    '.cm-panel.cm-search': {
      position: 'relative',
      display: 'flex',
      flexWrap: 'wrap',
      alignItems: 'center',
      gap: '8px',
      padding: '8px 52px 8px 8px',
    },
    '.cm-panel.cm-search br': {
      display: 'none',
    },
    '.cm-panel.cm-search input.cm-textfield': {
      flex: '1 1 100%',
      margin: '0',
    },
    '.cm-panel.cm-search .cm-button': {
      margin: '0',
    },
    '.cm-panel.cm-search label': {
      display: 'inline-flex',
      alignItems: 'center',
      gap: '8px',
      minHeight: '44px',
      margin: '0 4px 0 0',
      fontSize: '14px',
    },
    '.cm-panel.cm-search input[type=checkbox]': {
      width: '20px',
      height: '20px',
      margin: '0',
      padding: '0',
    },
    '.cm-panel.cm-search button[name=close]': {
      position: 'absolute',
      top: '8px',
      right: '4px',
      width: '44px',
      height: '44px',
      padding: '0',
      border: '0',
      fontSize: '22px',
      color: 'var(--text-muted)',
    },
    '.cm-tooltip.cm-tooltip-autocomplete': {
      maxWidth: 'calc(100vw - 16px)',
    },
    '.cm-tooltip.cm-tooltip-autocomplete > ul > li': {
      height: '44px',
      lineHeight: '44px',
    },
    // A long note path is cut short, so the name beside it keeps its place in a narrow list.
    '.cm-completionLabel': {
      minWidth: '0',
    },
    '.cm-completionDetail': {
      minWidth: '0',
      overflow: 'hidden',
      textOverflow: 'ellipsis',
      whiteSpace: 'nowrap',
    },
  },
});

export const markdownLook = [syntaxHighlighting(markdownHighlight), editorTheme];
