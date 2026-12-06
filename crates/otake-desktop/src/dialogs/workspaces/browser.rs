//! The folder browser: the machine's folders, read through the API, to pick
//! one. From `web/src/lib/dialogs/FolderBrowser.svelte`. It is a dialog of its
//! own, and it hands the folder picked to `on_done` once, then closes.

use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{div, px, App, AsyncApp, Context, Render, SharedString, WeakEntity, Window};

use super::names::{crumbs_of, Crumb};
use super::{act, busy_hint, choice};
use crate::api::FsListing;
use crate::app::OtakeContext as _;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{self, chip, dialog_actions, notice, Button, Modal, ModalSize, Tone};

/// What the browser does with the folder picked: `None` when it was cancelled.
type Done = Box<dyn FnOnce(Option<String>, &mut Window, &mut App)>;

/// Opens the folder browser as the dialog of the window. It starts in
/// `start`, or in the home folder when that is `None`. `on_done` gets the
/// folder the user picked, or `None` when the browser was cancelled. Escape and
/// a click outside close the browser without calling `on_done`.
pub fn browse_folder(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    select_label: impl Into<SharedString>,
    start: Option<String>,
    on_done: impl FnOnce(Option<String>, &mut Window, &mut App) + 'static,
) {
    let done: Done = Box::new(on_done);
    let select_label = select_label.into();
    let body = cx.new(|cx| Browser::new(select_label, start, done, cx));
    ui::open_modal(
        window,
        cx,
        Modal::new(title).size(ModalSize::Medium).body(body),
    );
}

struct Browser {
    select_label: SharedString,
    listing: Option<FsListing>,
    error: Option<SharedString>,
    loading: bool,
    /// Counts the folders asked for: an answer to an older question is dropped.
    seq: u64,
    on_done: Option<Done>,
}

impl Browser {
    fn new(
        select_label: SharedString,
        start: Option<String>,
        on_done: Done,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut browser = Self {
            select_label,
            listing: None,
            error: None,
            loading: false,
            seq: 0,
            on_done: Some(on_done),
        };
        browser.go(start, cx);
        browser
    }

    /// Reads the folder `path` (the home folder when `None`) from the API.
    fn go(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.seq += 1;
        let seq = self.seq;
        self.loading = true;
        self.error = None;
        let call = cx.api().fs(path.as_deref());
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.seq != seq {
                    return;
                }
                this.loading = false;
                match answer {
                    Ok(listing) => this.listing = Some(listing),
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Closes the browser and passes the answer on. Only the first answer counts.
    fn finish(&mut self, picked: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(done) = self.on_done.take() else {
            return;
        };
        ui::close_modal(window, cx);
        done(picked, window, cx);
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let weak = cx.weak_entity();
        let parent = self.listing.as_ref().and_then(|l| l.parent.clone());
        let can_go_up = parent.is_some() && !self.loading;

        let up = ui::icon_button(
            "browser-up",
            IconName::ArrowUp,
            "Up one folder",
            px(28.),
            cx,
        );
        let up = match parent {
            Some(parent) if can_go_up => {
                let by = act(weak.clone(), move |this, _, cx| {
                    this.go(Some(parent.clone()), cx)
                });
                up.on_click(move |_, window, cx| by(window, cx))
            }
            _ => up.opacity(0.5),
        };

        let mut nav = div().flex().flex_1().flex_wrap().items_center().min_w_0();
        let crumbs: Vec<Crumb> = self
            .listing
            .as_ref()
            .map(|l| crumbs_of(&l.path))
            .unwrap_or_default();
        for (i, crumb) in crumbs.iter().enumerate() {
            if i > 0 && crumb.name != "/" && crumbs[i - 1].name != "/" {
                nav = nav.child(
                    div()
                        .text_size(theme::TEXT_UI)
                        .text_color(p.text_faint)
                        .child("/"),
                );
            }
            let current = i == crumbs.len() - 1;
            let target = crumb.path.clone();
            let by = act(weak.clone(), move |this, _, cx| {
                this.go(Some(target.clone()), cx)
            });
            let color = if current { p.text } else { p.text_muted };
            nav = nav.child(
                choice(("crumb", i), Some(by), window, cx)
                    .px(px(6.))
                    .py(px(2.))
                    .text_color(color)
                    .when(current, |item| item.font_weight(FontWeight::MEDIUM))
                    .child(crumb.name.clone()),
            );
        }

        let mut content = div().flex().flex_col().min_h_0().flex_1();
        if let Some(error) = self.error.clone() {
            content = content.child(notice(
                error,
                Tone::Danger,
                Some(IconName::TriangleAlert),
                cx,
            ));
        } else if self.loading && self.listing.is_none() {
            content = content.child(busy_hint("Loading…", cx));
        } else if let Some(listing) = &self.listing {
            if listing.dirs.is_empty() {
                content = content.child(ui::field_hint("No folders here.", cx));
            } else {
                let mut dirs = div()
                    .id("browser-dirs")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .max_h(px(340.))
                    .overflow_y_scroll()
                    .border_t_1()
                    .border_b_1()
                    .border_color(p.border);
                for (i, dir) in listing.dirs.iter().enumerate() {
                    let target = dir.path.clone();
                    let by = act(weak.clone(), move |this, _, cx| {
                        this.go(Some(target.clone()), cx)
                    });
                    let mut row = choice(("dir", i), Some(by), window, cx)
                        .w_full()
                        .h(px(30.))
                        .flex_none()
                        .child(ui::row_icon(IconName::Folder, cx))
                        .child(div().flex_1().min_w_0().truncate().child(dir.name.clone()));
                    if dir.is_workspace {
                        row = row.child(chip("Workspace", Tone::Accent, cx));
                    }
                    dirs = dirs.child(row);
                }
                content = content.child(dirs);
            }
        }

        let current = self
            .listing
            .as_ref()
            .map(|l| l.path.clone())
            .unwrap_or_default();
        let cancel = act(weak.clone(), |this, window, cx| {
            this.finish(None, window, cx)
        });
        let select = act(weak, |this, window, cx| {
            if let Some(path) = this.listing.as_ref().map(|l| l.path.clone()) {
                this.finish(Some(path), window, cx);
            }
        });
        let select_button = Button::new("browser-select")
            .label(self.select_label.clone())
            .primary()
            .disabled(self.listing.is_none())
            .on_click(move |window, cx| select(window, cx));
        let cancel_button = Button::new("browser-cancel")
            .label("Cancel")
            .on_click(move |window, cx| cancel(window, cx));

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .min_h(px(340.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .child(up)
                    .child(nav),
            )
            .child(content)
            .child(
                div()
                    .mt_auto()
                    .pt(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(p.text_muted)
                            .child(current),
                    )
                    .child(dialog_actions().child(cancel_button).child(select_button)),
            )
    }
}
