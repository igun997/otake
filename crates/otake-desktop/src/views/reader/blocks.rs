//! Block layout as `web/src/styles/markdown.css` lays it out: paragraphs,
//! headings, lists, quotes, callouts, code, tables and rules, with the
//! margins CSS collapses between them.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, relative, AnyElement, Context, FontWeight, Pixels, TextStyleRefinement};

use crate::assets::IconName;
use crate::markdown::{Align, Block, Family, List, Table};
use crate::theme::{self, Palette};
use crate::ui;

use super::{Pass, Reader};

/// What a block says about its place in its container.
#[derive(Clone, Copy, Default)]
pub(super) struct Flow {
    /// Inside another block (a quote, an item, a callout): the first block
    /// keeps its top margin, which the page would drop.
    pub nested: bool,
    /// Inside a tight list item: paragraphs have no spacing of their own.
    pub tight: bool,
}

/// The margins of a block, in px.
#[derive(Clone, Copy)]
pub(super) struct Gap {
    pub top: f32,
    pub bottom: f32,
}

const NONE: Gap = Gap {
    top: 0.,
    bottom: 0.,
};

/// The narrowest a table cell gets, in px: a few words.
const CELL_MIN: f32 = 88.;

/// The size, line height and top margin of a heading. The stylesheet gives
/// the margins in em of the heading's own size, which is multiplied out here.
fn heading_metrics(level: u8) -> (f32, f32, f32) {
    match level {
        1 => (30., 39., 60.),
        2 => (24., 31.2, 33.6),
        3 => (20., 26., 20.),
        _ => (16., 20.8, 16.),
    }
}

/// Stacks blocks as CSS stacks block boxes: between two blocks the space is
/// the larger of their margins.
pub(super) fn stack(parts: Vec<(Gap, AnyElement)>, nested: bool) -> AnyElement {
    let mut column = div().flex().flex_col().w_full();
    let mut above: f32 = 0.;
    for (index, (gap, element)) in parts.into_iter().enumerate() {
        let space = match index {
            0 if nested => gap.top,
            0 => 0.,
            _ => above.max(gap.top),
        };
        if space > 0. {
            column = column.child(div().h(px(space)));
        }
        column = column.child(element);
        above = gap.bottom;
    }
    column.into_any_element()
}

/// The mono font of code, at the size the stylesheet gives it.
pub(super) fn mono_style(size: Pixels, line: Pixels) -> TextStyleRefinement {
    TextStyleRefinement {
        font_family: Some(theme::FONT_MONO.into()),
        font_size: Some(size.into()),
        line_height: Some(line.into()),
        white_space: Some(gpui_kit::WhiteSpace::Nowrap),
        ..Default::default()
    }
}

impl Reader {
    /// The blocks of a container, stacked.
    pub(super) fn blocks(
        &self,
        blocks: &[Block],
        pass: &mut Pass,
        cx: &mut Context<Self>,
        flow: Flow,
    ) -> AnyElement {
        let mut parts = Vec::with_capacity(blocks.len());
        for block in blocks {
            if let Some(part) = self.block(block, pass, cx, flow) {
                parts.push(part);
            }
        }
        stack(parts, flow.nested)
    }

