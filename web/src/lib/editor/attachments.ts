import { EditorView } from '@codemirror/view';
import type { Extension } from '@codemirror/state';

function filesIn(data: DataTransfer | null): File[] {
  return data ? Array.from(data.files) : [];
}

/**
 * Pasting or dropping files uploads them to the attachments folder and inserts an embed for each.
 * `upload` stores the files and returns their names; `pos` is where the embeds go.
 */
export function fileInsertion(upload: (files: File[]) => Promise<string[]>): Extension {
  const insertEmbeds = (view: EditorView, pos: number, names: string[]): void => {
    if (names.length === 0) return;
    const text = names.map((name) => `![[${name}]]`).join('\n');
    const at = Math.min(pos, view.state.doc.length);
    view.dispatch({
      changes: { from: at, insert: text },
      selection: { anchor: at + text.length },
    });
  };

  const handle = (files: File[], view: EditorView, pos: number): void => {
    void upload(files).then((names) => insertEmbeds(view, pos, names));
  };

  return EditorView.domEventHandlers({
    paste(event, view) {
      const files = filesIn(event.clipboardData);
      if (files.length === 0) return false;
      event.preventDefault();
      handle(files, view, view.state.selection.main.head);
      return true;
    },
    drop(event, view) {
      const files = filesIn(event.dataTransfer);
      if (files.length === 0) return false;
      event.preventDefault();
      const pos = view.posAtCoords({ x: event.clientX, y: event.clientY }) ?? view.state.selection.main.head;
      view.focus();
      handle(files, view, pos);
      return true;
    },
  });
}
