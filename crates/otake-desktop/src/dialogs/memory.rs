//! What the agent remembers: the facts it keeps about the workspace, the notes
//! each one rests on, and a way to forget one. Opened from the agent's room.

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, AsyncApp, ClickEvent, Context, Div, Entity, FontWeight, SharedString,
    Subscription, WeakEntity, Window,
};

use super::search::{open_file, Latest};
use crate::api::{ApiError, Memory};
use crate::paths;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{self, Button, Modal, ModalSize, Tone};
use crate::workspace::{Changed, Workspace};

/// Shows the agent's memories of the workspace in a dialog.
pub fn open(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let body = cx.new(|cx| MemoryView::new(workspace.clone(), cx));
    ui::open_modal(
        window,
        cx,
        Modal::new("What the agent remembers")
            .size(ModalSize::Medium)
            .top()
            .body(body),
    );
}

struct MemoryView {
    workspace: Entity<Workspace>,
    /// `None` until the memories come in.
    memories: Option<Vec<Memory>>,
    error: Option<SharedString>,
    loads: Latest,
    _following: Subscription,
}

impl MemoryView {
    fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let following = cx.subscribe(&workspace, |this: &mut Self, _, change: &Changed, cx| {
            if matches!(change, Changed::Agent { .. }) {
                this.load(cx);
            }
        });
        let mut view = MemoryView {
            workspace,
            memories: None,
            error: None,
            loads: Latest::default(),
            _following: following,
        };
        view.load(cx);
        view
    }

    /// Reads the memories again: the agent adds and forgets them while it works.
    fn load(&mut self, cx: &mut Context<Self>) {
        let id = self.loads.next();
        let workspace = self.workspace.read(cx);
        let call = workspace.api().memories(workspace.id());
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| this.loaded(id, answer, cx)).ok();
        })
        .detach();
    }

    fn loaded(&mut self, id: u64, answer: Result<Vec<Memory>, ApiError>, cx: &mut Context<Self>) {
        if !self.loads.is(id) {
            return;
        }
        match answer {
            Ok(memories) => {
                self.memories = Some(memories);
                self.error = None;
            }
            Err(error) => self.error = Some(error.message.into()),
        }
        cx.notify();
    }

    /// Forgets one memory, then reads the list again.
    fn forget(&mut self, memory: String, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let call = workspace.api().forget_memory(workspace.id(), &memory);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| match answer {
                Ok(()) => this.load(cx),
                Err(error) => {
                    this.error = Some(error.message.into());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

impl Render for MemoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let mut body = div().flex().flex_col().gap(px(12.));
        if let Some(error) = &self.error {
            body = body.child(ui::notice(error.clone(), Tone::Danger, None, cx));
        }
        let Some(memories) = &self.memories else {
            return body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(p.text_muted)
                    .child(ui::spinner(px(12.), p.accent))
                    .child("Loading…"),
            );
        };
        if memories.is_empty() {
            return body.child(
                div()
                    .text_size(theme::TEXT_UI)
                    .text_color(p.text_muted)
                    .child("Nothing yet. The agent keeps what it learns about this workspace while it works."),
            );
        }

        let view = cx.entity().downgrade();
        let mut list = div()
            .id("memory-list")
            .flex()
            .flex_col()
            .max_h(window.viewport_size().height * 0.6)
            .overflow_y_scroll();
        for (index, memory) in memories.iter().enumerate() {
            let forgotten = memory.id.clone();
            let view = view.clone();
            let mut row = div()
                .id(("memory", index))
                .w_full()
                .py(px(12.))
                .flex()
                .items_start()
                .gap(px(12.))
                .border_b_1()
                .border_color(p.border_table)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(theme::TEXT_UI)
                                .text_color(p.text)
                                .child(SharedString::from(memory.fact.clone())),
                        )
                        .when(!memory.sources.is_empty(), |text| {
                            text.child(sources(index, &memory.sources, &self.workspace, cx))
                        }),
                )
                .child(
                    Button::new(("forget", index))
                        .label("Forget")
                        .ghost()
                        .on_click(move |_, cx| {
                            let forgotten = forgotten.clone();
                            view.update(cx, |this, cx| this.forget(forgotten, cx)).ok();
                        }),
                );
            if index + 1 == memories.len() {
                row = row.border_b_0();
            }
            list = list.child(row);
        }
        body.child(list)
    }
}

/// "From" and the files a memory rests on, each one a link that opens the file.
fn sources(index: usize, paths: &[String], workspace: &Entity<Workspace>, cx: &App) -> Div {
    let p = cx.palette();
    let mut line = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .text_size(theme::TEXT_SMALL)
        .text_color(p.text_muted)
        .child("From");
    for (at, path) in paths.iter().enumerate() {
        let name = SharedString::from(paths::basename(path).to_owned());
        let (workspace, path) = (workspace.clone(), path.clone());
        line = line.child(
            div()
                .id(("memory-source", index * 1000 + at))
                .text_color(p.accent_text)
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .on_click(move |_: &ClickEvent, window, cx| {
                    open_file(&workspace, &path, window, cx);
                })
                .child(name),
        );
    }
    line
}
