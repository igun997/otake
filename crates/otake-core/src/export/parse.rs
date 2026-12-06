//! Markdown of a note to the document model. Front matter becomes a properties
//! table, `![[image]]` embeds become images, other wikilinks become their label,
//! and GFM (tables, task lists, strikethrough) is read as written.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

use super::model::{
    plain_text, Align, Block, Document, Image, ImageFormat, Inlines, Item, Picture, Span, Style,
    Table,
};
use super::Assets;
use crate::diagram;
use crate::kind::Kind;
use crate::paths;

pub const MERMAID_CAPTION: &str = "Mermaid diagram (source code)";

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_WIKILINKS
}

/// Reads a note into a document. The title comes from the front matter, else the
/// first top-level heading, else `fallback_title`; it opens the document as its
/// first heading unless the note already starts with that heading.
pub fn note(source: &str, fallback_title: &str, assets: &dyn Assets) -> Document {
    let (properties, body) = split_front_matter(source);
    let body = embeds_as_markdown(body);
    let mut walk = Walk {
        events: Parser::new_ext(&body, options()).collect(),
        pos: 0,
        assets,
        images: Vec::new(),
    };
    let mut blocks = walk.blocks(|_| false);

    let first_heading = blocks.iter().find_map(|block| match block {
        Block::Heading { level: 1, content } => Some(plain_text(content)),
        _ => None,
    });
    let title = properties
        .iter()
        .find(|(key, value)| key == "title" && !value.is_empty())
        .map(|(_, value)| value.clone())
        .or_else(|| first_heading.clone().filter(|text| !text.trim().is_empty()))
        .unwrap_or_else(|| fallback_title.to_string());

    let mut opening = Vec::new();
    let starts_with_title = matches!(
        blocks.first(),
        Some(Block::Heading { level: 1, content }) if plain_text(content) == title
    );
    if !starts_with_title {
        opening.push(Block::Heading {
            level: 1,
            content: vec![Span::plain(title.clone())],
        });
    }
    if !properties.is_empty() {
        opening.push(Block::Properties(properties));
    }
    opening.append(&mut blocks);
    Document {
        title,
        blocks: opening,
    }
}

/// The front matter as key and value pairs (lists joined with commas), and the Markdown after it.
pub fn split_front_matter(src: &str) -> (Vec<(String, String)>, &str) {
    let Some(rest) = src
        .strip_prefix("---\n")
        .or_else(|| src.strip_prefix("---\r\n"))
    else {
        return (Vec::new(), src);
    };
    let mut offset = src.len() - rest.len();
    let mut lines: Vec<&str> = Vec::new();
    let mut closed = false;
    for raw in rest.split_inclusive('\n') {
        offset += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        if line == "---" || line == "..." {
            closed = true;
            break;
        }
        lines.push(line);
    }
    if !closed {
        return (Vec::new(), src);
    }

    let mut pairs = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() || key.starts_with(['#', '-']) || line.starts_with([' ', '\t']) {
            continue;
        }
        let value = value.trim();
        let mut items: Vec<String> = Vec::new();
        if value.is_empty() {
            while i < lines.len() {
                let Some(item) = lines[i].trim_start().strip_prefix('-') else {
                    break;
                };
                items.push(property_text(unquote(item.trim())));
                i += 1;
            }
        } else if let Some(inner) = value
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .filter(|_| !value.starts_with("[["))
        {
            items.extend(
                inner
                    .split(',')
                    .map(|item| property_text(unquote(item.trim())))
                    .filter(|item| !item.is_empty()),
            );
        } else {
            items.push(property_text(unquote(value)));
        }
        pairs.push((key.to_string(), items.join(", ")));
    }
    (pairs, &src[offset..])
}

fn unquote(text: &str) -> &str {
    for quote in ['"', '\''] {
        if text.len() >= 2 && text.starts_with(quote) && text.ends_with(quote) {
            return &text[1..text.len() - 1];
        }
    }
    text
}

