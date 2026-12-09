//! The strip of tabs over the view. Shown only when more than one tab is
//! open. Measures and behaviour follow `TabBar.svelte` and
//! `stores/tabs.svelte.ts` of the web UI.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, point, px, ClickEvent, Context, MouseButton, MouseUpEvent, ScrollEvent, ScrollHandle,
    SharedString, Stateful, Window,
};

use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui;

use super::Frame;

/// What the strip keeps between frames: the scroll position, and the tab
/// it last brought into view, so that it scrolls to a tab only when the
/// active tab or the number of tabs changes.
#[derive(Default)]
struct Strip {
    scroll: ScrollHandle,
    shown: Option<(String, usize)>,
}

struct Row {
    key: String,
    title: SharedString,
    /// The path, or "Graph view" for the graph.
    tip: SharedString,
    dirty: bool,
    active: bool,
}

pub(super) fn render(
    frame: &mut Frame,
    window: &mut Window,
    cx: &mut Context<Frame>,
) -> impl IntoElement {
    let palette = cx.palette().clone();
    let workspace = frame.workspace.clone();
    let rows: Vec<Row> = {
        let app: &gpui_kit::App = cx;
        let state = workspace.read(app);
        let active = state.active_key();
        state
            .tabs
            .iter()
            .map(|tab| {
                let path = tab.path();
                Row {
                    key: tab.key().to_owned(),
                    title: tab.title(),
                    tip: path.map_or_else(|| "Graph view".into(), |path| path.to_owned().into()),
                    dirty: path.is_some_and(|path| state.docs.dirty(path, app)),
                    active: Some(tab.key()) == active,
                }
            })
            .collect()
    };

    // Keeps the active tab in view when it is picked or opened, and when
    // tabs are closed around it.
    let strip = window.use_keyed_state("tab-strip", cx, |_, _| Strip::default());
    let active_index = rows.iter().position(|row| row.active);
    let shown = (
        active_index
            .map(|index| rows[index].key.clone())
            .unwrap_or_default(),
        rows.len(),
    );
    let scroll = strip.update(cx, |strip, _| {
        if strip.shown.as_ref() != Some(&shown) {
            strip.shown = Some(shown);
            if let Some(index) = active_index {
                strip.scroll.scroll_to_item(index);
            }
        }
        strip.scroll.clone()
    });

    let hover = palette.bg_hover;
    let pressed = palette.bg_active;
    // The focus ring of the web UI, as the buttons draw it.
    let focus = palette.text;
    let tabs: Vec<Stateful<gpui_kit::Div>> = rows
        .into_iter()
        .map(|row| {
            let key = row.key;
            let group = format!("tab:{key}");
            let main_focus = ui::focus_handle_for(format!("tab-main:{key}").into(), window, cx);
            let close_focus = ui::focus_handle_for(format!("tab-close:{key}").into(), window, cx);
            // The close button shows while the tab is hovered or has the keyboard.
            let focused = main_focus.is_focused(window) || close_focus.is_focused(window);
            let (open_key, close_key, middle_key) = (key.clone(), key.clone(), key.clone());
            let active = row.active;

            let main = div()
                .id(SharedString::from(format!("tab-main:{key}")))
                .track_focus(&main_focus)
                .tab_stop(true)
                .focus_visible(|style| style.border_1().border_color(focus))
                .flex_1()
                .min_w_0()
                .h_full()
                .pl(px(10.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(row.tip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.workspace
                        .update(cx, |workspace, cx| workspace.activate(&open_key, cx));
                }))
                .child(div().min_w_0().truncate().child(row.title))
                .when(row.dirty, |main| {
                    main.child(
                        div()
                            .size(px(6.))
                            .flex_none()
                            .rounded_full()
                            .bg(palette.accent),
                    )
                });

            let close = div()
                .id(SharedString::from(format!("tab-close:{key}")))
                .track_focus(&close_focus)
                .tab_stop(true)
                .focus_visible(|style| style.border_1().border_color(focus))
                .size(px(20.))
                .mr(px(4.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::RADIUS_SM)
                .cursor_pointer()
                .when(!focused, |close| close.opacity(0.))
                .group_hover(group.clone(), |style| style.opacity(1.))
                .hover(move |style| style.bg(pressed))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.workspace
                        .update(cx, |workspace, cx| workspace.close(&close_key, cx));
                }))
                .child(ui::icon(IconName::X, px(12.), palette.icon));

            div()
                .id(SharedString::from(group.clone()))
                .group(group)
                .h(theme::ROW_H)
                // The open tab is told by a rule under it, as well as by its colour.
                .border_b_2()
                .border_color(if active {
                    palette.accent
                } else {
                    palette.accent.opacity(0.)
                })
                .min_w(px(120.))
                .max_w(px(200.))
                .flex_basis(px(200.))
                .flex()
                .items_center()
                .rounded_t(px(8.))
                .text_size(theme::TEXT_UI)
                .when(active, |tab| tab.text_color(palette.accent_text))
                .when(!active, |tab| {
                    tab.text_color(palette.text_muted)
                        .hover(move |style| style.bg(hover))
                })
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(move |this, _: &MouseUpEvent, _, cx| {
                        this.workspace
                            .update(cx, |workspace, cx| workspace.close(&middle_key, cx));
                    }),
                )
                .child(main)
                .child(close)
        })
        .collect();

    let wheel = scroll.clone();
    // The padding is on the frame and the tabs scroll inside it, so a tab that is scrolled
    // away is cut at the padding's inner edge and not drawn across it.
    div()
        .h(px(36.))
        .min_w_0()
        .flex_none()
        .flex()
        .px_2()
        .bg(palette.bg_sidebar)
        .child(
            div()
                .id("tabs")
                .h_full()
                .flex_1()
                .min_w_0()
                .flex()
                .items_end()
                .gap(px(2.))
                .pt(px(6.))
                .overflow_x_scroll()
                .track_scroll(&scroll)
                // A vertical turn of the wheel scrolls the strip sideways.
                .on_scroll(move |event: &ScrollEvent, window, _| {
                    let delta = event.delta.pixel_delta(window.line_height());
                    if delta.y.abs() <= delta.x.abs() {
                        return;
                    }
                    let offset = wheel.offset();
                    let x = (offset.x + delta.y).max(-wheel.max_offset().x).min(px(0.));
                    wheel.set_offset(point(x, offset.y));
                })
                .children(tabs),
        )
}
