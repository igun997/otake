//! Layout of forms and settings: a field with its label, a setting row, a
//! section title, hairline rows, key and value pairs and code blocks. From
//! `web/src/styles/forms.css`.

use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{div, px, AnyElement, App, Div, SharedString};

use crate::theme::{self, ActivePalette as _};

/// A label over its control: 12 px medium muted, then the control.
pub fn field(label: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .min_w_0()
        .child(
            div()
                .text_size(theme::TEXT_SMALL)
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.palette().text_muted)
                .child(label.into()),
        )
        .child(control)
}

/// The line under a field that says what to type: 12 px muted.
pub fn field_hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .min_w_0()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .text_color(cx.palette().text_muted)
        .child(text.into())
}

/// The line under a field that says what is wrong with it: 12 px, danger.
pub fn field_error(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .min_w_0()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .text_color(cx.palette().danger)
        .child(text.into())
}

/// A setting: its name and a line of what it does on the left, the control
/// on the right. The control moves under the text when the row is narrow.
/// Without a description the name is the only line, as on the web.
pub fn setting(
    label: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let description: SharedString = description.into();
    let line = (!description.is_empty()).then(|| description_line(description, cx));
    setting_frame(label, line, control, cx)
}

/// [`setting`] whose description is an element: a colored line, a note with
/// emphasis, a button under the text. The element is drawn in the description's
/// style (12 px, muted) unless it sets its own.
pub fn setting_with(
    label: impl Into<SharedString>,
    description: impl IntoElement,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    setting_frame(label, Some(description_line(description, cx)), control, cx)
}

/// The description under the name of a setting: 12 px, muted, 18 px lines.
fn description_line(description: impl IntoElement, cx: &App) -> Div {
    div()
        .min_w_0()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .text_color(cx.palette().text_muted)
        .child(description)
}

/// The text and the control of a setting. The columns are 24 px apart and the
/// lines of a wrapped row 8 px apart, as the web's `.setting`.
fn setting_frame(
    label: impl Into<SharedString>,
    description: Option<Div>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let p = cx.palette();
    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(200.))
        .gap(px(2.))
        .min_w_0()
        .child(
            div()
                .text_size(theme::TEXT_UI)
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .child(label.into()),
        );
    if let Some(description) = description {
        text = text.child(description);
    }
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(24.))
        .gap_y(px(8.))
        .min_w_0()
        .py(px(10.))
        .child(text)
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .min_w_0()
                .max_w_full()
                .ml_auto()
                .w(px(260.))
                .child(control),
        )
}

/// The title of a section of a settings page: 16 px medium, over a hairline.
pub fn section_title(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .pb(px(8.))
        .border_b_1()
        .border_color(cx.palette().border)
        .text_size(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

/// A list of rows over a hairline, with a hairline under each row.
pub fn rows(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .border_t_1()
        .border_color(cx.palette().border)
}

/// One row of [`rows`]: its children side by side, 10 px padding, with a
/// hairline under it.
pub fn row(cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_w_0()
        .py(px(10.))
        .border_b_1()
        .border_color(cx.palette().border)
}

/// Pairs of a name and a value, the name muted and the value wrapping
/// within its column.
pub fn key_values(items: &[(&str, SharedString)], cx: &App) -> Div {
    let muted = cx.palette().text_muted;
    // Both tracks are max-content: the names column is as wide as the longest name,
    // as the web's `max-content` column is.
    div()
        .grid()
        .grid_cols_max_content(2)
        .gap_x(px(24.))
        .gap_y(px(8.))
        .min_w_0()
        .text_size(theme::TEXT_UI)
        .children(items.iter().flat_map(|(name, value)| {
            [
                div()
                    .text_color(muted)
                    .child(name.to_string())
                    .into_any_element(),
                div().min_w_0().child(value.clone()).into_any_element(),
            ]
        }))
}

/// A block of code in a mono font on a tinted background, with an optional
/// label and action (a copy button) on its top line.
pub fn code_block(
    label: Option<SharedString>,
    action: Option<AnyElement>,
    text: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let p = cx.palette();
    div()
        .min_w_0()
        .rounded(theme::RADIUS)
        .bg(p.bg_code)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .pt(px(6.))
                .pr(px(6.))
                .pl(px(24.))
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_muted)
                        .when_some(label, |d, label| d.child(label)),
                )
                .when_some(action, |d, action| d.child(action)),
        )
        .child(
            div()
                .px(px(24.))
                .pt(px(4.))
                .pb(px(24.))
                .font_family(theme::FONT_MONO)
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(p.text)
                .child(text.into()),
        )
}