/// The text of a property value with each wikilink replaced by its label: the alias
/// of `[[Note|Alias]]`, else the target.
fn property_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else {
            break;
        };
        out.push_str(&rest[..start]);
        let inner = &after[..end];
        let (target, alias) = inner.split_once('|').unwrap_or((inner, ""));
        out.push_str(if alias.trim().is_empty() {
            target
        } else {
            alias
        });
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Rewrites `![[file]]` as a Markdown image when the file is an image, and as a
/// wikilink otherwise. Code spans and fenced blocks are left as they are.
fn embeds_as_markdown(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut fence: Option<(char, usize)> = None;
    for raw in body.split_inclusive('\n') {
        let trimmed = raw.trim_start();
        match (fence, fence_marker(trimmed)) {
            (None, Some(marker)) => {
                fence = Some(marker);
                out.push_str(raw);
            }
            (Some((ch, len)), Some((c, l))) if c == ch && l >= len => {
                fence = None;
                out.push_str(raw);
            }
            (Some(_), _) => out.push_str(raw),
            (None, None) => {
                // Split on backticks: the even parts lie outside code spans.
                let parts: Vec<&str> = raw.split('`').collect();
                for (index, part) in parts.iter().enumerate() {
                    if index > 0 {
                        out.push('`');
                    }
                    if index % 2 == 0 {
                        out.push_str(&replace_embeds(part));
                    } else {
                        out.push_str(part);
                    }
                }
            }
        }
    }
    out
}

fn fence_marker(trimmed: &str) -> Option<(char, usize)> {
    let ch = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = trimmed.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some((ch, len))
}

