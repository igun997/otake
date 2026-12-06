//! Lays the document out on A4 pages: text is wrapped with the advances of the
//! embedded faces, blocks are stacked, tables break between rows, and every
//! drawing is recorded as an operation for the writer.

use super::fonts::{Face, Fonts};
use crate::export::model as m;
use crate::export::Picture;

pub const PAGE_W: f32 = 595.28;
pub const PAGE_H: f32 = 841.89;
pub const MARGIN: f32 = 72.0;
const TOP: f32 = MARGIN;
const BOTTOM: f32 = PAGE_H - MARGIN;
const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN;

/// Line height as a multiple of the font size.
const LINE: f32 = 1.5;
const BODY_SIZE: f32 = 10.5;
const CODE_SIZE: f32 = 9.0;
const CAPTION_SIZE: f32 = 8.5;
const PARA_GAP: f32 = 8.0;
/// Space after a paragraph inside a list item, which reads as part of the item.
const ITEM_GAP: f32 = 2.0;
/// Room a heading needs below it on the page: a few lines of what follows it.
const HEADING_KEEP: f32 = 48.0;
const CELL_PAD_X: f32 = 6.0;
const CELL_PAD_Y: f32 = 4.0;
/// Space a list marker takes before the item text.
const MARKER_INDENT: f32 = 20.0;
/// Notion's palette: text, muted text, link, code background, header background, border.
pub const TEXT: u32 = 0x37_35_2F;
pub const MUTED: u32 = 0x78_77_74;
pub const LINK: u32 = 0x23_83_E2;
pub const CODE_BG: u32 = 0xF1_F1_EF;
pub const HEAD_BG: u32 = 0xF7_F6_F3;
pub const BORDER: u32 = 0xE9_E9_E7;

/// How a run of text is set.
#[derive(Clone, Copy)]
pub struct Base {
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: u32,
}

const BODY: Base = Base {
    size: BODY_SIZE,
    bold: false,
    italic: false,
    color: TEXT,
};

/// The look of one character.
#[derive(Clone, PartialEq)]
pub struct Attr {
    pub face: Face,
    pub size: f32,
    pub color: u32,
    pub link: Option<String>,
    pub strike: bool,
    pub background: Option<u32>,
}

/// A run of characters with one look, placed on a line.
#[derive(Clone)]
pub struct Frag {
    /// Offset from the start of its line.
    pub x: f32,
    pub width: f32,
    pub text: String,
    pub attr: Attr,
}

/// A line of text. `baseline` is the distance from its top to the baseline.
#[derive(Clone)]
pub struct Line {
    pub frags: Vec<Frag>,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
}

/// One drawing. Positions are in points from the top-left corner of the page.
pub enum Op {
    Text {
        x: f32,
        /// Baseline.
        y: f32,
        face: Face,
        size: f32,
        color: u32,
        text: String,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: Option<u32>,
        stroke: Option<u32>,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
        color: u32,
    },
    Image {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        picture: usize,
    },
    Link {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        url: String,
    },
}

#[derive(Default)]
pub struct Page {
    pub ops: Vec<Op>,
}

/// Where a block sits: its left edge, width, the quote bars to its left, and whether
/// it belongs to a list item.
#[derive(Clone)]
pub struct Ctx {
    pub x: f32,
    pub width: f32,
    pub bars: Vec<f32>,
    pub tight: bool,
}

#[derive(Clone)]
enum Marker {
    Bullet,
    Number(String),
    Task(bool),
}

/// The list marker of an item: where it starts, and what it is.
type MarkerAt = (f32, Marker);

pub struct Layout<'f> {
    fonts: &'f Fonts,
    pub pages: Vec<Page>,
    pub pictures: Vec<Picture>,
    /// Top of the next free line on the last page.
    y: f32,
}

pub fn face_of(code: bool, bold: bool, italic: bool) -> Face {
    match (code, bold, italic) {
        (true, _, _) => Face::Mono,
        (false, false, false) => Face::Regular,
        (false, true, false) => Face::Bold,
        (false, false, true) => Face::Italic,
        (false, true, true) => Face::BoldItalic,
    }
}

