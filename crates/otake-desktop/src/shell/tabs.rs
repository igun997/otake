//! The strip of tabs over the view. Shown only when more than one tab is
//! open.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, ClickEvent, Context};

use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui;

use super::Frame;

pub(super) fn render(frame: &mut Frame, cx: &mut Context<Frame>) -> impl IntoElement {
    let palette = cx.palette().clone();
    let workspace = frame.workspace.read(cx);
    let active = workspace.active_key().map(str::to_owned);
    let tabs: Vec<_> = workspace
        .tabs
        .iter()
        .map(|tab| (tab.key().to_owned(), tab.title()))
        .collect();

    div()
        .id("tabs")
        .h(px(36.))
        .flex_none()
        .flex()
        .items_end()
        .gap(px(2.))
        .pt(px(6.))
        .px_2()
        .overflow_x_scroll()
        .bg(palette.bg_sidebar)
        .children(tabs.into_iter().enumerate().map(|(index, (key, title))| {
            let is_active = active.as_deref() == Some(key.as_str());
            let group = format!("tab-{index}");
            let (hover, pressed) = (palette.bg_hover, palette.bg_active);
            let (open_key, close_key) = (key.clone(), key);
            div()
                .id(("tab", index))
                .group(group.clone())
                .h(theme::ROW_H)
                .min_w(px(120.))
                .max_w(px(200.))
                .flex_basis(px(200.))
                .flex()
                .items_center()
                .rounded_t(px(8.))
                .text_size(theme::TEXT_UI)
                .cursor_pointer()
                .map(|tab| {
                    if is_active {
                        tab.bg(palette.bg).text_color(palette.text)
                    } else {
                        tab.text_color(palette.text_muted)
                            .hover(move |style| style.bg(hover))
                    }
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.activate(&open_key, cx));
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pl(px(10.))
                        .pr(px(4.))
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .id(("tab-close", index))
                        .size(px(20.))
                        .mr(px(4.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(theme::RADIUS_SM)
                        .invisible()
                        .group_hover(group, |style| style.visible())
                        .hover(move |style| style.bg(pressed))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.workspace
                                .update(cx, |workspace, cx| workspace.close(&close_key, cx));
                        }))
                        .child(ui::icon(IconName::X, px(14.), palette.icon)),
                )
        }))
}
