import { tick } from 'svelte';
import { copyPath, createFolder, createMinutes, createNote, deleteEntry, exportNote, moveInto } from '../actions';
import { menu, type MenuEntry } from '../stores/menu.svelte';
import { session } from '../stores/session.svelte';
import { workspace } from '../stores/workspace.svelte';
import { dirname, isWithin } from '../util';

/**
 * Where `path` can be moved: every folder but the one it is in, and for a folder not itself or
 * anything inside it. Dragging in the tree does the same; this is the way without a drag, which a
 * touch screen and a keyboard need.
 */
function destinations(path: string): MenuEntry[] {
  const from = dirname(path);
  const folders = workspace.entries
    .filter((e) => e.kind === 'folder' && e.path !== from && e.path !== path && !isWithin(e.path, path))
    .map((e) => e.path)
    .sort((a, b) => a.localeCompare(b));
  const items: MenuEntry[] = folders.map((dir) => ({ label: dir, run: () => void moveInto(path, dir) }));
  if (from !== '') items.unshift({ label: 'Top level', run: () => void moveInto(path, '') }, 'separator');
  if (items.at(-1) === 'separator') items.pop();
  return items;
}

/** Opens the list of destinations where the menu was. The menu has handed focus back to its opener. */
function chooseDestination(path: string): void {
  const items = destinations(path);
  // The menu that offered this is still closing: the next one opens once it has.
  void tick().then(() => {
    const opener = document.activeElement;
    if (opener instanceof HTMLElement && opener !== document.body) menu.openAt(opener, items);
    else menu.open(16, 64, items);
  });
}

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
    { label: 'Move to…', disabled: destinations(path).length === 0, run: () => chooseDestination(path) },
    { label: 'Copy path', run: () => copyPath(path) },
    ...(recording ? [{ label: 'Write meeting minutes', run: () => createMinutes(path) }] : []),
    ...exports,
    'separator',
    { label: 'Delete…', danger: true, run: () => deleteEntry(path) },
  ];
}
