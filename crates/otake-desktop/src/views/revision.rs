//! A saved state of a note, as the web's `RevisionBar.svelte` and
//! `LineDiff.svelte` show it: the bar over the version with its actions, and
//! the lines of the version that differ from the note.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, relative, App, Div, FontWeight, SharedString, WeakEntity};

use crate::assets::IconName;
use crate::diff::{Change, Line};
use crate::theme::{self, ActivePalette as _};
use crate::times::{format_time, now_ms, relative_time};
use crate::ui::Button;
use crate::views::note::NoteView;
use crate::workspace::Viewing;

/// The bar over a saved state: who made it and when, and what to do with it.
/// `showing_changes` marks the "Show changes" button as pressed; `restoring`
/// shows the restore in progress.
pub fn bar(
    viewing: &Viewing,
    showing_changes: bool,
    restoring: bool,
    note: &WeakEntity<NoteView>,
    cx: &App,
) -> Div {
    let palette = cx.palette().clone();
    let who: SharedString = viewing
        .revision
        .by
        .as_ref()
        .map_or("Outside Otake", |by| by.name.as_str())
        .to_owned()
        .into();
    let when = viewing.revision.time;

    let made = div()
        .flex()
        .flex_wrap()
        .items_center()
        .min_w_0()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(who))
        .child(div().mr(px(4.)).child(","))
        .child(
            div()
                .id("revision-when")
                .text_color(palette.text_muted)
                .tooltip(move |window, cx| Tooltip::new(format_time(when)).build(window, cx))
                .child(relative_time(when, now_ms())),
        );

    let changes_note = note.clone();
    let changes = div()
        .rounded(theme::RADIUS)
        .when(showing_changes, |wrap| wrap.bg(palette.bg_active))
        .child(
            Button::new("revision-changes")
                .small()
                .ghost()
                .icon(IconName::FileDiff)
                .label("Show changes")
                .on_click(move |_, cx| {
                    changes_note
                        .update(cx, |note, cx| note.toggle_changes(cx))
                        .ok();
                }),
        );

    let restore_note = note.clone();
    let restore = Button::new("revision-restore")
        .small()
        .primary()
        .icon(IconName::RotateCcw)
        .label("Restore this version")
        .busy(restoring)
        .disabled(restoring)
        .on_click(move |window, cx| {
            restore_note
                .update(cx, |note, cx| note.restore(window, cx))
                .ok();
        });

    let back_note = note.clone();
    let back = Button::new("revision-back")
        .small()
        .ghost()
        .icon(IconName::ArrowLeft)
        .label("Back to the note")
        .on_click(move |_, cx| {
            back_note
                .update(cx, |note, cx| note.close_revision(cx))
                .ok();
        });

    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(8.))
        .flex_none()
        .border_b_1()
        .border_color(palette.border)
        .bg(palette.bg_sidebar)
        .text_size(theme::TEXT_UI)
        .child(div().flex_1().min_w(px(200.)).min_w_0().child(made))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(changes)
                .child(restore)
                .child(back),
        )
}

/// The lines that differ, with the legend of its marks: a line only in the
/// version is removed, a line only in the note is added.
pub fn changes(lines: &[Line], cx: &App) -> Div {
    let palette = cx.palette().clone();
    let mark = |glyph: &'static str, ink: gpui_kit::Hsla, soft: gpui_kit::Hsla| {
        div()
            .flex()
            .flex_none()
            .justify_center()
            .items_center()
            .w(px(18.))
            .h(px(18.))
            .rounded(theme::RADIUS_SM)
            .font_family(theme::FONT_MONO)
            .bg(soft)
            .text_color(ink)
            .child(glyph)
    };
    let legend = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(10.))
        .mb(px(16.))
        .text_size(px(13.))
        .text_color(palette.text_muted)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(mark("−", palette.danger, palette.danger_soft))
                .child("Only in this version"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(mark("+", palette.ok, palette.ok_soft))
                .child("Only in the current note"),
        );

    let rows = lines.iter().map(|line| {
        let (background, sign) = match line.change {
            Change::Same => (None, ""),
            Change::Added => (Some(palette.ok_soft), "+"),
            Change::Removed => (Some(palette.danger_soft), "−"),
        };
        let text: SharedString = if line.text.is_empty() {
            " ".into()
        } else {
            line.text.to_owned().into()
        };
        div()
            .flex()
            .gap(px(8.))
            .min_w_0()
            .px(px(6.))
            .rounded(theme::RADIUS_SM)
            .when_some(background, |row, color| row.bg(color))
            .child(
                div()
                    .flex_none()
                    .w(px(8.))
                    .text_color(palette.text_muted)
                    .child(sign),
            )
            .child(div().min_w_0().child(text))
    });

    div().flex().flex_col().child(legend).child(
        div()
            .flex()
            .flex_col()
            .font_family(theme::FONT_MONO)
            .text_size(px(13.))
            .line_height(relative(1.6))
            .children(rows),
    )
}
