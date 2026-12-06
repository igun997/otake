//! The small parts every view is built from, drawn the way Notion draws
//! them: quiet rows that darken on hover, hairlines, small gray icons.
//! Views compose these instead of styling their own.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{div, svg, App, Div, FontWeight, Hsla, Pixels, SharedString, Stateful, Svg};

use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};

/// An icon in `color`, `size` pixels square.
pub fn icon(name: IconName, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(name.path())
        .size(size)
        .flex_shrink_0()
        .text_color(color)
}

/// The icon of a navigation row or a menu row: 16 px, gray.
pub fn row_icon(name: IconName, cx: &App) -> Svg {
    icon(name, gpui_kit::px(16.), cx.palette().icon)
}

/// A row of the sidebar: an icon, a label, 30 px high, a hover background
/// inset from the sidebar's edges. Add `.on_click(..)` and trailing children.
pub fn nav_row(
    id: impl Into<gpui_kit::ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let palette = cx.palette();
    let hover = palette.bg_hover;
    let pressed = palette.bg_active;
    div()
        .id(id)
        .h(theme::ROW_H)
        .mx_2()
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text_sidebar)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(
            div()
                .w(gpui_kit::px(22.))
                .flex()
                .justify_center()
                .child(row_icon(icon, cx)),
        )
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
}

/// The label over a group of rows: 12 px, faint.
pub fn section_label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .h(theme::ROW_H)
        .mx_2()
        .pl(gpui_kit::px(10.))
        .flex()
        .items_center()
        .text_size(theme::TEXT_SMALL)
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.palette().text_faint)
        .child(text.into())
}

/// A square button that shows only an icon, with its name as a tooltip.
/// `size` is the side of the button; the icon is 16 px (18 in the top bar).
pub fn icon_button(
    id: impl Into<gpui_kit::ElementId>,
    icon_name: IconName,
    name: impl Into<SharedString>,
    size: Pixels,
    cx: &App,
) -> Stateful<Div> {
    let palette = cx.palette();
    let hover = palette.bg_hover;
    let pressed = palette.bg_active;
    let name: SharedString = name.into();
    let glyph = if size >= gpui_kit::px(28.) {
        gpui_kit::px(18.)
    } else {
        gpui_kit::px(16.)
    };
    div()
        .id(id)
        .size(size)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
        .child(icon(icon_name, glyph, palette.icon))
}

/// A one pixel line across.
pub fn hairline(cx: &App) -> Div {
    div().h(gpui_kit::px(1.)).w_full().bg(cx.palette().border)
}

/// A chip: a tag, a count, a state. 20 px high.
pub fn chip(text: impl Into<SharedString>, cx: &App) -> Div {
    let palette = cx.palette();
    div()
        .h(gpui_kit::px(20.))
        .px(gpui_kit::px(6.))
        .flex()
        .items_center()
        .rounded(theme::RADIUS_SM)
        .bg(palette.bg_tag)
        .text_size(theme::TEXT_UI)
        .text_color(palette.text)
        .child(text.into())
}

/// The icon that stands for a kind of file.
pub fn kind_icon(kind: crate::api::Kind, open: bool) -> IconName {
    use crate::api::Kind;
    match kind {
        Kind::Folder if open => IconName::FolderOpen,
        Kind::Folder => IconName::Folder,
        Kind::Note => IconName::FileText,
        Kind::Image => IconName::Image,
        Kind::Audio => IconName::AudioLines,
        Kind::Video => IconName::Film,
        Kind::Pdf | Kind::Other => IconName::File,
    }
}