impl<'f> Layout<'f> {
    pub fn new(fonts: &'f Fonts) -> Layout<'f> {
        Layout {
            fonts,
            pages: vec![Page::default()],
            pictures: Vec::new(),
            y: TOP,
        }
    }

    pub fn document(&mut self, blocks: &[m::Block]) {
        let ctx = Ctx {
            x: MARGIN,
            width: CONTENT_W,
            bars: Vec::new(),
            tight: false,
        };
        self.blocks(blocks, &ctx, None);
    }

    /// Page numbers at the foot of every page.
    pub fn number_pages(&mut self) {
        let size = 8.0;
        for index in 0..self.pages.len() {
            let text = (index + 1).to_string();
            let width: f32 = text
                .chars()
                .map(|ch| self.fonts.advance(Face::Regular, ch, size))
                .sum();
            self.pages[index].ops.push(Op::Text {
                x: (PAGE_W - width) / 2.0,
                y: PAGE_H - 40.0,
                face: Face::Regular,
                size,
                color: MUTED,
                text,
            });
        }
    }

    fn push(&mut self, op: Op) {
        if let Some(page) = self.pages.last_mut() {
            page.ops.push(op);
        }
    }

    /// Makes room for `height` on the current page, or starts the next one.
    fn room(&mut self, height: f32) {
        if self.y + height > BOTTOM && self.y > TOP {
            self.pages.push(Page::default());
            self.y = TOP;
        }
    }

    fn blocks(&mut self, blocks: &[m::Block], ctx: &Ctx, marker: Option<MarkerAt>) {
        for (index, block) in blocks.iter().enumerate() {
            let own = if index == 0 { marker.clone() } else { None };
            match (block, own) {
                (m::Block::Paragraph(content), own) => self.paragraph(content, ctx, own),
                (block, Some((x, marker))) => {
                    // A marker before a block that is not text stands on a line of its own.
                    let (height, baseline) = self.metrics(Face::Regular, BODY_SIZE);
                    self.room(height);
                    let top = self.y;
                    self.draw_marker(x, top + baseline, &marker);
                    self.y += height;
                    self.block(block, ctx);
                }
                (block, None) => self.block(block, ctx),
            }
        }
    }

    fn block(&mut self, block: &m::Block, ctx: &Ctx) {
        match block {
            m::Block::Heading { level, content } => self.heading(*level, content, ctx),
            m::Block::Paragraph(content) => self.paragraph(content, ctx, None),
            m::Block::List {
                ordered,
                start,
                items,
            } => self.list(*ordered, *start, items, ctx),
            m::Block::Quote(inner) => {
                let mut quoted = ctx.clone();
                quoted.bars.push(ctx.x);
                quoted.x += 14.0;
                quoted.width -= 14.0;
                self.blocks(inner, &quoted, None);
                self.y += 2.0;
            }
            m::Block::Code { text, caption } => self.code(text, caption.as_deref(), ctx),
            m::Block::Table(table) => {
                let header = (!table.header.is_empty()).then(|| table.header.clone());
                self.grid(header, table.rows.clone(), &table.align, ctx, false);
            }
            m::Block::Rule => {
                self.room(12.0);
                let y = self.y + 6.0;
                self.push(Op::Line {
                    x1: ctx.x,
                    y1: y,
                    x2: ctx.x + ctx.width,
                    y2: y,
                    width: 0.8,
                    color: BORDER,
                });
                self.y += 12.0;
            }
            m::Block::Image(image) => self.image(image, ctx),
            m::Block::Properties(pairs) => {
                let rows: Vec<Vec<m::Inlines>> = pairs
                    .iter()
                    .map(|(key, value)| {
                        vec![
                            vec![m::Span::plain(key.as_str())],
                            vec![m::Span::plain(value.as_str())],
                        ]
                    })
                    .collect();
                self.grid(None, rows, &[], ctx, true);
            }
        }
    }

    /// Height of a line of `face` at `size`, and its baseline.
    fn metrics(&self, face: Face, size: f32) -> (f32, f32) {
        let height = size * LINE;
        let content = self.fonts.ascent(face, size) + self.fonts.descent(face, size);
        (
            height,
            (height - content) / 2.0 + self.fonts.ascent(face, size),
        )
    }

    fn heading(&mut self, level: u8, content: &m::Inlines, ctx: &Ctx) {
        let (size, before, after) = match level {
            1 => (22.0, 14.0, 4.0),
            2 => (17.0, 12.0, 3.0),
            3 => (14.0, 10.0, 2.0),
            _ => (12.0, 8.0, 2.0),
        };
        let base = Base {
            size,
            bold: true,
            italic: false,
            color: TEXT,
        };
        let lines = self.wrap(content, ctx.width, base);
        if let Some(first) = lines.first() {
            // A heading is never left alone at the foot of a page.
            self.room(before + first.height + HEADING_KEEP);
        }
        self.y += before;
        self.flow(&lines, ctx);
        self.y += after;
    }

    fn paragraph(&mut self, content: &m::Inlines, ctx: &Ctx, marker: Option<MarkerAt>) {
        let lines = self.wrap(content, ctx.width, BODY);
        self.flow_with_marker(&lines, ctx, marker);
        self.y += if ctx.tight { ITEM_GAP } else { PARA_GAP };
    }

    fn flow_with_marker(&mut self, lines: &[Line], ctx: &Ctx, marker: Option<MarkerAt>) {
        for (index, line) in lines.iter().enumerate() {
            self.room(line.height);
            let top = self.y;
            if index == 0 {
                if let Some((x, marker)) = &marker {
                    self.draw_marker(*x, top + line.baseline, marker);
                }
            }
            self.draw_line(line, ctx.x, top, ctx.width, m::Align::None, &ctx.bars);
            self.y += line.height;
        }
    }

    fn flow(&mut self, lines: &[Line], ctx: &Ctx) {
        for line in lines {
            self.room(line.height);
            let top = self.y;
            self.draw_line(line, ctx.x, top, ctx.width, m::Align::None, &ctx.bars);
            self.y += line.height;
        }
    }

    fn list(&mut self, ordered: bool, start: u64, items: &[m::Item], ctx: &Ctx) {
        for (index, item) in items.iter().enumerate() {
            let marker = match item.checked {
                Some(checked) => Marker::Task(checked),
                None if ordered => Marker::Number(format!("{}.", start + index as u64)),
                None => Marker::Bullet,
            };
            let item_ctx = Ctx {
                x: ctx.x + MARKER_INDENT,
                width: ctx.width - MARKER_INDENT,
                bars: ctx.bars.clone(),
                tight: true,
            };
            self.blocks(&item.blocks, &item_ctx, Some((ctx.x, marker)));
            self.y += 2.0;
        }
        self.y += 2.0;
    }

    fn draw_marker(&mut self, x: f32, baseline: f32, marker: &Marker) {
        match marker {
            Marker::Bullet => self.push(Op::Text {
                x: x + 4.0,
                y: baseline,
                face: Face::Regular,
                size: BODY_SIZE,
                color: TEXT,
                text: "•".to_string(),
            }),
            Marker::Number(text) => self.push(Op::Text {
                x,
                y: baseline,
                face: Face::Regular,
                size: BODY_SIZE,
                color: TEXT,
                text: text.clone(),
            }),
            Marker::Task(checked) => {
                let size = 8.5;
                let top = baseline - size * 0.85;
                let left = x + 1.0;
                self.push(Op::Rect {
                    x: left,
                    y: top,
                    w: size,
                    h: size,
                    fill: checked.then_some(LINK),
                    stroke: (!checked).then_some(MUTED),
                });
                if *checked {
                    // The tick, in white, as two strokes.
                    let (ax, ay) = (left + 2.0, top + 4.4);
                    let (bx, by) = (left + 3.6, top + 6.2);
                    let (cx, cy) = (left + 6.6, top + 2.6);
                    self.push(Op::Line {
                        x1: ax,
                        y1: ay,
                        x2: bx,
                        y2: by,
                        width: 1.2,
                        color: 0xFF_FF_FF,
                    });
                    self.push(Op::Line {
                        x1: bx,
                        y1: by,
                        x2: cx,
                        y2: cy,
                        width: 1.2,
                        color: 0xFF_FF_FF,
                    });
                }
            }
        }
    }

    fn code(&mut self, text: &str, caption: Option<&str>, ctx: &Ctx) {
        let pad = 8.0;
        let lines = wrap_code(self.fonts, text, ctx.width - 2.0 * pad, CODE_SIZE);
        for line in &lines {
            self.room(line.height);
            let top = self.y;
            self.push(Op::Rect {
                x: ctx.x,
                y: top,
                w: ctx.width,
                h: line.height,
                fill: Some(CODE_BG),
                stroke: None,
            });
            self.draw_line(
                line,
                ctx.x + pad,
                top,
                ctx.width - 2.0 * pad,
                m::Align::None,
                &ctx.bars,
            );
            self.y += line.height;
        }
        if let Some(caption) = caption {
            let base = Base {
                size: CAPTION_SIZE,
                bold: false,
                italic: true,
                color: MUTED,
            };
            let spans = vec![m::Span::plain(caption)];
            let lines = self.wrap(&spans, ctx.width, base);
            self.y += 4.0;
            self.flow(&lines, ctx);
        }
        self.y += PARA_GAP;
    }

    fn image(&mut self, image: &m::Image, ctx: &Ctx) {
        let Some(picture) = &image.picture else {
            let base = Base {
                size: BODY_SIZE,
                bold: false,
                italic: true,
                color: MUTED,
            };
            let spans = vec![m::Span::plain(format!("[Image: {}]", image.alt))];
            let lines = self.wrap(&spans, ctx.width, base);
            self.flow_with_marker(&lines, ctx, None);
            self.y += PARA_GAP;
            return;
        };
        // Pixels at 96 dpi are three quarters of a point.
        let (px_w, px_h) = picture.size_px();
        let natural_w = px_w * 0.75;
        let natural_h = px_h * 0.75;
        // A diagram takes half a page at most, so that it mostly stays under
        // the text that leads to it; a picture may take the whole page.
        let room = if image.centered {
            (BOTTOM - TOP) / 2.0
        } else {
            BOTTOM - TOP
        };
        let scale = (ctx.width / natural_w).min(room / natural_h).min(1.0);
        let (w, h) = (natural_w * scale, natural_h * scale);
        self.room(h);
        let top = self.y;
        let index = self.pictures.len();
        self.pictures.push(picture.clone());
        self.push(Op::Image {
            x: if image.centered {
                ctx.x + (ctx.width - w) / 2.0
            } else {
                ctx.x
            },
            y: top,
            w,
            h,
            picture: index,
        });
        self.y += h + PARA_GAP;
    }

    /// A table: a header row when `header` is given, then the rows. `first_bold`
    /// sets the first column in bold on a shaded background (a properties table).
    fn grid(
        &mut self,
        header: Option<Vec<m::Inlines>>,
        rows: Vec<Vec<m::Inlines>>,
        aligns: &[m::Align],
        ctx: &Ctx,
        key_value: bool,
    ) {
        let header_cells: Vec<Vec<m::Inlines>> = header.into_iter().collect();
        let header_count = header_cells.len();
        let columns = header_cells
            .iter()
            .chain(rows.iter())
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(1);
        let widths = self.column_widths(header_cells.iter().chain(rows.iter()), columns, ctx.width);

        let mut layouts = Vec::new();
        for (index, cells) in header_cells.iter().chain(rows.iter()).enumerate() {
            let is_header = index < header_count;
            let mut texts = Vec::with_capacity(columns);
            for (column, width) in widths.iter().enumerate() {
                let content = cells.get(column).cloned().unwrap_or_default();
                let bold = is_header || (key_value && column == 0);
                let base = Base {
                    size: BODY_SIZE,
                    bold,
                    italic: false,
                    color: TEXT,
                };
                let lines = self.wrap(&content, width - 2.0 * CELL_PAD_X, base);
                texts.push(lines);
            }
            let height = texts
                .iter()
                .map(|lines| lines.iter().map(|line| line.height).sum::<f32>())
                .fold(0.0f32, f32::max)
                + 2.0 * CELL_PAD_Y;
            layouts.push(RowLayout {
                header: is_header,
                key: key_value,
                texts,
                height: height.max(BODY_SIZE * LINE + 2.0 * CELL_PAD_Y),
            });
        }

        let header_layout = layouts.first().filter(|row| row.header).cloned();
        for row in &layouts {
            if self.y + row.height > BOTTOM && self.y > TOP {
                self.pages.push(Page::default());
                self.y = TOP;
                if let Some(head) = &header_layout {
                    if !row.header {
                        self.draw_row(head, ctx, &widths, aligns);
                    }
                }
            }
            self.draw_row(row, ctx, &widths, aligns);
        }
        self.y += PARA_GAP;
    }

    fn draw_row(&mut self, row: &RowLayout, ctx: &Ctx, widths: &[f32], aligns: &[m::Align]) {
        let top = self.y;
        let mut x = ctx.x;
        for (column, lines) in row.texts.iter().enumerate() {
            let width = widths[column];
            let shaded = row.header || (row.key && column == 0);
            let fill = shaded.then_some(HEAD_BG);
            self.push(Op::Rect {
                x,
                y: top,
                w: width,
                h: row.height,
                fill,
                stroke: Some(BORDER),
            });
            let align = aligns.get(column).copied().unwrap_or(m::Align::None);
            let mut y = top + CELL_PAD_Y;
            for line in lines {
                self.draw_line(
                    line,
                    x + CELL_PAD_X,
                    y,
                    width - 2.0 * CELL_PAD_X,
                    align,
                    &[],
                );
                y += line.height;
            }
            x += width;
        }
        self.y += row.height;
    }

    fn column_widths<'a>(
        &self,
        rows: impl Iterator<Item = &'a Vec<m::Inlines>>,
        columns: usize,
        total: f32,
    ) -> Vec<f32> {
        let mut weights = vec![4.0f32; columns];
        for row in rows {
            for (index, cell) in row.iter().enumerate().take(columns) {
                let length: usize = cell.iter().map(|span| span.text.chars().count()).sum();
                weights[index] = weights[index].max(length.min(40) as f32);
            }
        }
        let sum: f32 = weights.iter().sum();
        weights.iter().map(|weight| total * weight / sum).collect()
    }

