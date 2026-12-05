import type { Entry, Kind } from './api';
import { dirname, entryName, naturalCompare } from './util';

export type TreeRow = {
  path: string;
  name: string;
  kind: Kind;
  depth: number;
  isFolder: boolean;
  expanded: boolean;
  hasChildren: boolean;
};

/**
 * Turns the flat, path-sorted entry list into the visible rows of the file tree.
 * Folders come first, then natural order by name. Only expanded folders are walked.
 */
export function buildRows(entries: readonly Entry[], expanded: ReadonlySet<string>): TreeRow[] {
  const children = new Map<string, Entry[]>();
  for (const entry of entries) {
    const parent = dirname(entry.path);
    const list = children.get(parent);
    if (list) list.push(entry);
    else children.set(parent, [entry]);
  }
  for (const list of children.values()) {
    list.sort((a, b) => {
      const folderOrder = (a.kind === 'folder' ? 0 : 1) - (b.kind === 'folder' ? 0 : 1);
      return folderOrder || naturalCompare(a.name, b.name);
    });
  }

  const rows: TreeRow[] = [];
  const walk = (dir: string, depth: number): void => {
    for (const entry of children.get(dir) ?? []) {
      const isFolder = entry.kind === 'folder';
      const open = isFolder && expanded.has(entry.path);
      rows.push({
        path: entry.path,
        name: entryName(entry),
        kind: entry.kind,
        depth,
        isFolder,
        expanded: open,
        hasChildren: children.has(entry.path),
      });
      if (open) walk(entry.path, depth + 1);
    }
  };
  walk('', 0);
  return rows;
}
