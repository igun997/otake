//! Turns a note into the model of `super`: CommonMark and GFM from the
//! `markdown` crate's syntax tree, with the Obsidian rules of the web's
//! parser applied to its text.

use std::collections::HashMap;

use markdown::mdast::{AlignKind, Node, Text};
use markdown::{to_mdast, ParseOptions};

use super::frontmatter;
use super::inline;
use super::links::{is_relative_link, safe_decode};
use super::{Align, Block, Family, Inline, Item, Link, List, Note, Style, Table};

/// Reads a note: its front matter, then its body.
pub fn parse(content: &str) -> Note {
    let split = frontmatter::split(content);
    let Ok(root) = to_mdast(split.body, &options()) else {
        // The options accept every input, so this stays as text if it ever does not.
        return Note {
            properties: split.properties,
            blocks: vec![Block::Paragraph(vec![Inline::plain(split.body)])],
            starts: vec![split.body_line],
        };
    };
    let children: &[Node] = match &root {
        Node::Root(root) => &root.children,
        _ => &[],
    };
    let mut walk = Walk::new(split.body_line, children);
    let mut blocks = Vec::with_capacity(children.len());
    let mut starts = Vec::with_capacity(children.len());
    for node in children {
        if let Some(block) = walk.block(node) {
            let line = node
                .position()
                .map_or(0, |at| walk.line(Some(at.start.line)));
            starts.push(line);
            blocks.push(block);
        }
    }
    Note {
        properties: split.properties,
        blocks,
        starts,
    }
}

/// GitHub-flavoured Markdown, minus what the web's markdown-it does not read:
/// bare links, footnotes and single-tilde strikethrough.
fn options() -> ParseOptions {
    let mut options = ParseOptions::gfm();
    options.constructs.gfm_autolink_literal = false;
    options.constructs.gfm_footnote_definition = false;
    options.constructs.gfm_label_start_footnote = false;
    options.gfm_strikethrough_single_tilde = false;
    options
}

struct Walk {
    body_line: usize,
    definitions: HashMap<String, String>,
}

impl Walk {
    fn new(body_line: usize, children: &[Node]) -> Walk {
        let definitions = children
            .iter()
            .filter_map(|node| match node {
                Node::Definition(definition) => {
                    Some((definition.identifier.clone(), definition.url.clone()))
                }
                _ => None,
            })
            .collect();
        Walk {
            body_line,
            definitions,
        }
    }

    /// The line of the file a node starts on, from 0, given its line in the body.
    fn line(&self, start: Option<usize>) -> usize {
        self.body_line + start.map_or(0, |line| line.saturating_sub(1))
    }