    fn wrap(&self, spans: &[m::Span], width: f32, base: Base) -> Vec<Line> {
        wrap(self.fonts, spans, width, base)
    }

    /// Draws one line with its left edge at `x`, aligned inside `width`, its top at `top`.
    fn draw_line(
        &mut self,
        line: &Line,
        x: f32,
        top: f32,
        width: f32,
        align: m::Align,
        bars: &[f32],
    ) {
        let offset = match align {
            m::Align::Center => (width - line.width) / 2.0,
            m::Align::Right => width - line.width,
            m::Align::Left | m::Align::None => 0.0,
        }
        .max(0.0);
        let left = x + offset;
        for bar in bars {
            self.push(Op::Rect {
                x: *bar,
                y: top,
                w: 2.2,
                h: line.height,
                fill: Some(TEXT),
                stroke: None,
            });
        }
        for frag in &line.frags {
            let x = left + frag.x;
            if let Some(background) = frag.attr.background {
                self.push(Op::Rect {
                    x,
                    y: top,
                    w: frag.width,
                    h: line.height,
                    fill: Some(background),
                    stroke: None,
                });
            }
        }
        for frag in &line.frags {
            let x = left + frag.x;
            let baseline = top + line.baseline;
            self.push(Op::Text {
                x,
                y: baseline,
                face: frag.attr.face,
                size: frag.attr.size,
                color: frag.attr.color,
                text: frag.text.clone(),
            });
            if frag.attr.strike {
                let y = baseline - frag.attr.size * 0.3;
                self.push(Op::Line {
                    x1: x,
                    y1: y,
                    x2: x + frag.width,
                    y2: y,
                    width: 0.7,
                    color: frag.attr.color,
                });
            }
            if let Some(url) = &frag.attr.link {
                let y = baseline + frag.attr.size * 0.12;
                self.push(Op::Line {
                    x1: x,
                    y1: y,
                    x2: x + frag.width,
                    y2: y,
                    width: 0.6,
                    color: frag.attr.color,
                });
                self.push(Op::Link {
                    x,
                    y: top,
                    w: frag.width,
                    h: line.height,
                    url: url.clone(),
                });
            }
        }
    }
}