fn replace_embeds(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("![[") {
        let after = &rest[start + 3..];
        let Some(end) = after.find("]]") else {
            break;
        };
        let inner = &after[..end];
        out.push_str(&rest[..start]);
        let target = inner.split_once('|').map_or(inner, |(target, _)| target);
        let file = target.split('#').next().unwrap_or(target).trim();
        if !file.is_empty() && Kind::of(file) == Kind::Image {
            // The angle brackets let a file name carry spaces.
            out.push_str(&format!("![{}](<{file}>)", paths::stem(file)));
        } else {
            out.push_str(&format!("[[{inner}]]"));
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Percent-decodes a link destination; invalid escapes are kept as written.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Walk<'a, 'b> {
    events: Vec<Event<'a>>,
    pos: usize,
    assets: &'b dyn Assets,
    /// Images found in the inline run being read; they follow that run as blocks.
    images: Vec<Block>,
}

fn is_block_start(event: &Event) -> bool {
    matches!(
        event,
        Event::Start(
            Tag::Paragraph
                | Tag::Heading { .. }
                | Tag::BlockQuote(_)
                | Tag::CodeBlock(_)
                | Tag::List(_)
                | Tag::Item
                | Tag::Table(_)
                | Tag::TableHead
                | Tag::TableRow
                | Tag::TableCell
                | Tag::HtmlBlock
                | Tag::FootnoteDefinition(_)
        ) | Event::Rule
    )
}

fn align(alignment: &Alignment) -> Align {
    match alignment {
        Alignment::None => Align::None,
        Alignment::Left => Align::Left,
        Alignment::Center => Align::Center,
        Alignment::Right => Align::Right,
    }
}

impl<'a, 'b> Walk<'a, 'b> {
    fn current(&self) -> Option<&Event<'a>> {
        self.events.get(self.pos)
    }

    /// Reads blocks up to the end tag `closes` accepts (consumed), or to the end of the input.
    fn blocks(&mut self, closes: fn(&TagEnd) -> bool) -> Vec<Block> {
        let mut out = Vec::new();
        while let Some(event) = self.current().cloned() {
            match event {
                Event::End(end) if closes(&end) => {
                    self.pos += 1;
                    break;
                }
                Event::Start(Tag::Paragraph) => {
                    self.pos += 1;
                    let content = self.inlines(|e| matches!(e, Event::End(TagEnd::Paragraph)));
                    self.skip_end();
                    self.push_inline_block(&mut out, Block::Paragraph(content));
                }
                Event::Start(Tag::Heading { level, .. }) => {
                    self.pos += 1;
                    let content = self.inlines(|e| matches!(e, Event::End(TagEnd::Heading(_))));
                    self.skip_end();
                    self.push_inline_block(
                        &mut out,
                        Block::Heading {
                            level: level as u8,
                            content,
                        },
                    );
                }
                Event::Start(Tag::BlockQuote(_)) => {
                    self.pos += 1;
                    let inner = self.blocks(|e| matches!(e, TagEnd::BlockQuote(_)));
                    out.push(Block::Quote(inner));
                }
                Event::Start(Tag::CodeBlock(kind)) => {
                    self.pos += 1;
                    let mut text = String::new();
                    while let Some(event) = self.current().cloned() {
                        self.pos += 1;
                        match event {
                            Event::Text(part) => text.push_str(&part),
                            Event::End(_) => break,
                            _ => {}
                        }
                    }
                    let mermaid = matches!(&kind, CodeBlockKind::Fenced(lang)
                        if lang.trim().eq_ignore_ascii_case("mermaid"));
                    let picture = mermaid.then(|| diagram::render_png(&text).ok()).flatten();
                    match picture {
                        Some(png) => out.push(Block::Image(Image {
                            alt: "Mermaid diagram".to_string(),
                            picture: Some(Picture {
                                bytes: png.bytes,
                                format: ImageFormat::Png,
                                width: png.width,
                                height: png.height,
                                scale: png.scale,
                            }),
                            centered: true,
                        })),
                        None => out.push(Block::Code {
                            text,
                            caption: mermaid.then(|| MERMAID_CAPTION.to_string()),
                        }),
                    }
                }
                Event::Start(Tag::List(start)) => {
                    self.pos += 1;
                    let items = self.items();
                    out.push(Block::List {
                        ordered: start.is_some(),
                        start: start.unwrap_or(1),
                        items,
                    });
                }
                Event::Start(Tag::Table(alignments)) => {
                    self.pos += 1;
                    out.push(Block::Table(self.table(&alignments)));
                }
                Event::Start(Tag::HtmlBlock) => {
                    self.pos += 1;
                    let content = self.inlines(|e| matches!(e, Event::End(TagEnd::HtmlBlock)));
                    self.skip_end();
                    self.push_inline_block(&mut out, Block::Paragraph(content));
                }
                Event::Start(Tag::FootnoteDefinition(_)) => {
                    // Footnotes are not enabled in the reader; their content is kept as text.
                    self.pos += 1;
                }
                Event::Rule => {
                    self.pos += 1;
                    out.push(Block::Rule);
                }
                Event::End(_) => self.pos += 1,
                Event::Start(_)
                | Event::Text(_)
                | Event::Code(_)
                | Event::SoftBreak
                | Event::HardBreak
                | Event::Html(_)
                | Event::InlineHtml(_)
                | Event::InlineMath(_)
                | Event::DisplayMath(_)
                | Event::FootnoteReference(_)
                | Event::TaskListMarker(_) => {
                    // Tight list items and loose quotes hold inline text without a paragraph.
                    let start = self.pos;
                    let content = self.inlines(is_block_start_or_end);
                    if !content.is_empty() {
                        self.push_inline_block(&mut out, Block::Paragraph(content));
                    }
                    // A stray start tag that reads no inline text is skipped, never looped on.
                    if self.pos == start {
                        self.pos += 1;
                    }
                }
            }
        }
        out
    }

    fn push_inline_block(&mut self, out: &mut Vec<Block>, block: Block) {
        let is_empty =
            matches!(&block, Block::Paragraph(content) if plain_text(content).trim().is_empty());
        if !is_empty {
            out.push(block);
        }
        out.append(&mut self.images);
    }

    fn skip_end(&mut self) {
        if matches!(self.current(), Some(Event::End(_))) {
            self.pos += 1;
        }
    }

    fn items(&mut self) -> Vec<Item> {
        let mut items = Vec::new();
        while let Some(event) = self.current().cloned() {
            match event {
                Event::End(TagEnd::List(_)) => {
                    self.pos += 1;
                    break;
                }
                Event::Start(Tag::Item) => {
                    self.pos += 1;
                    let checked = match (self.events.get(self.pos), self.events.get(self.pos + 1)) {
                        (Some(Event::TaskListMarker(checked)), _) => Some(*checked),
                        (
                            Some(Event::Start(Tag::Paragraph)),
                            Some(Event::TaskListMarker(checked)),
                        ) => Some(*checked),
                        _ => None,
                    };
                    let blocks = self.blocks(|e| matches!(e, TagEnd::Item));
                    items.push(Item { checked, blocks });
                }
                _ => self.pos += 1,
            }
        }
        items
    }

    fn table(&mut self, alignments: &[Alignment]) -> Table {
        let mut header = Vec::new();
        let mut rows = Vec::new();
        while let Some(event) = self.current().cloned() {
            match event {
                Event::End(TagEnd::Table) => {
                    self.pos += 1;
                    break;
                }
                Event::Start(Tag::TableHead) => {
                    self.pos += 1;
                    header = self.cells(|e| matches!(e, TagEnd::TableHead));
                }
                Event::Start(Tag::TableRow) => {
                    self.pos += 1;
                    rows.push(self.cells(|e| matches!(e, TagEnd::TableRow)));
                }
                _ => self.pos += 1,
            }
        }
        Table {
            align: alignments.iter().map(align).collect(),
            header,
            rows,
        }
    }

    fn cells(&mut self, closes: fn(&TagEnd) -> bool) -> Vec<Inlines> {
        let mut cells = Vec::new();
        while let Some(event) = self.current().cloned() {
            match event {
                Event::End(end) if closes(&end) => {
                    self.pos += 1;
                    break;
                }
                Event::Start(Tag::TableCell) => {
                    self.pos += 1;
                    cells.push(self.inlines(|e| matches!(e, Event::End(TagEnd::TableCell))));
                    self.skip_end();
                }
                _ => self.pos += 1,
            }
        }
        cells
    }

    /// Reads inline content up to the event `stop` accepts, which is left unread.
    fn inlines(&mut self, stop: impl Fn(&Event) -> bool) -> Inlines {
        let mut out: Inlines = Vec::new();
        let mut styles = vec![Style::default()];
        while let Some(event) = self.current().cloned() {
            if stop(&event) {
                break;
            }
            self.pos += 1;
            let style = styles.last().cloned().unwrap_or_default();
            match event {
                Event::Text(text) => push_text(&mut out, &text, style),
                Event::Code(text) => push_text(
                    &mut out,
                    &text,
                    Style {
                        code: true,
                        ..style
                    },
                ),
                Event::InlineMath(text)
                | Event::DisplayMath(text)
                | Event::Html(text)
                | Event::InlineHtml(text) => push_text(&mut out, &text, style),
                Event::SoftBreak => push_text(&mut out, " ", style),
                Event::HardBreak => push_text(&mut out, "\n", style),
                Event::FootnoteReference(name) => push_text(&mut out, &format!("[{name}]"), style),
                Event::TaskListMarker(_) => {}
                Event::Start(Tag::Emphasis) => styles.push(Style {
                    italic: true,
                    ..style
                }),
                Event::Start(Tag::Strong) => styles.push(Style {
                    bold: true,
                    ..style
                }),
                Event::Start(Tag::Strikethrough) => styles.push(Style {
                    strike: true,
                    ..style
                }),
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    ..
                }) => {
                    // A wikilink is only its label; a Markdown link keeps its target.
                    let link = match link_type {
                        LinkType::WikiLink { .. } => None,
                        _ => Some(dest_url.to_string()),
                    };
                    styles.push(Style { link, ..style });
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    let alt = self.image_alt();
                    let src = percent_decode(&dest_url);
                    match self.assets.picture(&src) {
                        Some(picture) => self.images.push(Block::Image(Image {
                            alt,
                            picture: Some(picture),
                            centered: false,
                        })),
                        None => push_text(
                            &mut out,
                            &format!("[Image: {}]", if alt.is_empty() { &src } else { &alt }),
                            Style {
                                italic: true,
                                ..style
                            },
                        ),
                    }
                }
                // The stack always keeps the base style below the open ones.
                Event::End(
                    TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link,
                ) if styles.len() > 1 => {
                    styles.pop();
                }
                _ => {}
            }
        }
        out
    }

    /// The text of an image's alternative description, up to its end tag.
    fn image_alt(&mut self) -> String {
        let content = self.inlines(|e| matches!(e, Event::End(TagEnd::Image)));
        self.skip_end();
        plain_text(&content)
    }
}

