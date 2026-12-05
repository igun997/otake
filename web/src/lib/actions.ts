// Workspace operations shared by the tree, the palette, the ribbon, the editor and the views.
import { api } from './api';
import { docs } from './stores/docs.svelte';
import { meta } from './stores/meta.svelte';
import { prompts } from './stores/prompts.svelte';
import { session } from './stores/session.svelte';
import { tabs } from './stores/tabs.svelte';
import { toasts } from './stores/toasts.svelte';
import { ui } from './stores/ui.svelte';
import { vault } from './stores/vault.svelte';
import { basename, dirname, errorMessage, isWithin, joinPath, nextUntitled } from './util';

/** Returns a message when `name` cannot be a single file or folder name, else null. */
export function invalidName(name: string): string | null {
  if (!name) return 'Name cannot be empty.';
  if (name === '.' || name === '..') return 'That name is reserved.';
  if (/[/\\]/.test(name)) return 'Names cannot contain / or \\.';
  return null;
}

/** Opens a file in a tab (folders are only revealed in the tree). */
export function openPath(path: string): void {
  const entry = vault.entry(path);
  if (!entry) {
    toasts.show('That file no longer exists.', 'error');
    return;
  }
  vault.revealPath(path);
  tabs.openFile(path, entry.kind);
}

export function openGraph(): void {
  tabs.openGraph();
}

/** Creates a note at `path`, opens it and optionally puts its title into rename mode. */
export async function createNoteAt(path: string, rename: boolean): Promise<void> {
  try {
    await api.createNote(path, '');
    await vault.loadTree();
    vault.revealPath(path);
    ui.setMode('edit');
    tabs.openFile(path, 'note');
    if (rename) ui.pendingRename = path;
    else ui.editorFocusPath = path;
  } catch (err) {
    toasts.error(err);
  }
}

/** "New note" in a folder: Untitled.md, Untitled 1.md, ... opened with the title in rename mode. */
export function createNote(dir: string): Promise<void> {
  const name = nextUntitled(vault.entries, dir, 'Untitled', '.md');
  return createNoteAt(joinPath(dir, name), true);
}

export async function createFolder(dir: string): Promise<void> {
  const name = await prompts.text({ title: 'New folder', label: 'Folder name', okLabel: 'Create' });
  if (name === null) return;
  const trimmed = name.trim();
  const bad = invalidName(trimmed);
  if (bad) {
    toasts.show(bad, 'error');
    return;
  }
  const path = joinPath(dir, trimmed);
  try {
    await api.createFolder(path);
    await vault.loadTree();
    vault.expanded.add(path);
    vault.revealPath(path);
  } catch (err) {
    toasts.error(err);
  }
}

/** Renames a file or folder in place. A note keeps its ".md" extension when the user omits it. */
export function renameEntry(path: string, newName: string): Promise<boolean> {
  const entry = vault.entry(path);
  if (!entry) return Promise.resolve(false);
  let name = newName.trim();
  if (entry.kind === 'note' && name && !name.toLowerCase().endsWith('.md')) name += '.md';
  const bad = invalidName(name);
  if (bad) {
    toasts.show(bad, 'error');
    return Promise.resolve(false);
  }
  const to = joinPath(dirname(path), name);
  if (to === path) return Promise.resolve(true);
  return moveTo(path, to);
}

/** Moves a file or folder into `dir` (keeps its name). */
export function moveInto(from: string, dir: string): Promise<boolean> {
  if (dirname(from) === dir) return Promise.resolve(false);
  if (isWithin(dir, from)) {
    toasts.show('A folder cannot be moved into itself.', 'error');
    return Promise.resolve(false);
  }
  return moveTo(from, joinPath(dir, basename(from)));
}

/** Moves or renames a path. Saves open edits first, then re-keys tabs and rewrites links on the server. */
export async function moveTo(from: string, to: string): Promise<boolean> {
  try {
    await docs.flushUnder(from);
    const result = await api.move(from, to);
    docs.discardUnder(from);
    tabs.renamePath(from, to);
    await vault.loadTree();
    if (ui.pendingRename === from) ui.pendingRename = null;
    if (result.updated_notes > 0) {
      toasts.show(`Updated links in ${result.updated_notes} note${result.updated_notes === 1 ? '' : 's'}.`, 'ok');
    }
    await meta.refresh();
    return true;
  } catch (err) {
    toasts.error(err);
    return false;
  }
}

