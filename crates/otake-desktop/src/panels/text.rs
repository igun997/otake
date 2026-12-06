//! The generated text of a media file (its summary, its description, what
//! follows its transcript), drawn the way the web panel draws it: 15 px
//! text, headings at 1.05 times that, and the same blocks as a note.
//! Inline styling is flattened to plain words; the blocks keep their order.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, relative, Div, FontWeight, Pixels};

use crate::markdown::{plain_text, Block, Item, List, Table};
use crate::theme::{self, Palette};

const BODY: Pixels = px(15.);
const HEADING: Pixels = px(15.75);

/// The blocks, one under the other.
pub fn blocks(blocks: &[Block], palette: &Palette) -> Div {
    let mut column = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .text_size(BODY)
        .line_height(relative(1.5))
        .text_color(palette.text);
    for block in blocks {
        column = column.child(block_view(block, palette));
    }
    column
}

fn block_view(block: &Block, palette: &Palette) -> Div {
    match block {
        Block::Paragraph(inlines) => div().child(plain_text(inlines)),
        Block::Heading { text, .. } => div()
            .mt(px(8.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(HEADING)
            .child(plain_text(text)),
        Block::List(list) => list_view(list, palette),
        Block::Quote(inner) => div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pl(px(12.))
            .border_l_2()
            .border_color(palette.border_strong)
            .text_color(palette.text_muted)
            .children(inner.iter().map(|block| block_view(block, palette))),
        Block::Callout { title, body, .. } => div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .rounded(theme::RADIUS)
            .bg(palette.bg_callout)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title.clone()))
            .children(body.iter().map(|block| block_view(block, palette))),
        Block::Code(source) | Block::Diagram(source) => div()
            .p(px(12.))
            .rounded(theme::RADIUS)
            .bg(palette.bg_code)
            .font_family(theme::FONT_MONO)
            .text_size(px(13.))
            .child(source.clone()),
        Block::Table(table) => table_view(table, palette),
        Block::Rule => div().h(px(1.)).w_full().bg(palette.border),
    }
}

fn list_view(list: &List, palette: &Palette) -> Div {
    let mut column = div().flex().flex_col().gap(px(4.));
    for (index, item) in list.items.iter().enumerate() {
        column = column.child(item_view(list, index, item, palette));
    }
    column
}

fn item_view(list: &List, index: usize, item: &Item, palette: &Palette) -> Div {
    let marker = if list.ordered {
        format!("{}.", list.start + index as u32)
    } else {
        "•".to_owned()
    };
    div()
        .flex()
        .gap(px(8.))
        .child(
            div()
                .w(px(20.))
                .flex_none()
                .text_color(palette.text_muted)
                .child(marker),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(item.blocks.iter().map(|block| block_view(block, palette))),
        )
}

fn table_view(table: &Table, palette: &Palette) -> Div {
    let mut column = div()
        .flex()
        .flex_col()
        .border_1()
        .border_color(palette.border_table);
    for row in &table.rows {
        let mut line = div()
            .flex()
            .border_b_1()
            .border_color(palette.border_table)
            .text_size(px(14.));
        for cell in row {
            line = line.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.))
                    .py(px(4.))
                    .child(plain_text(cell)),
            );
        }
        column = column.child(line);
    }
    column
}