    fn blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        nodes.iter().filter_map(|node| self.block(node)).collect()
    }

    fn block(&mut self, node: &Node) -> Option<Block> {
        Some(match node {
            Node::Heading(heading) => {
                let text = self.inlines(&heading.children);
                Block::Heading {
                    level: heading.depth,
                    plain: super::plain_text(&text),
                    text,
                    hidden: false,
                }
            }
            Node::Paragraph(paragraph) => Block::Paragraph(self.inlines(&paragraph.children)),
            // With raw HTML off, the web shows markup as the text it is.
            Node::Html(html) => Block::Paragraph(vec![Inline::plain(&html.value)]),
            Node::Code(code) => {
                let language = code.lang.as_deref().unwrap_or("");
                if language.eq_ignore_ascii_case("mermaid") {
                    Block::Diagram(code.value.clone())
                } else {
                    Block::Code(code.value.clone())
                }
            }
            Node::ThematicBreak(_) => Block::Rule,
            Node::Blockquote(quote) => match self.callout(&quote.children) {
                Some(callout) => callout,
                None => Block::Quote(self.blocks(&quote.children)),
            },
            Node::List(list) => Block::List(self.list(list)),
            Node::Table(table) => Block::Table(self.table(table)),
            _ => return None,
        })
    }

    /// `> [!type] Title`: the first line of a quote's first paragraph names
    /// the callout; the rest of that paragraph and the quote's other blocks
    /// are its body.
    fn callout(&mut self, children: &[Node]) -> Option<Block> {
        let Some(Node::Paragraph(first)) = children.first() else {
            return None;
        };
        let Some(Node::Text(leading)) = first.children.first() else {
            return None;
        };
        let marker = callout_marker(&leading.value)?;
        let kind = marker.kind.to_ascii_lowercase();
        let title = match marker.title.trim() {
            "" => capitalize(&kind),
            title => title.to_owned(),
        };
        let mut paragraph: Vec<Node> = Vec::new();
        if !marker.rest.trim().is_empty() {
            paragraph.push(Node::Text(Text {
                value: marker.rest.to_owned(),
                position: None,
            }));
        }
        paragraph.extend(first.children[1..].iter().cloned());
        let mut body = Vec::new();
        if !paragraph.is_empty() {
            body.push(Block::Paragraph(self.inlines(&paragraph)));
        }
        body.extend(self.blocks(&children[1..]));
        Some(Block::Callout {
            family: family_of(&kind),
            title,
            body,
        })
    }

    fn list(&mut self, list: &markdown::mdast::List) -> List {
        let mut items = Vec::new();
        for node in &list.children {
            if let Node::ListItem(item) = node {
                items.push(Item {
                    checked: item.checked,
                    line: self.line(item.position.as_ref().map(|position| position.start.line)),
                    blocks: self.blocks(&item.children),
                });
            }
        }
        List {
            ordered: list.ordered,
            start: list.start.unwrap_or(1),
            tight: !list.spread,
            items,
        }
    }

    fn table(&mut self, table: &markdown::mdast::Table) -> Table {
        let align = table
            .align
            .iter()
            .map(|align| match align {
                AlignKind::Left => Align::Left,
                AlignKind::Center => Align::Center,
                AlignKind::Right => Align::Right,
                AlignKind::None => Align::None,
            })
            .collect();
        let mut rows = Vec::new();
        for node in &table.children {
            if let Node::TableRow(row) = node {
                let mut cells = Vec::new();
                for cell in &row.children {
                    if let Node::TableCell(cell) = cell {
                        cells.push(self.inlines(&cell.children));
                    }
                }
                rows.push(cells);
            }
        }
        Table { align, rows }
    }

    fn inlines(&self, nodes: &[Node]) -> Vec<Inline> {
        let mut out = Vec::new();
        let mut before = None;
        self.push_inlines(nodes, Style::default(), None, &mut before, &mut out);
        out
    }

    /// Appends the inline pieces of `nodes`. `before` is the last character
    /// written, so that a tag after a formatting mark is not taken as one.
    fn push_inlines(
        &self,
        nodes: &[Node],
        style: Style,
        link: Option<&Link>,
        before: &mut Option<char>,
        out: &mut Vec<Inline>,
    ) {
        for node in nodes {
            match node {
                Node::Text(text) => {
                    inline::scan(&text.value, *before, style, link, out);
                    if let Some(last) = text.value.chars().last() {
                        *before = Some(last);
                    }
                }
                Node::InlineCode(code) => {
                    let style = Style {
                        code: true,
                        ..style
                    };
                    out.push(piece(&code.value, style, link));
                    *before = Some('`');
                }
                Node::Emphasis(emphasis) => {
                    let style = Style {
                        italic: true,
                        ..style
                    };
                    self.push_inlines(&emphasis.children, style, link, before, out);
                    *before = Some('*');
                }
                Node::Strong(strong) => {
                    let style = Style {
                        bold: true,
                        ..style
                    };
                    self.push_inlines(&strong.children, style, link, before, out);
                    *before = Some('*');
                }
                Node::Delete(delete) => {
                    let style = Style {
                        strike: true,
                        ..style
                    };
                    self.push_inlines(&delete.children, style, link, before, out);
                    *before = Some('~');
                }
                Node::Link(link_node) => {
                    let target = classify(&link_node.url);
                    self.push_inlines(&link_node.children, style, Some(&target), before, out);
                    *before = Some(')');
                }
                Node::LinkReference(reference) => {
                    match self.definitions.get(&reference.identifier) {
                        Some(url) => {
                            let target = classify(url);
                            self.push_inlines(
                                &reference.children,
                                style,
                                Some(&target),
                                before,
                                out,
                            );
                        }
                        None => {
                            out.push(piece("[", style, link));
                            self.push_inlines(&reference.children, style, link, before, out);
                            out.push(piece("]", style, link));
                        }
                    }
                    *before = Some(']');
                }
                Node::Image(image) => out.push(image_piece(&image.url, &image.alt)),
                Node::ImageReference(reference) => {
                    match self.definitions.get(&reference.identifier) {
                        Some(url) => out.push(image_piece(url, &reference.alt)),
                        None => out.push(piece(&format!("![{}]", reference.alt), style, link)),
                    }
                }
                Node::Break(_) => {
                    out.push(Inline::Break);
                    *before = Some('\n');
                }
                Node::Html(html) => {
                    out.push(piece(&html.value, style, link));
                    *before = Some('>');
                }
                _ => {}
            }
        }
    }
}