#[derive(Clone)]
struct RowLayout {
    header: bool,
    key: bool,
    texts: Vec<Vec<Line>>,
    height: f32,
}

/// Wraps styled text into lines of at most `width` points. Words stay whole where
/// they fit; a longer word is broken between characters. A `\n` ends a line.
pub fn wrap(fonts: &Fonts, spans: &[m::Span], width: f32, base: Base) -> Vec<Line> {
    let mut pieces: Vec<(char, Attr)> = Vec::new();
    for span in spans {
        let code = span.style.code;
        let face = face_of(
            code,
            span.style.bold || base.bold,
            span.style.italic || base.italic,
        );
        let attr = Attr {
            face,
            size: if code { base.size * 0.9 } else { base.size },
            color: if span.style.link.is_some() {
                LINK
            } else {
                base.color
            },
            link: span.style.link.clone(),
            strike: span.style.strike,
            background: code.then_some(CODE_BG),
        };
        for ch in span.text.chars() {
            if ch == '\n' {
                pieces.push(('\n', attr.clone()));
            } else if !ch.is_control() {
                pieces.push((fonts.resolve(face, ch), attr.clone()));
            }
        }
    }

    let mut lines = Vec::new();
    let mut builder = Builder::default();
    let mut pending_space: Option<Attr> = None;
    let mut i = 0;
    while i < pieces.len() {
        let (ch, attr) = (pieces[i].0, pieces[i].1.clone());
        if ch == '\n' {
            lines.push(builder.take(fonts, base));
            pending_space = None;
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            pending_space = Some(attr);
            i += 1;
            continue;
        }
        let start = i;
        while i < pieces.len() && pieces[i].0 != '\n' && !pieces[i].0.is_whitespace() {
            i += 1;
        }
        let word = &pieces[start..i];
        let word_w: f32 = word
            .iter()
            .map(|(c, a)| fonts.advance(a.face, *c, a.size))
            .sum();
        let space_w = pending_space
            .as_ref()
            .map_or(0.0, |a| fonts.advance(a.face, ' ', a.size));
        if !builder.is_empty() && builder.width + space_w + word_w > width {
            lines.push(builder.take(fonts, base));
            pending_space = None;
        }
        if let Some(space) = pending_space.take() {
            if !builder.is_empty() {
                let advance = fonts.advance(space.face, ' ', space.size);
                builder.push(' ', &space, advance);
            }
        }
        for (c, a) in word {
            let advance = fonts.advance(a.face, *c, a.size);
            if !builder.is_empty() && builder.width + advance > width {
                lines.push(builder.take(fonts, base));
            }
            builder.push(*c, a, advance);
        }
    }
    if !builder.is_empty() {
        lines.push(builder.take(fonts, base));
    }
    lines
}

