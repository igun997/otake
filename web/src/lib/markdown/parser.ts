import MarkdownIt, {
  type MarkdownIt as Md,
  type StateCore,
  type StateInline,
  type Token,
} from 'markdown-it';
import { api } from '../api';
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

type CalloutFamily = 'info' | 'tip' | 'warning' | 'danger' | 'neutral';

/** Callout types grouped into the colour families the stylesheet knows. */
const CALLOUT_FAMILY: Record<string, CalloutFamily> = {
  note: 'info', info: 'info', todo: 'info', abstract: 'info', summary: 'info', tldr: 'info',
  tip: 'tip', hint: 'tip', important: 'tip', success: 'tip', check: 'tip', done: 'tip',
  warning: 'warning', caution: 'warning', attention: 'warning', question: 'warning', help: 'warning', faq: 'warning',
  danger: 'danger', error: 'danger', failure: 'danger', fail: 'danger', missing: 'danger', bug: 'danger',
  quote: 'neutral', cite: 'neutral', example: 'neutral',
};

/** The colour family of a callout type; unknown types are neutral. */
function calloutFamily(type: string): CalloutFamily {
  return (Object.hasOwn(CALLOUT_FAMILY, type) ? CALLOUT_FAMILY[type] : undefined) ?? 'neutral';
}

const CALLOUT_ICON_PATHS: Record<CalloutFamily, string> = {
  info: '<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>',
  tip: '<path d="M15.09 14c.18-.98.65-1.74 1.41-2.5A4.65 4.65 0 0 0 18 8 6 6 0 0 0 6 8c0 1 .23 2.23 1.5 3.5A4.61 4.61 0 0 1 8.91 14"/><path d="M9 18h6"/><path d="M10 22h4"/>',
  warning:
    '<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>',
  danger: '<path d="M12 8v4"/><path d="M12 16h.01"/><path d="M7.86 2h8.28L22 7.86v8.28L16.14 22H7.86L2 16.14V7.86z"/>',
  neutral:
    '<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/><path d="M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/>',
};

function calloutIcon(family: CalloutFamily): string {
  return `<svg class="callout-icon" viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${CALLOUT_ICON_PATHS[family]}</svg>`;
}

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
  const src = escapeHtml(api.rawUrl(hit.path));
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

  // A Mermaid block is only a placeholder here: the diagram module draws it once the HTML is in the page.
  const defaultFence = rules.fence;
  rules.fence = (tokens, idx, options, env, self) => {
    const token = tokens[idx];
    const language = (token?.info.trim().split(/\s+/)[0] ?? '').toLowerCase();
    if (token && language === 'mermaid') {
      // Percent-encoded: the sanitizer drops attribute values that contain "-->", which flowcharts use.
      return `<figure class="diagram" data-mermaid="${encodeURIComponent(token.content)}"></figure>\n`;
    }
    return defaultFence ? defaultFence(tokens, idx, options, env, self) : self.renderToken(tokens, idx, options);
  };

  rules.blockquote_open = (tokens, idx, options, _env, self) => {
    const meta = tokens[idx]?.meta as CalloutMeta | null | undefined;
    if (!meta?.callout) return self.renderToken(tokens, idx, options);
    const family = calloutFamily(meta.callout);
    const callout = escapeHtml(meta.callout);
    return `<div class="callout callout-${family}" data-callout="${callout}"><div class="callout-title">${calloutIcon(family)}${escapeHtml(meta.title)}</div><div class="callout-body">\n`;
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

  // A table scrolls inside its own box, so a wide one never widens the page. The box takes focus so a
  // keyboard can scroll it, and it is named so a screen reader knows what the box holds.
  rules.table_open = (tokens, idx, options, _env, self) =>
    `<div class="table-wrap" tabindex="0" role="region" aria-label="Table">${self.renderToken(tokens, idx, options)}`;
  rules.table_close = (tokens, idx, options, _env, self) => `${self.renderToken(tokens, idx, options)}</div>`;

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