fn piece(text: &str, style: Style, link: Option<&Link>) -> Inline {
    Inline::Text {
        text: text.to_owned(),
        style,
        link: link.cloned(),
    }
}

/// A Markdown image: a vault file to embed, or an address the app does not load.
fn image_piece(url: &str, alt: &str) -> Inline {
    if is_relative_link(url) {
        Inline::Embed {
            target: safe_decode(url),
            alias: None,
            alt: Some(alt.to_owned()),
        }
    } else {
        Inline::RemoteImage {
            src: url.to_owned(),
            alt: alt.to_owned(),
        }
    }
}

/// What a link's address points at.
fn classify(url: &str) -> Link {
    if is_relative_link(url) {
        Link::Note(safe_decode(url))
    } else if url.is_empty() || url.starts_with('#') || url.starts_with('/') {
        Link::Inert
    } else {
        Link::Web(url.to_owned())
    }
}

/// The parts of a callout's first line: `[!type]`, the title after it, and
/// the text that follows on the lines below.
struct Marker<'a> {
    kind: &'a str,
    title: &'a str,
    rest: &'a str,
}

/// `^\[!([\w-]+)\]([+-]?)[ \t]*([^\n]*)\n?([\s\S]*)$`.
fn callout_marker(text: &str) -> Option<Marker<'_>> {
    let body = text.strip_prefix("[!")?;
    let close = body.find(']')?;
    let kind = &body[..close];
    if kind.is_empty()
        || !kind
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let mut after = &body[close + 1..];
    if let Some(stripped) = after.strip_prefix(['+', '-']) {
        after = stripped;
    }
    let after = after.trim_start_matches([' ', '\t']);
    let (title, rest) = match after.find('\n') {
        Some(end) => (&after[..end], &after[end + 1..]),
        None => (after, ""),
    };
    Some(Marker { kind, title, rest })
}

