// Workspace operations shared by the tree, the palette, the ribbon, the editor and the views.
import { api, type Entry, type ExportFormat, type WorkspaceInfo } from './api';
import { downloadBlob } from './diagram/export';
import { docs } from './stores/docs.svelte';
import { meta } from './stores/meta.svelte';
import { prompts } from './stores/prompts.svelte';
import { session } from './stores/session.svelte';
import { tabs } from './stores/tabs.svelte';
import { toasts } from './stores/toasts.svelte';
import { uploadLimit, uploads } from './stores/uploads.svelte';
import { ui } from './stores/ui.svelte';
import { workspace } from './stores/workspace.svelte';
import { basename, dirname, entryName, errorMessage, isWithin, joinPath, nextUntitled } from './util';

/** Returns a message when `name` cannot be a single file or folder name, else null. */
export function invalidName(name: string): string | null {
  if (!name) return 'Name cannot be empty.';
  if (name === '.' || name === '..') return 'That name is reserved.';
  if (/[/\\]/.test(name)) return 'Names cannot contain / or \\.';
  return null;
}

/** Opens a file, or a folder's page, in a tab. */
export function openPath(path: string): void {
  const entry = workspace.entry(path);
  if (!entry) {
    toasts.show('That file no longer exists.', 'error');
    return;
  }
  workspace.revealPath(path);
  tabs.openFile(path, entry.kind);
}

export function openGraph(): void {
  tabs.openGraph();
}

/** Brings home to the front. */
export function openHome(): void {
  ui.go('home');
}

/** Renames a file or folder by asking for its new name: the way where no tree row can turn into a field. */
export async function renameByAsking(path: string): Promise<void> {
  const entry = workspace.entry(path);
  if (!entry) return;
  const name = await prompts.text({ title: 'Rename', label: 'Name', value: entryName(entry), okLabel: 'Rename' });
  if (name !== null) await renameEntry(path, name);
}

/** Sends a recording, picture or PDF to the models. Its progress shows wherever the file does. */
export async function processMedia(path: string): Promise<void> {
  try {
    await api.processMedia(path);
    await workspace.loadStatus();
  } catch (err) {
    toasts.error(err);
  }
}

/** Creates a note at `path`, opens it and optionally puts its title into rename mode. */
export async function createNoteAt(path: string, rename: boolean): Promise<void> {
  try {
    await api.createNote(path, '');
    await workspace.loadTree();
    workspace.revealPath(path);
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
  const name = nextUntitled(workspace.entries, dir, 'Untitled', '.md');
  return createNoteAt(joinPath(dir, name), true);
}

/** Downloads a note as a Word or PDF file, or as an Excel workbook of its tables. */
export async function exportNote(path: string, format: ExportFormat): Promise<void> {
  try {
    const { blob, name } = await api.exportNote(path, format);
    downloadBlob(blob, name);
  } catch (err) {
    toasts.error(err);
  }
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
    await workspace.loadTree();
    workspace.expanded.add(path);
    workspace.revealPath(path);
  } catch (err) {
    toasts.error(err);
  }
}

/** Renames a file or folder in place. A note keeps its ".md" extension when the user omits it. */
export function renameEntry(path: string, newName: string): Promise<boolean> {
  const entry = workspace.entry(path);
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
    await workspace.loadTree();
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
  const entry = workspace.entry(path);
  if (!entry) return;
  const isFolder = entry.kind === 'folder';
  const ok = await prompts.confirm({
    title: isFolder ? 'Delete folder?' : 'Delete file?',
    message: `"${entry.name}"${isFolder ? ' and everything in it' : ''} will be moved to the workspace trash.`,
    okLabel: 'Delete',
    danger: true,
  });
  if (!ok) return;
  try {
    await docs.flushUnder(path);
    await api.deleteEntry(path);
    docs.discardUnder(path);
    tabs.removePath(path);
    await workspace.loadTree();
  } catch (err) {
    toasts.error(err);
  }
}

/** Copies `text` to the clipboard and confirms with `done`. */
export async function copyText(text: string, done: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    toasts.show(done, 'ok');
  } catch (err) {
    toasts.show(errorMessage(err), 'error');
  }
}

export function copyPath(path: string): Promise<void> {
  return copyText(path, 'Path copied.');
}

/**
 * Uploads files into `dir` (the attachments folder when omitted). Resolves with the names stored; a file over the
 * limit is refused before anything is sent, and the list of uploads shows the rest.
 */
export async function uploadFiles(files: File[], dir?: string): Promise<string[]> {
  return (await uploadEntries(files, dir)).map((entry) => entry.name);
}

/** As `uploadFiles`, resolving with the entries stored: where each file went. */
export async function uploadEntries(files: File[], dir?: string): Promise<Entry[]> {
  const workspaceId = session.workspaceId;
  if (!session.canWrite || workspaceId === null || files.length === 0) return [];
  const limit = await uploadLimit();
  const accepted = files.filter((file) => file.size <= limit);
  if (accepted.length < files.length) {
    toasts.show(`A file may be up to ${Math.round(limit / (1024 * 1024))} MB.`, 'error');
  }
  return uploads.addEntries(workspaceId, accepted, dir);
}

export async function openDaily(): Promise<void> {
  try {
    const daily = await api.daily();
    await workspace.loadTree();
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

/** Creates the note for an unresolved link target at the workspace root (or opens it if it now exists). */
export async function createLinkedNote(target: string): Promise<void> {
  const base = target.split('#')[0]?.trim() ?? '';
  if (!base) return;
  const path = base.toLowerCase().endsWith('.md') ? base : `${base}.md`;
  if (workspace.entry(path)) {
    openPath(path);
    return;
  }
  await createNoteAt(path, false);
}

/** Registers a folder the desktop app's browser picked and shows it. */
export async function openFolderAsWorkspace(path: string): Promise<boolean> {
  try {
    const info = await api.openWorkspacePath(path);
    await session.openWorkspace(info.id);
    return true;
  } catch (err) {
    toasts.error(err);
    return false;
  }
}

/** Creates a workspace (under `parent` on the desktop, under the server's root otherwise) and shows it. */
export async function createWorkspace(name: string, parent?: string): Promise<boolean> {
  try {
    const info = await api.createWorkspace(name, parent);
    await session.openWorkspace(info.id);
    return true;
  } catch (err) {
    toasts.error(err);
    return false;
  }
}

/** Stops a workspace's engine and watcher. It stays registered and opens again on its next request. */
export async function closeWorkspace(id: string): Promise<void> {
  try {
    await api.closeWorkspace(id);
    await session.loadApp();
  } catch (err) {
    toasts.error(err);
  }
}

/** Removes a workspace from this Otake. Its files stay where they are. */
export async function forgetWorkspace(info: WorkspaceInfo): Promise<void> {
  const ok = await prompts.confirm({
    title: 'Forget workspace?',
    message: `"${info.name}" is removed from this Otake. Its files stay where they are.`,
    okLabel: 'Forget',
    danger: true,
  });
  if (!ok) return;
  try {
    await docs.flushAll();
    await api.forgetWorkspace(info.id);
    await session.loadApp();
  } catch (err) {
    toasts.error(err);
  }
}

/** Asks the server to write the meeting minutes of a recording; the note appears in the tree when done. */
export async function createMinutes(path: string): Promise<void> {
  try {
    await api.minutes(path);
    toasts.show('Writing the meeting minutes…', 'ok');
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
