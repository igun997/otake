import { markdown, markdownLanguage } from '@codemirror/lang-markdown';
import { Annotation, EditorState, type Extension } from '@codemirror/state';
import { EditorView, keymap, placeholder } from '@codemirror/view';
import { indentWithTab } from '@codemirror/commands';
import { openSearchPanel, search, searchKeymap } from '@codemirror/search';
import { minimalSetup } from 'codemirror';
import { fileInsertion } from './attachments';
import { frontMatter } from './front-matter';
import { markdownLook } from './markdown-style';
import { linkHighlight, wikilinkClick, wikilinkCompletion } from './wikilinks';

/** Marks transactions that replace the buffer from disk, so they are not saved back. */
export const ExternalSync = Annotation.define<boolean>();

export type EditorHooks = {
  onChange: (text: string) => void;
  onBlur: () => void;
  onOpenLink: (target: string) => void;
  linkNames: () => Map<string, string>;
  upload: (files: File[]) => Promise<string[]>;
};

export type EditorHandle = {
  setText: (text: string) => void;
  scrollToLine: (line: number) => void;
  /** Opens the find and replace bar, as Ctrl+F does. */
  find: () => void;
  focus: () => void;
  destroy: () => void;
};

/** Source-mode Markdown editor with the note extensions (wikilinks, completion, uploads, search). */
export function createEditor(parent: HTMLElement, initial: string, hooks: EditorHooks, readOnly = false): EditorHandle {
  const extensions: Extension[] = [
    minimalSetup,
    // GitHub-flavoured Markdown: without it a task's `[x]` parses as a link, and tables as text.
    markdown({ base: markdownLanguage, extensions: frontMatter }),
    markdownLook,
    linkHighlight,
    search({ top: true }),
    keymap.of([...searchKeymap, indentWithTab]),
    EditorView.lineWrapping,
    placeholder('Start writing…'),
    wikilinkCompletion(hooks.linkNames),
    wikilinkClick(hooks.onOpenLink),
    fileInsertion(hooks.upload),
    EditorView.updateListener.of((update) => {
      if (!update.docChanged) return;
      if (update.transactions.some((tr) => tr.annotation(ExternalSync))) return;
      hooks.onChange(update.state.doc.toString());
    }),
    EditorView.domEventHandlers({
      blur: () => {
        hooks.onBlur();
        return false;
      },
    }),
  ];
  if (readOnly) extensions.push(EditorState.readOnly.of(true), EditorView.editable.of(false));

  const view = new EditorView({
    parent,
    state: EditorState.create({ doc: initial, extensions }),
  });

  return {
    setText(text) {
      const current = view.state.doc.toString();
      if (current === text) return;
      const head = Math.min(view.state.selection.main.head, text.length);
      view.dispatch({
        changes: { from: 0, to: current.length, insert: text },
        selection: { anchor: head },
        annotations: ExternalSync.of(true),
      });
    },
    scrollToLine(line) {
      const doc = view.state.doc;
      const target = doc.line(Math.min(Math.max(1, line), doc.lines));
      view.dispatch({
        selection: { anchor: target.from },
        effects: EditorView.scrollIntoView(target.from, { y: 'start' }),
      });
      view.focus();
    },
    find() {
      openSearchPanel(view);
    },
    focus() {
      view.focus();
    },
    destroy() {
      view.destroy();
    },
  };
}
