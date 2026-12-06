import { copyPath, createFolder, createMinutes, createNote, deleteEntry } from '../actions';
import type { MenuEntry } from '../stores/menu.svelte';
import { workspace } from '../stores/workspace.svelte';
import { dirname } from '../util';

/** The context menu of a file or folder, shared by the tree rows and the top bar's More button. */
export function fileMenu(path: string, rename: () => void): MenuEntry[] {
  const entry = workspace.entry(path);
  const dir = entry?.kind === 'folder' ? path : dirname(path);
  const recording = entry?.kind === 'audio' || entry?.kind === 'video';
  return [
    { label: 'New note here', run: () => createNote(dir) },
    { label: 'New folder here', run: () => createFolder(dir) },
    'separator',
    { label: 'Rename…', run: rename },
    { label: 'Copy path', run: () => copyPath(path) },
    ...(recording ? [{ label: 'Write meeting minutes', run: () => createMinutes(path) }] : []),
    'separator',
    { label: 'Delete…', danger: true, run: () => deleteEntry(path) },
  ];
}
