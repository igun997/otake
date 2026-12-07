import { copyPath, createFolder, createMinutes, createNote, deleteEntry, exportNote } from '../actions';
import type { MenuEntry } from '../stores/menu.svelte';
import { session } from '../stores/session.svelte';
import { workspace } from '../stores/workspace.svelte';
import { dirname } from '../util';

/**
 * The context menu of a file or folder, shared by the tree rows and the top bar's More button. In a
 * workspace the caller may only read, it offers only what changes nothing.
 */
export function fileMenu(path: string, rename: () => void): MenuEntry[] {
  const entry = workspace.entry(path);
  const dir = entry?.kind === 'folder' ? path : dirname(path);
  const recording = entry?.kind === 'audio' || entry?.kind === 'video';
  const exports: MenuEntry[] =
    entry?.kind !== 'note'
      ? []
      : [
          'separator',
          { label: 'Export as Word (.docx)', run: () => exportNote(path, 'docx') },
          { label: 'Export as PDF', run: () => exportNote(path, 'pdf') },
          { label: 'Export tables as Excel (.xlsx)', disabled: !entry.tables, run: () => exportNote(path, 'xlsx') },
        ];
  if (!session.canWrite) return [{ label: 'Copy path', run: () => copyPath(path) }, ...exports];
  return [
    { label: 'New note here', run: () => createNote(dir) },
    { label: 'New folder here', run: () => createFolder(dir) },
    'separator',
    { label: 'Rename…', run: rename },
    { label: 'Copy path', run: () => copyPath(path) },
    ...(recording ? [{ label: 'Write meeting minutes', run: () => createMinutes(path) }] : []),
    ...exports,
    'separator',
    { label: 'Delete…', danger: true, run: () => deleteEntry(path) },
  ];
}
