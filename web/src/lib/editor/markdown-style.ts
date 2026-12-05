import { HighlightStyle, syntaxHighlighting } from '@codemirror/language';
import { EditorView } from '@codemirror/view';
import { tags } from '@lezer/highlight';
import { frontMatterTag } from './front-matter';

/** Source-mode look: bigger headings, emphasis, dimmed markup, coloured links. */
const markdownHighlight = HighlightStyle.define([
  { tag: tags.heading1, fontSize: '1.75em', fontWeight: '700', lineHeight: '1.3' },
  { tag: tags.heading2, fontSize: '1.5em', fontWeight: '700', lineHeight: '1.3' },
  { tag: tags.heading3, fontSize: '1.3em', fontWeight: '650' },
  { tag: [tags.heading4, tags.heading5, tags.heading6], fontSize: '1.15em', fontWeight: '650' },
  { tag: tags.heading, color: 'var(--text)' },
  { tag: tags.emphasis, fontStyle: 'italic' },
  { tag: tags.strong, fontWeight: '700' },
  { tag: tags.strikethrough, textDecoration: 'line-through' },
  { tag: tags.link, color: 'var(--link)' },
  { tag: tags.url, color: 'var(--link)' },
  { tag: tags.monospace, fontFamily: 'var(--font-mono)', color: 'var(--accent-strong)' },
  { tag: tags.quote, color: 'var(--text-muted)', fontStyle: 'italic' },
  { tag: tags.list, color: 'var(--text-muted)' },
  { tag: tags.processingInstruction, color: 'var(--text-faint)' },
  { tag: tags.meta, color: 'var(--text-faint)' },
  { tag: frontMatterTag, color: 'var(--text-faint)', fontFamily: 'var(--font-mono)', fontSize: '0.92em', fontWeight: 'normal' },
]);

/** Layout and colours of the editor surface, all from the theme tokens. */
const editorTheme = EditorView.theme({
  '&': {
    height: '100%',
    backgroundColor: 'var(--bg)',
    color: 'var(--text)',
  },
  '.cm-scroller': {
    fontFamily: 'var(--font-text)',
    fontSize: 'var(--font-size-text)',
    lineHeight: '1.65',
    overflow: 'auto',
  },
  '.cm-content': {
    maxWidth: '760px',
    margin: '0 auto',
    padding: '28px 48px 48vh',
    caretColor: 'var(--text)',
  },
  '.cm-line': {
    padding: '0',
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
    backgroundColor: 'var(--accent-soft)',
  },
  '.cm-wikilink': {
    color: 'var(--link)',
  },
  '.cm-tag': {
    color: 'var(--accent-strong)',
  },
  '.cm-panels': {
    backgroundColor: 'var(--bg-elev)',
    color: 'var(--text)',
    borderColor: 'var(--border)',
  },
  '.cm-search input, .cm-panel input, .cm-panel button': {
    font: 'inherit',
    color: 'var(--text)',
  },
  '.cm-search input, .cm-panel input': {
    backgroundColor: 'var(--bg-input)',
    border: '1px solid var(--border-strong)',
    borderRadius: 'var(--radius)',
  },
  '.cm-panel button': {
    backgroundColor: 'var(--bg-elev)',
    border: '1px solid var(--border-strong)',
    borderRadius: 'var(--radius)',
  },
  '.cm-tooltip': {
    backgroundColor: 'var(--bg-elev)',
    color: 'var(--text)',
    border: '1px solid var(--border-strong)',
    borderRadius: 'var(--radius-lg)',
    boxShadow: 'var(--shadow)',
  },
  // CodeMirror's own rules are `.cm-tooltip.cm-tooltip-autocomplete > ul`;
  // anything less specific loses to them.
  '.cm-tooltip.cm-tooltip-autocomplete > ul': {
    fontFamily: 'var(--font-ui)',
    fontSize: 'var(--font-size-ui)',
    padding: '4px',
  },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li': {
    padding: '4px 10px',
    borderRadius: 'var(--radius)',
  },
  '.cm-tooltip.cm-tooltip-autocomplete > ul > li[aria-selected]': {
    backgroundColor: 'var(--accent-soft)',
    color: 'var(--text)',
  },
  '.cm-completionDetail': {
    color: 'var(--text-faint)',
    marginLeft: '0.6em',
    fontStyle: 'normal',
    fontSize: '0.9em',
  },
});

export const markdownLook = [syntaxHighlighting(markdownHighlight), editorTheme];
