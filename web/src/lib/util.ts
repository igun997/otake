import type { Entry, Kind } from './api';
import { ApiError } from './api';

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

/** Natural, case-insensitive comparison ("file 2" < "file 10"). */
export function naturalCompare(a: string, b: string): number {
  return collator.compare(a, b);
}

export function basename(path: string): string {
  const i = path.lastIndexOf('/');
  return i < 0 ? path : path.slice(i + 1);
}

export function dirname(path: string): string {
  const i = path.lastIndexOf('/');
  return i < 0 ? '' : path.slice(0, i);
}

export function joinPath(dir: string, name: string): string {
  return dir ? `${dir}/${name}` : name;
}

/** "folder/Name.md" -> "Name". Attachments keep their extension in the name. */
export function noteTitle(path: string): string {
  return stripMd(basename(path));
}

/** Strips the ".md" extension from a path. */
export function stripMd(path: string): string {
  return path.toLowerCase().endsWith('.md') ? path.slice(0, -3) : path;
}

/** The name shown for an entry: a note's ".md" extension is hidden, other files keep theirs. */
export function entryName(entry: Pick<Entry, 'name' | 'kind'>): string {
  return entry.kind === 'note' ? stripMd(entry.name) : entry.name;
}

/** True when `path` is `base` or lies below it. */
export function isWithin(path: string, base: string): boolean {
  return path === base || path.startsWith(`${base}/`);
}

/** Replaces the prefix `from` with `to` when `path` is `from` or below it. */
export function remapPath(path: string, from: string, to: string): string {
  if (path === from) return to;
  if (path.startsWith(`${from}/`)) return `${to}${path.slice(from.length)}`;
  return path;
}

export function errorMessage(err: unknown): string {
  if (err instanceof ApiError) return err.message;
  if (err instanceof Error) return err.message;
  return 'Something went wrong.';
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '';
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
}

export function formatTime(ms: number | null | undefined): string {
  if (!ms) return '';
  return new Date(ms).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
}

export function kindLabel(kind: Kind): string {
  switch (kind) {
    case 'folder':
      return 'Folder';
    case 'note':
      return 'Note';
    case 'image':
      return 'Image';
    case 'pdf':
      return 'PDF';
    case 'document':
      return 'Document';
    case 'audio':
      return 'Audio';
    case 'video':
      return 'Video';
    case 'other':
      return 'File';
  }
}

export function isMedia(kind: Kind): boolean {
  return kind === 'image' || kind === 'pdf' || kind === 'document' || kind === 'audio' || kind === 'video';
}

/** Fuzzy subsequence match. Returns a score (higher is better) or -1 for no match. */
export function fuzzyScore(query: string, text: string): number {
  const q = query.toLowerCase();
  const t = text.toLowerCase();
  if (!q) return 0;
  if (t.includes(q)) {
    const idx = t.indexOf(q);
    return (t === q ? 1000 : 500) - idx - (t.length - q.length) * 0.1;
  }
  let qi = 0;
  let score = 0;
  let last = -2;
  for (let ti = 0; ti < t.length && qi < q.length; ti++) {
    if (t[ti] === q[qi]) {
      score += ti === last + 1 ? 5 : 1;
      if (ti === 0 || /[\s/_\-.]/.test(t[ti - 1] ?? '')) score += 3;
      last = ti;
      qi++;
    }
  }
  return qi === q.length ? score : -1;
}

/**
 * Shortest unambiguous link name for every file. Notes drop ".md"; attachments keep
 * their extension. Uses as many trailing path segments as needed to be unique.
 */
export function shortestLinkNames(entries: Entry[]): Map<string, string> {
  const keyed = entries
    .filter((e) => e.kind !== 'folder')
    .map((e) => ({ path: e.path, segments: stripMd(e.path).split('/') }));
  const names = new Map<string, string>();
  const maxDepth = keyed.reduce((m, k) => Math.max(m, k.segments.length), 1);
  const pending = new Set(keyed.map((k) => k.path));
  for (let depth = 1; depth <= maxDepth && pending.size > 0; depth++) {
    const counts = new Map<string, number>();
    for (const k of keyed) {
      const suffix = k.segments.slice(-depth).join('/').toLowerCase();
      counts.set(suffix, (counts.get(suffix) ?? 0) + 1);
    }
    for (const k of keyed) {
      if (!pending.has(k.path)) continue;
      const suffix = k.segments.slice(-depth).join('/');
      if ((counts.get(suffix.toLowerCase()) ?? 0) === 1 || depth === k.segments.length) {
        names.set(k.path, suffix);
        pending.delete(k.path);
      }
    }
  }
  return names;
}

/** Smallest "Untitled", "Untitled 1", ... name that is free inside `dir`. */
export function nextUntitled(entries: Entry[], dir: string, base: string, ext: string): string {
  const taken = new Set(
    entries.filter((e) => dirname(e.path) === dir).map((e) => e.name.toLowerCase()),
  );
  let candidate = `${base}${ext}`;
  for (let n = 1; taken.has(candidate.toLowerCase()); n++) {
    candidate = `${base} ${n}${ext}`;
  }
  return candidate;
}

/** Escapes text for safe interpolation into HTML strings. */
export function escapeHtml(text: string): string {
  return text
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

export function debounce<A extends unknown[]>(fn: (...args: A) => void, ms: number): (...args: A) => void {
  let timer: number | undefined;
  return (...args: A) => {
    clearTimeout(timer);
    timer = window.setTimeout(() => fn(...args), ms);
  };
}

export function countWords(text: string): number {
  const trimmed = text.trim();
  return trimmed ? trimmed.split(/\s+/).length : 0;
}

const relative = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' });
const UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ['day', 86_400_000],
  ['hour', 3_600_000],
  ['minute', 60_000],
];

/** "3 hours ago" for a time within the last month, the date and time for older ones. `ms` is Unix ms. */
export function relativeTime(ms: number, now = Date.now()): string {
  const diff = ms - now;
  if (Math.abs(diff) >= 30 * 86_400_000) return formatTime(ms);
  for (const [unit, size] of UNITS) {
    if (Math.abs(diff) >= size) return relative.format(Math.round(diff / size), unit);
  }
  return relative.format(0, 'second');
}
