import MarkdownIt, {
  type MarkdownIt as Md,
  type StateCore,
  type StateInline,
  type Token,
} from 'markdown-it';
import { escapeHtml } from '../util';

/** A link found while parsing: a wikilink, a relative Markdown link or a relative image. */
export type LinkRef = { target: string; embed: boolean };

/** Per-render state, passed through markdown-it's env. */
export type RenderEnv = {
  from: string;
  depth: number;
  lineOffset: number;
  refs: LinkRef[];
  resolved: Record<string, { path: string; kind: string } | null | undefined>;
  noteHtml: Map<string, string>;
};

type WikiMeta = { target: string; alias: string | null; embed: boolean };
type CalloutMeta = { callout: string; title: string };

const WIKI = /^!?\[\[([^[\]\n]+?)\]\]/;
const TAG = /^#([\p{L}\p{N}_\-/]+)/u;
const CHECKBOX = /^\[([ xX])\](?:[ \t]+|$)/;
const CALLOUT = /^\[!([\w-]+)\]([+-]?)[ \t]*([^\n]*)\n?([\s\S]*)$/;

/** True for a vault-relative link: no scheme, not absolute, not a fragment. */
export function isRelativeLink(href: string): boolean {
  return href !== '' && !/^[a-z][a-z0-9+.-]*:/i.test(href) && !href.startsWith('/') && !href.startsWith('#');
}

export function safeDecode(value: string): string {
  try {
    return decodeURI(value);
  } catch {
    return value;
  }
}

function attrOf(token: Token, name: string): string {
  return String(token.attrGet(name) ?? '');
}

function envOf(state: { env: unknown }): RenderEnv {
  return state.env as RenderEnv;
}

function wikiRule(state: StateInline, silent: boolean): boolean {
  const rest = state.src.slice(state.pos, state.posMax);
  const m = WIKI.exec(rest);
  if (!m) return false;
  const inner = m[1] ?? '';
  const pipe = inner.indexOf('|');
  const target = (pipe < 0 ? inner : inner.slice(0, pipe)).trim();
  const alias = pipe < 0 ? null : inner.slice(pipe + 1).trim();
  if (!target) return false;
  if (!silent) {
    const embed = rest.startsWith('!');
    const token = state.push('wikilink', '', 0);
    const meta: WikiMeta = { target, alias, embed };
    token.meta = meta;
    if (linkBase(target)) envOf(state).refs.push({ target, embed });
  }
  state.pos += m[0].length;
  return true;
}