/// Wraps code: every source line is kept, broken between characters where it is too long.
fn wrap_code(fonts: &Fonts, text: &str, width: f32, size: f32) -> Vec<Line> {
    let attr = Attr {
        face: Face::Mono,
        size,
        color: TEXT,
        link: None,
        strike: false,
        background: None,
    };
    let base = Base {
        size,
        bold: false,
        italic: false,
        color: TEXT,
    };
    let mut lines = Vec::new();
    for source in text.trim_end_matches('\n').split('\n') {
        let mut builder = Builder::default();
        for ch in source.replace('\t', "    ").chars() {
            if ch.is_control() {
                continue;
            }
            let ch = fonts.resolve(Face::Mono, ch);
            let advance = fonts.advance(Face::Mono, ch, size);
            if !builder.is_empty() && builder.width + advance > width {
                lines.push(builder.take(fonts, base));
            }
            builder.push(ch, &attr, advance);
        }
        lines.push(builder.take(fonts, base));
    }
    if lines.is_empty() {
        lines.push(Builder::default().take(fonts, base));
    }
    lines
}

#[derive(Default)]
struct Builder {
    frags: Vec<Frag>,
    width: f32,
}

impl Builder {
    fn is_empty(&self) -> bool {
        self.frags.is_empty()
    }

