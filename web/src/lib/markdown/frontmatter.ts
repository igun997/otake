/** A YAML front matter block, read as flat key/value pairs (no nested mappings). `list` marks a sequence. */
export type FrontMatter = { key: string; values: string[]; list: boolean }[];

export type SplitNote = {
  frontMatter: FrontMatter | null;
  body: string;
  /** Number of source lines before the body (front matter plus its delimiters). */
  bodyLine: number;
};

function unquote(value: string): string {
  const v = value.trim();
  if (v.length >= 2 && ((v.startsWith('"') && v.endsWith('"')) || (v.startsWith("'") && v.endsWith("'")))) {
    return v.slice(1, -1);
  }
  return v;
}

/** Reads the subset of YAML that front matter uses: `key: value`, `key: [a, b]`, and `- item` lists. */
function parseSubset(lines: string[]): FrontMatter {
  const out: FrontMatter = [];
  let current: FrontMatter[number] | null = null;
  for (const raw of lines) {
    if (!raw.trim() || raw.trimStart().startsWith('#')) continue;
    const item = /^\s*-\s+(.*)$/.exec(raw);
    if (item && current) {
      current.values.push(unquote(item[1] ?? ''));
      current.list = true;
      continue;
    }
    const kv = /^([^\s#][^:]*):(.*)$/.exec(raw);
    if (!kv) continue;
    current = { key: (kv[1] ?? '').trim(), values: [], list: false };
    out.push(current);
    const value = (kv[2] ?? '').trim();
    // `[[target]]` is a wikilink, not a bracket list.
    if (value.startsWith('[') && value.endsWith(']') && !value.startsWith('[[')) {
      current.list = true;
      current.values = value
        .slice(1, -1)
        .split(',')
        .map((v) => unquote(v))
        .filter((v) => v.length > 0);
    } else if (value) {
      current.values.push(unquote(value));
    }
  }
  return out;
}

/** Separates a leading `---` front matter block from the Markdown body. */
export function splitFrontMatter(content: string): SplitNote {
  const none: SplitNote = { frontMatter: null, body: content, bodyLine: 0 };
  if (!content.startsWith('---')) return none;
  const lines = content.split('\n');
  if ((lines[0] ?? '').trimEnd() !== '---') return none;
  let end = -1;
  for (let i = 1; i < lines.length; i++) {
    if ((lines[i] ?? '').trimEnd() === '---') {
      end = i;
      break;
    }
  }
  if (end < 0) return none;
  return {
    frontMatter: parseSubset(lines.slice(1, end)),
    body: lines.slice(end + 1).join('\n'),
    bodyLine: end + 1,
  };
}
