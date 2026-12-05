import { api, type Resolved } from '../api';
import { escapeHtml } from '../util';
import { splitFrontMatter, type FrontMatter } from './frontmatter';
import { markdown, type LinkRef, type RenderEnv } from './parser';
import { sanitizeHtml } from './sanitize';

/** Tags show as the same pills as inline #tags; other values are comma-separated text. */
function renderPropertyValue(key: string, values: string[]): string {
  if (key.toLowerCase() !== 'tags') return escapeHtml(values.join(', '));
  return values
    .map((value) => value.replace(/^#/, '').trim())
    .filter((tag) => tag.length > 0)
    .map((tag) => `<a href="#" class="tag" data-tag="${escapeHtml(tag)}">#${escapeHtml(tag)}</a>`)
    .join(' ');
}

function renderProperties(frontMatter: FrontMatter): string {
  const rows = frontMatter
    .map((entry) => `<tr><th scope="row">${escapeHtml(entry.key)}</th><td>${renderPropertyValue(entry.key, entry.values)}</td></tr>`)
    .join('');
  return `<table class="properties"><tbody>${rows}</tbody></table>`;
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
  const properties = split.frontMatter ? renderProperties(split.frontMatter) : '';
  return properties + body;
}

/** Renders a note (or any Markdown text, such as AI output) to HTML that is safe for {@html}. */
export async function renderNote(content: string, from: string): Promise<string> {
  return sanitizeHtml(await renderNoteRaw(content, from));
}