/// Appends text, merging it into the last span when the style is the same.
fn push_text(out: &mut Inlines, text: &str, style: Style) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.style == style => last.text.push_str(text),
        _ => out.push(Span {
            text: text.to_string(),
            style,
        }),
    }
}

fn is_block_start_or_end(event: &Event) -> bool {
    matches!(event, Event::End(_)) || is_block_start(event)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::Picture;

    struct NoAssets;

    impl Assets for NoAssets {
        fn picture(&self, _src: &str) -> Option<Picture> {
            None
        }
    }

    fn read(source: &str) -> Document {
        note(source, "Fallback", &NoAssets)
    }

    #[test]
    fn front_matter_becomes_properties_and_its_title() {
        let (pairs, body) = split_front_matter(
            "---\ntitle: \"Order flow\"\ntags: [ops, sales]\naliases:\n  - Flow\n---\n# Body\n",
        );
        assert_eq!(
            pairs,
            [
                ("title".to_string(), "Order flow".to_string()),
                ("tags".to_string(), "ops, sales".to_string()),
                ("aliases".to_string(), "Flow".to_string()),
            ]
        );
        assert_eq!(body, "# Body\n");
        assert_eq!(split_front_matter("# No front matter").0, []);
        assert_eq!(
            split_front_matter("---\ntitle: open\n").1,
            "---\ntitle: open\n"
        );
    }

    #[test]
    fn title_opens_the_document_unless_the_note_starts_with_it() {
        let doc = read("---\ntitle: Plan\n---\nSome text\n");
        assert_eq!(doc.title, "Plan");
        assert_eq!(
            doc.blocks[0],
            Block::Heading {
                level: 1,
                content: vec![Span::plain("Plan")]
            }
        );
        assert!(matches!(doc.blocks[1], Block::Properties(_)));

        let doc = read("# Plan\n\nText\n");
        assert_eq!(doc.title, "Plan");
        assert_eq!(doc.blocks.len(), 2);

        let doc = read("Just text\n");
        assert_eq!(doc.title, "Fallback");
        assert_eq!(
            plain_text(match &doc.blocks[0] {
                Block::Heading { content, .. } => content,
                _ => panic!("the title heading"),
            }),
            "Fallback"
        );
    }

    #[test]
    fn inline_formatting_and_links() {
        let doc = read(
            "Plain **bold** and *it* ~~gone~~ `code` [site](https://x.test) [[Wiki|Label]].\n",
        );
        let Block::Paragraph(spans) = &doc.blocks[1] else {
            panic!("a paragraph: {:?}", doc.blocks);
        };
        let bold = spans.iter().find(|s| s.text == "bold").expect("bold");
        assert!(bold.style.bold);
        assert!(spans.iter().any(|s| s.text == "it" && s.style.italic));
        assert!(spans.iter().any(|s| s.text == "gone" && s.style.strike));
        assert!(spans.iter().any(|s| s.text == "code" && s.style.code));
        let site = spans.iter().find(|s| s.text == "site").expect("link");
        assert_eq!(site.style.link.as_deref(), Some("https://x.test"));
        // A wikilink is its label, and carries no link.
        assert!(spans
            .iter()
            .any(|s| s.text.contains("Label") && s.style.link.is_none()));
        assert_eq!(plain_text(spans), "Plain bold and it gone code site Label.");
    }

    #[test]
    fn lists_nest_and_tasks_keep_their_state() {
        let doc = read("- one\n  - nested\n- [x] done\n- [ ] open\n\n1. first\n2. second\n");
        let Block::List { ordered, items, .. } = &doc.blocks[1] else {
            panic!("a list: {:?}", doc.blocks);
        };
        assert!(!ordered);
        assert!(matches!(items[0].blocks.last(), Some(Block::List { .. })));
        // Item 0 holds the nested list; items 1 and 2 are the two tasks.
        assert_eq!(items[1].checked, Some(true));
        assert_eq!(items[2].checked, Some(false));
        assert_eq!(items[0].checked, None);
        let Block::List { ordered, start, .. } = &doc.blocks[2] else {
            panic!("an ordered list");
        };
        assert!(ordered);
        assert_eq!(*start, 1);
    }

    #[test]
    fn tables_mermaid_and_rules() {
        let doc = read(
            "| Item | Qty |\n|:-----|----:|\n| Pen | 2 |\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n---\n\n```rust\nfn x() {}\n```\n",
        );
        let Block::Table(table) = &doc.blocks[1] else {
            panic!("a table: {:?}", doc.blocks);
        };
        assert_eq!(table.align, [Align::Left, Align::Right]);
        assert_eq!(plain_text(&table.header[0]), "Item");
        assert_eq!(plain_text(&table.rows[0][1]), "2");
        assert!(matches!(
            &doc.blocks[2],
            Block::Image(Image {
                picture: Some(Picture {
                    format: ImageFormat::Png,
                    ..
                }),
                centered: true,
                ..
            })
        ));
        assert_eq!(doc.blocks[3], Block::Rule);
        assert!(
            matches!(&doc.blocks[4], Block::Code { caption: None, text } if text == "fn x() {}\n")
        );
    }

    #[test]
    fn wikilink_embeds_of_images_are_images_and_code_is_left_alone() {
        let embedded = embeds_as_markdown("See ![[photo one.png]] and ![[Other]].\n`![[x.png]]`\n");
        assert_eq!(
            embedded,
            "See ![photo one](<photo one.png>) and [[Other]].\n`![[x.png]]`\n"
        );
        assert_eq!(percent_decode("a%20b%zz%2"), "a b%zz%2");
    }

    #[test]
    fn missing_images_keep_their_alt_text() {
        let doc = read("![A chart](charts/x.png)\n");
        assert!(matches!(
            &doc.blocks[1],
            Block::Paragraph(spans) if spans[0].text == "[Image: A chart]" && spans[0].style.italic
        ));
    }
}
