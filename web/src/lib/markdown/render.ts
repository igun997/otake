import { api, type Resolved } from '../api';
import { escapeHtml } from '../util';
import { splitFrontMatter, type FrontMatter } from './frontmatter';
import { linkBase, markdown, renderLink, type LinkRef, type RenderEnv } from './parser';
import { sanitizeHtml } from './sanitize';

type PropertyKind = 'text' | 'date' | 'list' | 'link' | 'number' | 'checkbox';

const WIKI_VALUE = /^\[\[([^[\]\n]+?)\]\]$/;
const URL_VALUE = /^[a-z][a-z0-9+.-]*:\/\/\S+$/i;
const DATE_VALUE = /^\d{4}-\d{2}-\d{2}([T ][\d:.+Z-]*)?$/;
const NUMBER_VALUE = /^[-+]?\d+(\.\d+)?$/;

/** The target and alias of a value written as `[[target]]` or `[[target|alias]]`, or null. */
function wikiValue(value: string): { target: string; alias: string | null } | null {
  const m = WIKI_VALUE.exec(value.trim());
  if (!m) return null;
  const inner = m[1] ?? '';
  const pipe = inner.indexOf('|');
  const target = (pipe < 0 ? inner : inner.slice(0, pipe)).trim();
  if (!target) return null;
  return { target, alias: pipe < 0 ? null : inner.slice(pipe + 1).trim() || null };
}

/** The type a property is shown as, read from its key and values. */
function kindOf(entry: FrontMatter[number]): PropertyKind {
  if (entry.key.toLowerCase() === 'tags' || entry.list) return 'list';
  const value = entry.values[0] ?? '';
  if (wikiValue(value) || URL_VALUE.test(value)) return 'link';
  if (DATE_VALUE.test(value)) return 'date';
  if (/^(true|false)$/i.test(value)) return 'checkbox';
  if (NUMBER_VALUE.test(value)) return 'number';
  return 'text';
}

/** One value as HTML: a wikilink, an external link, a tag or plain text. */
function renderItem(value: string, tag: boolean, env: RenderEnv): string {
  if (tag) {
    const name = value.replace(/^#/, '').trim();
    if (!name) return '';
    return `<a href="#" class="tag" data-tag="${escapeHtml(name)}">#${escapeHtml(name)}</a>`;
  }
  const wiki = wikiValue(value);
  if (wiki) return renderLink(wiki.target, wiki.alias ?? wiki.target, env);
  if (URL_VALUE.test(value)) {
    return `<a href="${escapeHtml(value)}" target="_blank" rel="noopener noreferrer">${escapeHtml(value)}</a>`;
  }
  return escapeHtml(value);
}

function renderPropertyValue(entry: FrontMatter[number], kind: PropertyKind, env: RenderEnv): string {
  if (kind === 'checkbox') {
    const checked = /^true$/i.test(entry.values[0] ?? '') ? ' checked' : '';
    return `<input type="checkbox" class="task-checkbox" disabled${checked}>`;
  }
  if (kind !== 'list') return entry.values.map((value) => renderItem(value, false, env)).join(', ');
  const tags = entry.key.toLowerCase() === 'tags';
  return entry.values
    .map((value) => (tags ? renderItem(value, true, env) : `<span class="chip">${renderItem(value, false, env)}</span>`))
    .join('');
}

/** Front matter as one row per key: a name and the value. */
function renderProperties(frontMatter: FrontMatter, env: RenderEnv): string {
  const rows = frontMatter
    .map((entry) => {
      const kind = kindOf(entry);
      return `<div class="property"><dt>${escapeHtml(entry.key)}</dt><dd>${renderPropertyValue(entry, kind, env)}</dd></div>`;
    })
    .join('');
  return `<dl class="properties">${rows}</dl>`;
}

/** Resolves every link target of one render in a single request. */
async function resolveAll(from: string, refs: LinkRef[]): Promise<Record<string, Resolved | undefined>> {
  const targets = [...new Set(refs.map((r) => r.target))];
  if (targets.length === 0) return {};
  const res = await api.resolve(from, targets);
  return res.resolved;
}

/**
 * Renders a note to HTML without sanitizing. Embedded notes (depth 0 only) are rendered one level
 * deeper; their links are resolved in a second batched request.
 */
export async function renderNoteRaw(content: string, from: string, depth = 0): Promise<string> {
  const split = splitFrontMatter(content);
  const env: RenderEnv = {
    from,
    depth,
    lineOffset: split.bodyLine,
    refs: [],
    resolved: {},
    noteHtml: new Map(),
  };
  // Wikilink values in front matter are links too, so they are resolved with the body's.
  for (const entry of split.frontMatter ?? []) {
    for (const value of entry.values) {
      const wiki = wikiValue(value);
      if (wiki && linkBase(wiki.target)) env.refs.push({ target: wiki.target, embed: false });
    }
  }
  const tokens = markdown.parse(split.body, env);
  env.resolved = await resolveAll(from, env.refs);

  if (depth === 0) {
    const notePaths = new Set<string>();
    for (const ref of env.refs) {
      if (!ref.embed) continue;
      const hit = env.resolved[ref.target];
      if (hit?.kind === 'note') notePaths.add(hit.path);
    }
    await Promise.all(
      [...notePaths].map(async (path) => {
        const note = await api.note(path);
        env.noteHtml.set(path, await renderNoteRaw(note.content, path, depth + 1));
      }),
    );
  }

  const body = markdown.renderer.render(tokens, markdown.options, env);
  const properties = split.frontMatter ? renderProperties(split.frontMatter, env) : '';
  return properties + body;
}

/** Renders a note (or any Markdown text, such as AI output) to HTML that is safe for {@html}. */
export async function renderNote(content: string, from: string): Promise<string> {
  return sanitizeHtml(await renderNoteRaw(content, from));
}
