//! The bar over a view: where the file is, what state it is in, what can
//! be done with it. Every view draws its own with [`Header`]. Measures
//! follow `ViewHeader.svelte` of the web UI.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, AnyElement, App, SharedString, Window};

use crate::actions::{ToggleDetails, ToggleSidebar};
use crate::app::Otake;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui;

#[derive(IntoElement)]
pub struct Header {
    crumbs: Vec<SharedString>,
    status: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl Header {
    /// A header that shows where `path` is: its folders, then its name as
    /// `title` (a note's name without `.md`).
    pub fn for_path(path: &str, title: impl Into<SharedString>) -> Header {
        let mut crumbs: Vec<SharedString> = crate::paths::dirname(path)
            .split('/')
            .filter(|part| !part.is_empty())
            .map(|part| part.to_owned().into())
            .collect();
        crumbs.push(title.into());
        Header {
            crumbs,
            status: None,
            actions: Vec::new(),
        }
    }

    /// A header with a name alone.
    pub fn titled(title: impl Into<SharedString>) -> Header {
        Header {
            crumbs: vec![title.into()],
            status: None,
            actions: Vec::new(),
        }
    }

    /// Quiet text before the buttons: counts, "Saved".
    pub fn status(mut self, text: impl Into<SharedString>) -> Header {
        self.status = Some(text.into());
        self
    }

    /// A control at the right, before the details button.
    pub fn action(mut self, control: impl IntoElement) -> Header {
        self.actions.push(control.into_any_element());
        self
    }
}

impl RenderOnce for Header {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = cx.palette().clone();
        let prefs = &cx.global::<Otake>().prefs;
        let (sidebar_open, details_open) = (prefs.sidebar_open, prefs.right_open);
        let last = self.crumbs.len().saturating_sub(1);

        let mut trail = div().flex_1().min_w_0().flex().items_center().gap(px(2.));
        for (index, crumb) in self.crumbs.into_iter().enumerate() {
            if index > 0 {
                trail = trail.child(div().flex_none().text_color(palette.text_faint).child("/"));
            }
            trail = trail.child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(theme::RADIUS_SM)
                    .truncate()
                    .text_color(if index == last {
                        palette.text
                    } else {
                        palette.text_muted
                    })
                    .child(crumb),
            );
        }

        div()
            .h(theme::TOPBAR_H)
            .flex_none()
            .pl(px(12.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(theme::TEXT_UI)
            .when(!sidebar_open, |bar| {
                bar.child(
                    ui::icon_button(
                        "show-sidebar",
                        IconName::PanelLeft,
                        "Show sidebar",
                        px(28.),
                        cx,
                    )
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx)),
                )
            })
            .child(trail)
            .when_some(self.status, |bar, status| {
                bar.child(
                    div()
                        .flex_none()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.text_muted)
                        .child(status),
                )
            })
            .children(self.actions)
            .child(
                ui::icon_button(
                    "toggle-details",
                    IconName::PanelRight,
                    if details_open {
                        "Hide details"
                    } else {
                        "Show details"
                    },
                    px(28.),
                    cx,
                )
                .when(details_open, |button| button.bg(palette.bg_active))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleDetails), cx)),
            )
    }
}
