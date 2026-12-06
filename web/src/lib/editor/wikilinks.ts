import { autocompletion, type Completion, type CompletionContext, type CompletionResult } from '@codemirror/autocomplete';
import { Decoration, EditorView, MatchDecorator, ViewPlugin, type DecorationSet, type ViewUpdate } from '@codemirror/view';
import type { Extension } from '@codemirror/state';

const LINK_OR_TAG = /\[\[[^[\]\n]+?\]\]|(?<=^|[\s([{,;])#[\p{L}\p{N}_\-/]*[\p{L}_\-/][\p{L}\p{N}_\-/]*/gu;
const WIKI_AT = /\[\[([^[\]\n]+?)\]\]/g;

const decorator = new MatchDecorator({
  regexp: LINK_OR_TAG,
  decoration: (match) =>
    Decoration.mark({ class: match[0].startsWith('[[') ? 'cm-wikilink' : 'cm-tag' }),
});

/** Colours [[wikilinks]] and #tags in the source editor. */
export const linkHighlight = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;

    constructor(view: EditorView) {
      this.decorations = decorator.createDeco(view);
    }

    update(update: ViewUpdate): void {
      this.decorations = decorator.updateDeco(update, this.decorations);
    }
  },
  {
    decorations: (plugin) => plugin.decorations,
  },
);

/** Ctrl/Cmd+click on a [[wikilink]] opens its target. Returns true when the click was handled. */
export function wikilinkClick(open: (target: string) => void): Extension {
  return EditorView.domEventHandlers({
    click(event, view) {
      if (!(event.ctrlKey || event.metaKey) || event.button !== 0) return false;
      const pos = view.posAtCoords({ x: event.clientX, y: event.clientY });
      if (pos === null) return false;
      const line = view.state.doc.lineAt(pos);
      const offset = pos - line.from;
      WIKI_AT.lastIndex = 0;
      for (const m of line.text.matchAll(WIKI_AT)) {
        const start = m.index ?? 0;
        if (offset < start || offset > start + m[0].length) continue;
        const inner = m[1] ?? '';
        const pipe = inner.indexOf('|');
        const target = (pipe < 0 ? inner : inner.slice(0, pipe)).trim();
        if (!target) return false;
        event.preventDefault();
        open(target);
        return true;
      }
      return false;
    },
  });
}

/**
 * Completes [[ with note and file names from the workspace index. Applying a name adds the closing ]]
 * unless it is already there.
 */
export function wikilinkCompletion(names: () => Map<string, string>): Extension {
  return autocompletion({
    activateOnTyping: true,
    override: [
      (context: CompletionContext): CompletionResult | null => {
        const before = context.matchBefore(/\[\[[^[\]|#\n]*/);
        if (!before) return null;
        const options: Completion[] = [];
        for (const [path, name] of names()) {
          options.push({
            label: name,
            detail: path,
            type: path.toLowerCase().endsWith('.md') ? 'text' : 'namespace',
            apply: (view, _completion, from, to) => {
              const after = view.state.sliceDoc(to, to + 2);
              const insert = after === ']]' ? name : `${name}]]`;
              view.dispatch({
                changes: { from, to, insert },
                selection: { anchor: from + name.length + 2 },
              });
            },
          });
        }
        return { from: before.from + 2, options, validFor: /^[^[\]|#\n]*$/ };
      },
    ],
  });
}