export async function deleteEntry(path: string): Promise<void> {
  const entry = vault.entry(path);
  if (!entry) return;
  const isFolder = entry.kind === 'folder';
  const ok = await prompts.confirm({
    title: isFolder ? 'Delete folder?' : 'Delete file?',
    message: `"${entry.name}"${isFolder ? ' and everything in it' : ''} will be moved to the vault's trash.`,
    okLabel: 'Delete',
    danger: true,
  });
  if (!ok) return;
  try {
    await docs.flushUnder(path);
    await api.deleteEntry(path);
    docs.discardUnder(path);
    tabs.removePath(path);
    await vault.loadTree();
  } catch (err) {
    toasts.error(err);
  }
}

export async function copyPath(path: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(path);
    toasts.show('Path copied.', 'ok');
  } catch (err) {
    toasts.show(errorMessage(err), 'error');
  }
}

/** Uploads files into `dir` (the attachments folder when omitted). Returns the stored entries' names. */
export async function uploadFiles(files: File[], dir?: string): Promise<string[]> {
  const names: string[] = [];
  for (const file of files) {
    try {
      const entry = await api.upload(file, dir === undefined ? {} : { dir });
      names.push(entry.name);
    } catch (err) {
      toasts.error(err);
    }
  }
  if (names.length > 0) await vault.loadTree();
  return names;
}

export async function openDaily(): Promise<void> {
  try {
    const daily = await api.daily();
    await vault.loadTree();
    if (daily.created) {
      ui.setMode('edit');
      ui.editorFocusPath = daily.path;
    }
    openPath(daily.path);
  } catch (err) {
    toasts.error(err);
  }
}

/** Splits a link target such as "Note#Heading" into its note part and its heading part. */
function splitLink(target: string): { base: string; heading: string } {
  const hash = target.indexOf('#');
  if (hash < 0) return { base: target.trim(), heading: '' };
  return { base: target.slice(0, hash).trim(), heading: target.slice(hash + 1).trim() };
}

/** Headings match case-insensitively and ignore extra spacing. */
function headingKey(text: string): string {
  return text.trim().replace(/\s+/g, ' ').toLowerCase();
}

/**
 * Opens the note or file a wikilink points to, or creates the note when nothing matches, then scrolls
 * to the linked heading. A bare "[[#Heading]]" stays in the current note.
 */
export async function openLink(target: string, from: string): Promise<void> {
  const { base, heading } = splitLink(target);
  try {
    let path = from;
    if (base) {
      const hit = (await api.resolve(from, [base])).resolved[base];
      if (!hit) {
        await createLinkedNote(base);
        return;
      }
      path = hit.path;
      openPath(path);
    }
    if (heading) await scrollToHeading(path, heading);
  } catch (err) {
    toasts.error(err);
  }
}

/** Scrolls the note at `path` to the heading `heading`; the open view (editor or reader) follows it. */
async function scrollToHeading(path: string, heading: string): Promise<void> {
  const wanted = headingKey(heading);
  const found = (await api.meta(path)).headings.find((h) => headingKey(h.text) === wanted);
  if (found) ui.scrollTo(path, found.line);
  else toasts.show(`No heading “${heading}” in this note.`);
}

/** Creates the note for an unresolved link target at the vault root (or opens it if it now exists). */
export async function createLinkedNote(target: string): Promise<void> {
  const base = target.split('#')[0]?.trim() ?? '';
  if (!base) return;
  const path = base.toLowerCase().endsWith('.md') ? base : `${base}.md`;
  if (vault.entry(path)) {
    openPath(path);
    return;
  }
  await createNoteAt(path, false);
}

export async function switchVault(): Promise<void> {
  try {
    await docs.flushAll();
    await api.closeVault();
    await session.loadApp();
  } catch (err) {
    toasts.error(err);
  }
}

export async function reindex(full: boolean): Promise<void> {
  try {
    await api.reindex(full);
    toasts.show(full ? 'Full re-index started.' : 'Re-index started.', 'ok');
  } catch (err) {
    toasts.error(err);
  }
}
