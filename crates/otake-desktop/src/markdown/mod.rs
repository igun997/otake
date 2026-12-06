//! A note's Markdown as Otake reads it: blocks and inline pieces, with the
//! Obsidian syntax (wikilinks, embeds, tags, callouts) already told apart.
//! The rules follow `web/src/lib/markdown/parser.ts` and `render.ts`; the
//! output is data, so the views draw it and nothing here touches the screen.

pub mod diagram;
pub mod frontmatter;
mod inline;
mod links;
mod parse;

use frontmatter::Property;
pub use links::{file_name, link_base, note_title, wiki_label};
pub use parse::parse;
use std::collections::BTreeSet;

/// A note: its front matter as properties, and its body as blocks.
#[derive(Debug, Clone, Default)]
pub struct Note {
    pub properties: Option<Vec<Property>>,
    pub blocks: Vec<Block>,
    /// The line of the file each top-level block starts on, from 0; it maps a
    /// source line to the block that holds it.
    pub starts: Vec<usize>,
}

#[derive(Debug, Clone)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Heading {
        level: u8,
        text: Vec<Inline>,
        /// The text as a reader sees it, for comparing with the note's title.
        plain: String,
        /// The first heading that repeats the note's title is not shown.
        hidden: bool,
    },
    List(List),
    Quote(Vec<Block>),
    Callout {
        family: Family,
        title: String,
        body: Vec<Block>,
    },
    /// A fenced code block that is not a diagram.
    Code(String),
    /// A fenced `mermaid` block: the diagram's source.
    Diagram(String),
    Table(Table),
    Rule,
}

#[derive(Debug, Clone)]
pub struct List {
    pub ordered: bool,
    pub start: u32,
    /// A tight list has no paragraph spacing inside its items.
    pub tight: bool,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone)]
pub struct Item {
    /// `Some` for a task (`- [ ]` or `- [x]`), with its state.
    pub checked: Option<bool>,
    /// The line of the item in the file, from 0: where a task's box is.
    /// The editor's task toggle reads it; the reading view only shows it.
    #[allow(dead_code)]
    pub line: usize,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub align: Vec<Align>,
    /// The rows of cells; the first row is the header.
    pub rows: Vec<Vec<Vec<Inline>>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

/// The colour family of a callout, which decides its accent and icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Info,
    Tip,
    Warning,
    Danger,
    Neutral,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    /// Text with its emphasis, possibly a link.
    Text {
        text: String,
        style: Style,
        link: Option<Link>,
    },
    /// `[[target]]` or `[[target|alias]]`; `target` may carry `#heading`.
    Wiki {
        target: String,
        alias: Option<String>,
    },
    /// `![[target]]`, or a relative Markdown image `![alt](src)`.
    Embed {
        target: String,
        alias: Option<String>,
        alt: Option<String>,
    },
    /// `#tag`, without the `#`.
    Tag(String),
    /// An image with an address outside the vault.
    RemoteImage { src: String, alt: String },
    /// A line break that the author wrote.
    Break,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

/// Where a link in the text points.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A vault-relative link, decoded; resolved against the workspace.
    Note(String),
    /// Any other address, opened outside the app.
    Web(String),
    /// A fragment or an empty address: nothing happens on click.
    Inert,
}

impl Inline {
    /// Plain text with no style and no link.
    pub fn plain(text: &str) -> Inline {
        Inline::Text {
            text: text.to_owned(),
            style: Style::default(),
            link: None,
        }
    }
}

impl Note {
    /// Makes the first heading hidden when it repeats the note's title: the
    /// page already shows the title, and the web does the same.
    pub fn hide_title(&mut self, title: &str) {
        if let Some(Block::Heading {
            level: 1,
            plain,
            hidden,
            ..
        }) = self.blocks.first_mut()
        {
            *hidden = plain.trim().to_lowercase() == title.to_lowercase();
        }
    }

    /// Every link target of the note, and the note part of each one, so that
    /// one resolve call answers all of them.
    pub fn link_targets(&self) -> Vec<String> {
        let mut targets = BTreeSet::new();
        let mut add = |target: &str| {
            if !target.is_empty() {
                targets.insert(target.to_owned());
            }
            let base = link_base(target);
            if !base.is_empty() {
                targets.insert(base.to_owned());
            }
        };
        each_inline(&self.blocks, &mut |inline| match inline {
            Inline::Wiki { target, .. } | Inline::Embed { target, .. } => add(target),
            Inline::Text {
                link: Some(Link::Note(target)),
                ..
            } => add(target),
            _ => {}
        });
        for property in self.properties.iter().flatten() {
            for value in &property.values {
                if let Some((target, _)) = frontmatter::wiki_value(value) {
                    add(&target);
                }
            }
        }
        targets.into_iter().collect()
    }
}

/// Calls `visit` on every inline piece of `blocks`, including those inside
/// lists, quotes, callouts and tables.
pub fn each_inline<'a>(blocks: &'a [Block], visit: &mut dyn FnMut(&'a Inline)) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) | Block::Heading { text: inlines, .. } => {
                for inline in inlines {
                    visit(inline);
                }
            }
            Block::List(list) => {
                for item in &list.items {
                    each_inline(&item.blocks, visit);
                }
            }
            Block::Quote(body) | Block::Callout { body, .. } => each_inline(body, visit),
            Block::Table(table) => {
                for cell in table.rows.iter().flatten() {
                    for inline in cell {
                        visit(inline);
                    }
                }
            }
            Block::Code(_) | Block::Diagram(_) | Block::Rule => {}
        }
    }
}

/// Calls `visit` on the source of every diagram in `blocks`.
pub fn each_diagram<'a>(blocks: &'a [Block], visit: &mut dyn FnMut(&'a str)) {
    for block in blocks {
        match block {
            Block::Diagram(source) => visit(source),
            Block::List(list) => {
                for item in &list.items {
                    each_diagram(&item.blocks, visit);
                }
            }
            Block::Quote(body) | Block::Callout { body, .. } => each_diagram(body, visit),
            Block::Paragraph(_)
            | Block::Heading { .. }
            | Block::Code(_)
            | Block::Table(_)
            | Block::Rule => {}
        }
    }
}

/// The text a reader sees for some inline pieces: what a heading shows, what
/// a title is compared with.
pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text { text, .. } => out.push_str(text),
            Inline::Wiki { target, alias } => out.push_str(&wiki_label(target, alias.as_deref())),
            Inline::Tag(name) => {
                out.push('#');
                out.push_str(name);
            }
            Inline::Break => out.push(' '),
            Inline::Embed { .. } | Inline::RemoteImage { .. } => {}
        }
    }
    out
}

/// The top-level block that holds source line `line` (from 0): the last block
/// that starts at or before it. None before the first block, as in the front matter.
pub fn block_at_line(starts: &[usize], line: usize) -> Option<usize> {
    starts
        .partition_point(|&start| start <= line)
        .checked_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_belongs_to_the_block_that_starts_last_before_it() {
        let starts = [4, 7, 12];
        assert_eq!(block_at_line(&starts, 0), None);
        assert_eq!(block_at_line(&starts, 4), Some(0));
        assert_eq!(block_at_line(&starts, 6), Some(0));
        assert_eq!(block_at_line(&starts, 7), Some(1));
        assert_eq!(block_at_line(&starts, 40), Some(2));
        assert_eq!(block_at_line(&[], 3), None);
    }
}
