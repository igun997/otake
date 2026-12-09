<script lang="ts">
  import { untrack } from 'svelte';
  import { openLink, uploadFiles } from '../actions';
  import { createEditor, type EditorHandle } from '../editor/create-editor';
  import type { NoteDoc } from '../stores/docs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';

  // A read-only note shows its text without a caret: the workspace is one the caller may only read.
  let { doc, readOnly = false }: { doc: NoteDoc; readOnly?: boolean } = $props();

  let host = $state<HTMLDivElement>();
  let editor: EditorHandle | null = null;

  $effect(() => {
    const el = host;
    if (!el) return;
    const handle = createEditor(
      el,
      untrack(() => doc.text),
      {
        onChange: (text) => doc.edit(text),
        onBlur: () => void doc.flush(),
        onOpenLink: (target) => void openLink(target, doc.path),
        linkNames: () => workspace.linkNames,
        upload: (files) => uploadFiles(files),
      },
      untrack(() => readOnly),
    );
    editor = handle;
    return () => {
      handle.destroy();
      editor = null;
    };
  });

  // A new note, or a title finished in Editing mode, leaves the cursor in the body.
  $effect(() => {
    if (!editor || ui.editorFocusPath !== doc.path) return;
    ui.editorFocusPath = null;
    editor.focus();
  });

  // The file was replaced from disk: show the new text.
  $effect(() => {
    void doc.version;
    untrack(() => editor?.setText(doc.text));
  });

  // "Find in note" from the top bar's menu: the way to the find bar without a keyboard.
  let findSeen = untrack(() => ui.findSeq);
  $effect(() => {
    const seq = ui.findSeq;
    if (seq === findSeen) return;
    findSeen = seq;
    untrack(() => editor?.find());
  });

  // Outline and backlink clicks scroll the editor to a line.
  $effect(() => {
    const req = ui.scrollRequest;
    if (!req || req.path !== doc.path) return;
    ui.scrollRequest = null;
    untrack(() => editor?.scrollToLine(req.line));
  });
</script>

<div class="editor" bind:this={host}></div>

<style>
  /* The editor is as tall as its text: the note page scrolls. */
  .editor :global(.cm-editor) {
    min-height: 60dvh;
  }
</style>