function tagRule(state: StateInline, silent: boolean): boolean {
  if (state.src.charCodeAt(state.pos) !== 0x23) return false;
  if (state.pos > 0 && !/[\s([{,;]/.test(state.src[state.pos - 1] ?? '')) return false;
  const m = TAG.exec(state.src.slice(state.pos, state.posMax));
  if (!m) return false;
  const name = m[1] ?? '';
  if (!/[\p{L}_\-/]/u.test(name)) return false;
  if (!silent) {
    const token = state.push('tag', '', 0);
    token.content = name;
  }
  state.pos += m[0].length;
  return true;
}

function collectLinks(tokens: Token[], env: RenderEnv): void {
  for (const block of tokens) {
    if (block.type !== 'inline' || !block.children) continue;
    for (const child of block.children) {
      if (child.type === 'link_open') {
        const href = attrOf(child, 'href');
        if (isRelativeLink(href)) env.refs.push({ target: safeDecode(href), embed: false });
      } else if (child.type === 'image') {
        const src = attrOf(child, 'src');
        if (isRelativeLink(src)) env.refs.push({ target: safeDecode(src), embed: true });
      }
    }
  }
}

function markTasks(state: StateCore): void {
  const tokens = state.tokens;
  for (let i = 0; i + 2 < tokens.length; i++) {
    const item = tokens[i];
    const para = tokens[i + 1];
    const inline = tokens[i + 2];
    if (item?.type !== 'list_item_open' || para?.type !== 'paragraph_open' || inline?.type !== 'inline') continue;
    const m = CHECKBOX.exec(inline.content);
    if (!m) continue;
    const rest = inline.content.slice(m[0].length);
    inline.content = rest;
    inline.children = [];
    state.md.inline.parse(rest, state.md, state.env, inline.children);
    const box = new state.Token('task_checkbox', 'input', 0);
    box.meta = { checked: (m[1] ?? ' ') !== ' ' };
    inline.children.unshift(box);
    item.attrJoin('class', 'task-list-item');
  }
}

function markCallouts(state: StateCore): void {
  const tokens = state.tokens;
  for (let i = 0; i + 2 < tokens.length; i++) {
    const open = tokens[i];
    const para = tokens[i + 1];
    const inline = tokens[i + 2];
    if (open?.type !== 'blockquote_open' || para?.type !== 'paragraph_open' || inline?.type !== 'inline') continue;
    const m = CALLOUT.exec(inline.content);
    if (!m) continue;
    const type = (m[1] ?? 'note').toLowerCase();
    const title = (m[3] ?? '').trim() || type.charAt(0).toUpperCase() + type.slice(1);
    const rest = m[4] ?? '';
    const meta: CalloutMeta = { callout: type, title };
    open.meta = meta;
    if (rest.trim()) {
      inline.content = rest;
      inline.children = [];
      state.md.inline.parse(rest, state.md, state.env, inline.children);
    } else {
      tokens.splice(i + 1, 3);
    }
    const level = open.level;
    for (let j = i + 1; j < tokens.length; j++) {
      const close = tokens[j];
      if (close?.type === 'blockquote_close' && close.level === level) {
        close.meta = { callout: type };
        break;
      }
    }
  }
}

function collectRefs(state: StateCore): void {
  collectLinks(state.tokens, envOf(state));
}

// Renderers below build HTML strings. Every dynamic value passes through escapeHtml.

/** The note part of a link target: "Note#Heading" gives "Note"; "#Heading" gives "" (the current note). */
export function linkBase(target: string): string {
  const hash = target.indexOf('#');
  return (hash < 0 ? target : target.slice(0, hash)).trim();
}

export function renderLink(target: string, text: string, env: RenderEnv): string {
  const hit = linkBase(target) ? env.resolved[target] : { path: env.from, kind: 'note' };
  const cls = hit ? 'internal-link' : 'internal-link is-unresolved';
  const title = hit ? '' : ' title="Create this note"';
  return `<a href="#" class="${cls}" data-link="${escapeHtml(target)}"${title}>${escapeHtml(text)}</a>`;
}

function mediaSrc(path: string): string {
  return `/api/raw?path=${encodeURIComponent(path)}`;
}

function fileName(path: string): string {
  const i = path.lastIndexOf('/');
  return i < 0 ? path : path.slice(i + 1);
}

function noteTitleOf(path: string): string {
  const name = fileName(path);
  return name.toLowerCase().endsWith('.md') ? name.slice(0, -3) : name;
}

export function renderEmbed(target: string, alias: string | null, env: RenderEnv, alt?: string): string {
  const hit = env.resolved[target];
  if (!hit) return `<span class="embed-missing">![[${escapeHtml(target)}]]</span>`;
  const src = escapeHtml(mediaSrc(hit.path));
  const label = escapeHtml(alt && alt.length > 0 ? alt : fileName(hit.path));
  switch (hit.kind) {
    case 'image': {
      const width = alias && /^\d+$/.test(alias) ? ` width="${Number(alias)}"` : '';
      return `<img class="embed-image" src="${src}" alt="${label}" loading="lazy"${width}>`;
    }
    case 'audio':
      return `<audio class="embed-audio" controls preload="metadata" src="${src}"></audio>`;
    case 'video':
      return `<video class="embed-video" controls preload="metadata" src="${src}"></video>`;
    case 'pdf':
      return `<iframe class="embed-pdf" src="${src}" title="${label}"></iframe>`;
    case 'note': {
      const title = escapeHtml(noteTitleOf(hit.path));
      const link = `href="#" class="internal-link" data-open="${escapeHtml(hit.path)}"`;
      const body = env.depth === 0 ? env.noteHtml.get(hit.path) : undefined;
      if (body === undefined) return `<a ${link}>${title}</a>`;
      return `<div class="embed-note"><a class="embed-note-title internal-link" href="#" data-open="${escapeHtml(hit.path)}">${title}</a><div class="embed-note-body">${body}</div></div>`;
    }
    default:
      return `<a href="#" class="internal-link" data-open="${escapeHtml(hit.path)}">${label}</a>`;
  }
}

function createParser(): Md {
  const md = new MarkdownIt({ html: false, linkify: false, typographer: false, breaks: false });

  md.inline.ruler.before('image', 'otake_embed', wikiRule);
  md.inline.ruler.before('text', 'otake_tag', tagRule);
  md.core.ruler.push('otake_tasks', markTasks);
  md.core.ruler.push('otake_callouts', markCallouts);
  md.core.ruler.push('otake_refs', collectRefs);

  const rules = md.renderer.rules;

  rules.heading_open = (tokens, idx, options, env: unknown, self) => {
    const token = tokens[idx];
    if (token?.map) {
      const offset = (env as RenderEnv).lineOffset ?? 0;
      token.attrSet('data-line', String(token.map[0] + 1 + offset));
    }
    return self.renderToken(tokens, idx, options);
  };

  rules.blockquote_open = (tokens, idx, options, _env, self) => {
    const meta = tokens[idx]?.meta as CalloutMeta | null | undefined;
    if (!meta?.callout) return self.renderToken(tokens, idx, options);
    const callout = escapeHtml(meta.callout);
    return `<div class="callout callout-${callout}" data-callout="${callout}"><div class="callout-title">${escapeHtml(meta.title)}</div><div class="callout-body">\n`;
  };

  rules.blockquote_close = (tokens, idx, options, _env, self) => {
    if (tokens[idx]?.meta?.callout) return '</div></div>\n';
    return self.renderToken(tokens, idx, options);
  };

  rules.link_open = (tokens, idx, options, env: unknown, self) => {
    const token = tokens[idx];
    if (!token) return '';
    const href = attrOf(token, 'href');
    if (isRelativeLink(href)) {
      const target = safeDecode(href);
      const hit = (env as RenderEnv).resolved[target];
      token.attrSet('href', '#');
      token.attrSet('class', hit ? 'internal-link' : 'internal-link is-unresolved');
      if (hit) token.attrSet('data-open', hit.path);
      else token.attrSet('data-create', target);
    } else if (/^https?:\/\//i.test(href)) {
      token.attrSet('target', '_blank');
      token.attrSet('rel', 'noopener noreferrer');
    }
    return self.renderToken(tokens, idx, options);
  };

  rules.wikilink = (tokens, idx, _options, env: unknown) => {
    const meta = tokens[idx]?.meta as WikiMeta | null | undefined;
    if (!meta) return '';
    if (meta.embed) return renderEmbed(meta.target, meta.alias, env as RenderEnv);
    const text = meta.alias ?? meta.target.replace('#', ' > ');
    return renderLink(meta.target, text, env as RenderEnv);
  };

  rules.tag = (tokens, idx) => {
    const name = tokens[idx]?.content ?? '';
    const safe = escapeHtml(name);
    return `<a href="#" class="tag" data-tag="${safe}">#${safe}</a>`;
  };

  rules.task_checkbox = (tokens, idx) => {
    const checked = tokens[idx]?.meta?.checked ? ' checked' : '';
    return `<input type="checkbox" class="task-checkbox" disabled${checked}>`;
  };

  rules.image = (tokens, idx, _options, env: unknown) => {
    const token = tokens[idx];
    if (!token) return '';
    const src = attrOf(token, 'src');
    const alt = (token.children ?? []).map((child) => child.content).join('');
    if (!isRelativeLink(src)) {
      return `<img src="${escapeHtml(src)}" alt="${escapeHtml(alt)}" loading="lazy">`;
    }
    return renderEmbed(safeDecode(src), null, env as RenderEnv, alt);
  };

  return md;
}

/** The shared markdown-it instance. Parsing and rendering are synchronous, so one instance serves all. */
export const markdown = createParser();

