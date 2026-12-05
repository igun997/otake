import { styleTags, Tag } from '@lezer/highlight';
import type { BlockParser, MarkdownConfig } from '@lezer/markdown';

/** Highlight tag of a front matter block: dimmed monospace in the source editor. */
export const frontMatterTag = Tag.define();

const FENCE = '---';

/**
 * Reads a `---` … `---` block that opens the document as one node, so its `key: value` lines are
 * not read as a setext heading. It only starts at line 0. A block parser cannot look past the next
 * line, so a `---` opener without a closing fence takes the rest of the document as front matter.
 */
const frontMatterBlock: BlockParser = {
  name: 'FrontMatter',
  before: 'HorizontalRule',
  parse(cx, line) {
    if (cx.lineStart !== 0 || line.text.trimEnd() !== FENCE) return false;
    const from = cx.lineStart;
    while (cx.nextLine()) {
      if (line.text.trimEnd() === FENCE) break;
    }
    const to = cx.lineStart + line.text.length;
    cx.nextLine();
    cx.addElement(cx.elt('FrontMatter', from, to));
    return true;
  },
};

/** Markdown parser extension for the front matter block. */
export const frontMatter: MarkdownConfig = {
  defineNodes: ['FrontMatter'],
  parseBlock: [frontMatterBlock],
  props: [styleTags({ FrontMatter: frontMatterTag })],
};