/// The colour family of a callout type; unknown types are neutral.
fn family_of(kind: &str) -> Family {
    match kind {
        "note" | "info" | "todo" | "abstract" | "summary" | "tldr" => Family::Info,
        "tip" | "hint" | "important" | "success" | "check" | "done" => Family::Tip,
        "warning" | "caution" | "attention" | "question" | "help" | "faq" => Family::Warning,
        "danger" | "error" | "failure" | "fail" | "missing" | "bug" => Family::Danger,
        _ => Family::Neutral,
    }
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(content: &str) -> Vec<Block> {
        parse(content).blocks
    }

    fn list_of(block: &Block) -> &List {
        match block {
            Block::List(list) => list,
            other => panic!("expected a list, got {other:?}"),
        }
    }

    #[test]
    fn tasks_keep_their_state_and_their_line_in_the_file() {
        let note =
            parse("---\nstatus: draft\n---\n# Launch\n\n- [x] Shipped\n- [ ] Support macros\n");
        let list = list_of(&note.blocks[1]);
        assert_eq!(list.items.len(), 2);
        assert_eq!(list.items[0].checked, Some(true));
        assert_eq!(list.items[0].line, 5);
        assert_eq!(list.items[1].checked, Some(false));
        assert_eq!(list.items[1].line, 6);
    }

    #[test]
    fn a_plain_bullet_is_not_a_task() {
        let list = list_of(&blocks("- one\n- two\n")[0]).clone();
        assert!(list.items.iter().all(|item| item.checked.is_none()));
    }

    #[test]
    fn a_heading_that_repeats_the_title_is_hidden() {
        let mut note = parse("# Order to delivery\n\nText\n");
        note.hide_title("Order to delivery");
        assert!(matches!(
            note.blocks[0],
            Block::Heading { hidden: true, .. }
        ));
        let mut other = parse("# Something else\n");
        other.hide_title("Order to delivery");
        assert!(matches!(
            other.blocks[0],
            Block::Heading { hidden: false, .. }
        ));
    }

    #[test]
    fn a_callout_takes_its_type_title_and_body() {
        let found = blocks("> [!warning] Careful\n> Keep the lid on.\n\n> [!tip]\n> Plain.\n");
        match &found[0] {
            Block::Callout {
                family,
                title,
                body,
            } => {
                assert_eq!(*family, Family::Warning);
                assert_eq!(title, "Careful");
                assert!(matches!(&body[0], Block::Paragraph(_)));
            }
            other => panic!("expected a callout, got {other:?}"),
        }
        match &found[1] {
            Block::Callout { family, title, .. } => {
                assert_eq!(*family, Family::Tip);
                assert_eq!(title, "Tip");
            }
            other => panic!("expected a callout, got {other:?}"),
        }
    }

    #[test]
    fn an_unknown_callout_type_is_neutral_and_a_plain_quote_stays_a_quote() {
        match &blocks("> [!quote] Words\n")[0] {
            Block::Callout { family, .. } => assert_eq!(*family, Family::Neutral),
            other => panic!("expected a callout, got {other:?}"),
        }
        assert!(matches!(blocks("> just text\n")[0], Block::Quote(_)));
    }

    #[test]
    fn a_mermaid_fence_is_a_diagram_and_other_fences_are_code() {
        let found = blocks("```mermaid\nflowchart LR\n```\n\n```rust\nfn main() {}\n```\n");
        assert!(matches!(&found[0], Block::Diagram(source) if source == "flowchart LR"));
        assert!(matches!(&found[1], Block::Code(code) if code == "fn main() {}"));
    }

    #[test]
    fn wikilinks_and_tags_inside_a_paragraph_are_pieces_of_their_own() {
        let found = blocks("See [[Returns policy]] #process.\n");
        let Block::Paragraph(inlines) = &found[0] else {
            panic!("expected a paragraph");
        };
        assert!(inlines.contains(&Inline::Wiki {
            target: "Returns policy".to_owned(),
            alias: None,
        }));
        assert!(inlines.contains(&Inline::Tag("process".to_owned())));
    }

    #[test]
    fn a_markdown_link_to_a_vault_file_is_a_note_link() {
        let found = blocks("[policy](Returns%20policy.md) and [site](https://example.com)\n");
        let Block::Paragraph(inlines) = &found[0] else {
            panic!("expected a paragraph");
        };
        assert!(inlines.iter().any(|inline| matches!(
            inline,
            Inline::Text { link: Some(Link::Note(target)), .. } if target == "Returns policy.md"
        )));
        assert!(inlines.iter().any(|inline| matches!(
            inline,
            Inline::Text { link: Some(Link::Web(url)), .. } if url == "https://example.com"
        )));
    }

    #[test]
    fn bare_addresses_and_footnotes_stay_text() {
        let found = blocks("See https://example.com and [^1].\n");
        let Block::Paragraph(inlines) = &found[0] else {
            panic!("expected a paragraph");
        };
        assert!(inlines.iter().all(|inline| match inline {
            Inline::Text { link, .. } => link.is_none(),
            _ => true,
        }));
    }

    #[test]
    fn a_table_keeps_its_alignment_and_its_header_row() {
        let found = blocks("| A | B |\n|:--|--:|\n| 1 | 2 |\n");
        let Block::Table(table) = &found[0] else {
            panic!("expected a table");
        };
        assert_eq!(table.align, vec![Align::Left, Align::Right]);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[1].len(), 2);
    }
}
