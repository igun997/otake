//! A note in its tab.

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, AsyncApp, Context, Entity, FontWeight, SharedString, Subscription, WeakEntity, Window,
};

use crate::api::Note;
use crate::paths;
use crate::shell::header::Header;
use crate::theme::{self, ActivePalette as _};
use crate::views::reader::{Reader, ReaderEvent};
use crate::workspace::{Changed, Workspace};

pub struct NoteView {
    path: String,
    workspace: Entity<Workspace>,
    note: Option<Note>,
    error: Option<SharedString>,
    reader: Entity<Reader>,
    _subscriptions: [Subscription; 2],
}

impl NoteView {
    pub fn new(
        path: String,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> NoteView {
        let changes =
            cx.subscribe(
                &workspace,
                |this: &mut Self, _, change: &Changed, cx| match change {
                    Changed::File { path, .. } if *path == this.path => this.load(cx),
                    Changed::Moved { from, to } if paths::is_within(&this.path, from) => {
                        this.path = paths::remap(&this.path, from, to);
                        cx.notify();
                    }
                    _ => {}
                },
            );
        let reader = cx.new(|cx| Reader::new(workspace.clone(), path.clone(), window, cx));
        let following = cx.subscribe(&reader, |this: &mut Self, _, event: &ReaderEvent, cx| {
            if let ReaderEvent::Open(path) = event {
                this.workspace
                    .update(cx, |workspace, cx| workspace.open_path(path, cx));
            }
        });
        let mut view = NoteView {
            path,
            workspace,
            note: None,
            error: None,
            reader,
            _subscriptions: [changes, following],
        };
        view.load(cx);
        view
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let call = workspace.api().note(workspace.id(), &self.path);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(note) => {
                        let path = this.path.clone();
                        this.reader
                            .update(cx, |reader, cx| reader.set_source(&path, &note.content, cx));
                        this.note = Some(note);
                        this.error = None;
                    }
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for NoteView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let title: SharedString = paths::note_title(&self.path).to_owned().into();
        let body = match &self.error {
            Some(error) => div().text_color(palette.danger).child(error.clone()),
            None => div().child(self.reader.clone()),
        };
        let page = div()
            .id("note-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(theme::PAGE_W + theme::PAGE_PAD * 2.)
                    .px(theme::PAGE_PAD)
                    .pt(gpui_kit::px(80.))
                    .pb(gpui_kit::px(240.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .text_size(theme::TEXT_PAGE)
                    .line_height(gpui_kit::relative(1.5))
                    .child(
                        div()
                            .text_size(theme::TEXT_TITLE)
                            .line_height(gpui_kit::relative(1.2))
                            .font_weight(FontWeight::BOLD)
                            .child(title),
                    )
                    .child(body),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(Header::for_path(
                &self.path,
                paths::note_title(&self.path).to_owned(),
            ))
            .child(page)
    }
}