    fn block(
        &self,
        block: &Block,
        pass: &mut Pass,
        cx: &mut Context<Self>,
        flow: Flow,
    ) -> Option<(Gap, AnyElement)> {
        Some(match block {
            Block::Paragraph(inlines) => {
                let pad = if flow.tight { 0. } else { 3. };
                let text = self.inlines(inlines, pass, cx);
                (NONE, div().py(px(pad)).child(text).into_any_element())
            }
            Block::Heading {
                level,
                text,
                index,
                hidden,
                ..
            } => {
                if *hidden {
                    return None;
                }
                let (size, line, top) = heading_metrics(*level);
                let mut heading = div()
                    .relative()
                    .w_full()
                    .text_size(px(size))
                    .line_height(px(line))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pass.palette.text);
                // Only the note's own headings are in the outline; a note
                // embedded in it has headings of its own numbering.
                if pass.depth == 0 {
                    let layout = self.layout.clone();
                    let index = *index;
                    heading = heading.child(
                        gpui_kit::canvas(
                            move |bounds, _, _| {
                                layout.borrow_mut().headings.insert(index, bounds.origin.y);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    );
                }
                let text = self.inlines(text, pass, cx);
                (
                    Gap { top, bottom: 4. },
                    heading.child(text).into_any_element(),
                )
            }
            Block::List(list) => (NONE, self.list(list, pass, cx)),
            Block::Quote(body) => {
                let inner = self.blocks(
                    body,
                    pass,
                    cx,
                    Flow {
                        nested: true,
                        tight: false,
                    },
                );
                let quote = div()
                    .pl(px(14.))
                    .py(px(3.))
                    .border_l(px(3.))
                    .border_color(pass.palette.text)
                    .child(inner);
                (NONE, quote.into_any_element())
            }
            Block::Callout {
                family,
                title,
                body,
            } => (
                Gap {
                    top: 8.,
                    bottom: 8.,
                },
                self.callout(*family, title, body, pass, cx),
            ),
            Block::Code(code) => (
                Gap {
                    top: 8.,
                    bottom: 8.,
                },
                self.code(code, pass),
            ),
            Block::Diagram(source) => (
                Gap {
                    top: 8.,
                    bottom: 16.,
                },
                self.diagram(source, pass, cx),
            ),
            Block::Table(table) => (
                Gap {
                    top: 8.,
                    bottom: 8.,
                },
                self.table(table, pass, cx),
            ),
            Block::Rule => (
                Gap {
                    top: 16.,
                    bottom: 16.,
                },
                div()
                    .h(px(1.))
                    .w_full()
                    .bg(pass.palette.border_strong)
                    .into_any_element(),
            ),
        })
    }

    /// A list: each item is a gutter holding its marker, then its content.
    fn list(&self, list: &List, pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        let mut items = div().flex().flex_col().py(px(3.));
        for (number, item) in list.items.iter().enumerate() {
            let outer_done = pass.done;
            pass.done = outer_done || item.checked == Some(true);
            let marker = match item.checked {
                Some(checked) => div()
                    .w(px(24.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .pr(px(8.))
                            .child(self.checkbox(checked, &pass.palette)),
                    )
                    .into_any_element(),
                None if list.ordered => {
                    let label = format!("{}.", u64::from(list.start) + number as u64);
                    div()
                        .w(px(24.))
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .justify_end()
                        .pr(px(6.))
                        .text_color(pass.palette.text)
                        .child(label)
                        .into_any_element()
                }
                None => div()
                    .w(px(24.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .pl(px(12.))
                    .child(div().size(px(5.)).rounded_full().bg(pass.palette.text))
                    .into_any_element(),
            };
            let content = self.blocks(
                &item.blocks,
                pass,
                cx,
                Flow {
                    nested: true,
                    tight: list.tight,
                },
            );
            pass.done = outer_done;
            items = items.child(
                div()
                    .flex()
                    .items_start()
                    .py(px(1.))
                    .child(marker)
                    .child(div().flex_1().min_w_0().child(content)),
            );
        }
        items.into_any_element()
    }

    /// A task box as `.task-checkbox`: 16 px, a hairline, the accent when checked.
    pub(super) fn checkbox(&self, checked: bool, palette: &Palette) -> AnyElement {
        let mut box_el = div()
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(if checked {
                palette.accent
            } else {
                palette.border_strong
            })
            .bg(if checked { palette.accent } else { palette.bg });
        if checked {
            box_el = box_el.child(
                div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(ui::icon(IconName::Check, px(12.), palette.accent_contrast)),
            );
        }
        box_el.into_any_element()
    }

    fn callout(
        &self,
        family: Family,
        title: &str,
        body: &[Block],
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = pass.palette.clone();
        let (accent, icon) = match family {
            Family::Info => (palette.text, IconName::Info),
            Family::Tip => (palette.ok, IconName::Lightbulb),
            Family::Warning => (palette.warn, IconName::TriangleAlert),
            Family::Danger => (palette.danger, IconName::OctagonAlert),
            Family::Neutral => (palette.text_muted, IconName::Quote),
        };
        let heading = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .mb(px(4.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(ui::icon(icon, px(16.), accent))
            .child(self.plain(title, pass));
        let inner = self.blocks(
            body,
            pass,
            cx,
            Flow {
                nested: true,
                tight: false,
            },
        );
        div()
            .w_full()
            .p(px(16.))
            .rounded(theme::RADIUS)
            .bg(palette.bg_callout)
            .child(heading)
            .child(inner)
            .into_any_element()
    }

    /// A fenced code block: mono, unwrapped, scrolling sideways.
    fn code(&self, code: &str, pass: &mut Pass) -> AnyElement {
        let id = pass.next_id();
        let text = self.run(code, mono_style(px(13.6), px(24.)), pass);
        div()
            .id(id)
            .w_full()
            .p(px(24.))
            .rounded(theme::RADIUS)
            .bg(pass.palette.bg_code)
            .overflow_x_scroll()
            .child(text)
            .into_any_element()
    }

    /// A table: a shaded header row, cells with hairlines, scrolling sideways
    /// when the columns would be narrower than a few words.
    fn table(&self, table: &Table, pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        let palette = pass.palette.clone();
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        let shares = column_shares(table, columns);
        let mut grid = div()
            .flex()
            .flex_col()
            .min_w(px(CELL_MIN * columns as f32))
            .w_full()
            .border_l_1()
            .border_t_1()
            .border_color(palette.border_table);
        for (row_index, row) in table.rows.iter().enumerate() {
            let mut line = div().flex().flex_row();
            for (column, share) in shares.iter().enumerate() {
                let cell = row.get(column).map_or(&[][..], Vec::as_slice);
                let align = table.align.get(column).copied().unwrap_or(Align::None);
                let mut cell_el = div()
                    .w(relative(*share))
                    .min_w(px(CELL_MIN))
                    .px(px(9.))
                    .py(px(7.))
                    .border_r_1()
                    .border_b_1()
                    .border_color(palette.border_table)
                    .text_size(theme::TEXT_UI)
                    .line_height(px(21.));
                if row_index == 0 {
                    cell_el = cell_el
                        .bg(palette.bg_table_head)
                        .font_weight(FontWeight::MEDIUM);
                }
                cell_el = match align {
                    Align::Center => cell_el.text_center(),
                    Align::Right => cell_el.text_right(),
                    Align::Left | Align::None => cell_el,
                };
                line = line.child(cell_el.child(self.inlines(cell, pass, cx)));
            }
            grid = grid.child(line);
        }
        let id = pass.next_id();
        div()
            .id(id)
            .w_full()
            .overflow_x_scroll()
            .child(grid)
            .into_any_element()
    }
}

/// The share of the row each column takes: its longest text, as a browser's
/// automatic table layout sizes columns, and at least a few characters.
fn column_shares(table: &Table, columns: usize) -> Vec<f32> {
    let weights: Vec<f32> = (0..columns)
        .map(|column| {
            let longest = table
                .rows
                .iter()
                .filter_map(|row| row.get(column))
                .map(|cell| crate::markdown::plain_text(cell).chars().count())
                .max()
                .unwrap_or(0);
            longest.max(3) as f32
        })
        .collect();
    let total: f32 = weights.iter().sum();
    weights.into_iter().map(|weight| weight / total).collect()
}