    fn push(&mut self, ch: char, attr: &Attr, advance: f32) {
        match self.frags.last_mut() {
            Some(frag) if frag.attr == *attr => {
                frag.text.push(ch);
                frag.width += advance;
            }
            _ => self.frags.push(Frag {
                x: self.width,
                width: advance,
                text: ch.to_string(),
                attr: attr.clone(),
            }),
        }
        self.width += advance;
    }

    /// The line built so far; the builder is left empty.
    fn take(&mut self, fonts: &Fonts, base: Base) -> Line {
        let frags = std::mem::take(&mut self.frags);
        let width = std::mem::take(&mut self.width);
        let (size, face) = frags
            .iter()
            .fold((base.size, Face::Regular), |(size, face), frag| {
                if frag.attr.size > size {
                    (frag.attr.size, frag.attr.face)
                } else {
                    (size, face)
                }
            });
        let (height, baseline) = {
            let height = size * LINE;
            let content = fonts.ascent(face, size) + fonts.descent(face, size);
            (height, (height - content) / 2.0 + fonts.ascent(face, size))
        };
        Line {
            frags,
            width,
            height,
            baseline,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::model::{Span, Style};

    fn fonts() -> Fonts {
        Fonts::load().expect("the built-in fonts")
    }

    fn text_of(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.frags.iter().map(|frag| frag.text.as_str()).collect())
            .collect()
    }

    fn base() -> Base {
        Base {
            size: 10.0,
            bold: false,
            italic: false,
            color: TEXT,
        }
    }

    #[test]
    fn lines_break_at_spaces_and_never_exceed_the_width() {
        let fonts = fonts();
        let spans = vec![Span::plain(
            "Proses pemesanan barang dari pelanggan diterima oleh bagian penjualan lalu diperiksa.",
        )];
        let width = 120.0;
        let lines = wrap(&fonts, &spans, width, base());
        assert!(lines.len() > 2);
        for line in &lines {
            assert!(line.width <= width + 0.01, "{} > {width}", line.width);
        }
        let joined = text_of(&lines).join(" ");
        assert_eq!(
            joined,
            "Proses pemesanan barang dari pelanggan diterima oleh bagian penjualan lalu diperiksa."
        );
    }

    #[test]
    fn long_words_break_between_characters() {
        let fonts = fonts();
        let spans = vec![Span::plain(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        )];
        let lines = wrap(&fonts, &spans, 60.0, base());
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|line| line.width <= 60.0 + 0.01));
    }

    #[test]
    fn accented_text_has_glyphs_and_styles_change_the_face() {
        let fonts = fonts();
        assert_eq!(fonts.resolve(Face::Regular, 'é'), 'é');
        assert_eq!(fonts.resolve(Face::Regular, '\u{1F600}'), '?');
        let bold = Span {
            text: "tebal".to_string(),
            style: Style {
                bold: true,
                ..Style::default()
            },
        };
        let lines = wrap(&fonts, &[bold], 400.0, base());
        assert_eq!(lines[0].frags[0].attr.face, Face::Bold);
    }

    #[test]
    fn code_keeps_every_line_and_wraps_long_ones() {
        let fonts = fonts();
        let lines = wrap_code(&fonts, "a\n\nlong line of code here\n", 40.0, 9.0);
        assert!(lines.len() >= 4);
        assert!(lines.iter().all(|line| line.width <= 40.0 + 0.01));
    }
}
