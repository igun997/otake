//! A file Otake has no view for: its name, its size, and a way to get it.
//! Follows `OtherView.svelte`: the empty state with a download button. The
//! download asks where to save the file, or saves it to Downloads where no
//! dialog can open.

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, Context, Entity, FontWeight, SharedString, Subscription, WeakEntity, Window,
};

use crate::api::{FileMeta, Kind};
use crate::assets::IconName;
use crate::media::download;
use crate::media::format::format_bytes;
use crate::paths;
use crate::shell::header::Header;
use crate::theme::{self, ActivePalette as _};
use crate::ui;
use crate::workspace::{Changed, Workspace};

use super::media::MediaView;

pub struct OtherView {
    workspace: Entity<Workspace>,
    path: String,
    /// Where the last download went, or why it failed.
    saved: Option<Result<String, String>>,
    downloading: bool,
    /// The reading view of the file, once the server has its text or is reading it.
    reading: Option<Entity<MediaView>>,
    _watching: Subscription,
}

impl OtherView {
    pub fn new(
        path: String,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> OtherView {
        let watching = cx.subscribe_in(
            &workspace,
            window,
            |this: &mut Self, _, change: &Changed, window, cx| match change {
                Changed::Meta { path } | Changed::File { path, .. } if *path == this.path => {
                    this.check_text(window, cx)
                }
                _ => {}
            },
        );
        let mut view = OtherView {
            workspace,
            path,
            saved: None,
            downloading: false,
            reading: None,
            _watching: watching,
        };
        view.check_text(window, cx);
        view
    }

    /// Ask where to save the file, then write it there as it arrives. A
    /// cancelled dialog saves nothing and leaves the last note as it was.
    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.downloading {
            return;
        }
        self.downloading = true;
        let task = download::save(&self.workspace, &self.path, window, cx);
        cx.spawn_in(window, async move |this: WeakEntity<Self>, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                this.downloading = false;
                this.saved = Some(outcome.map(|path| path.display().to_string()));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks the server whether the file has text, or is being read for it. Then the file is shown
    /// in the reading view that Word and PowerPoint files have; until then it has no view.
    fn check_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reading.is_some() {
            return;
        }
        let (api, id) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let call = api.meta(&id, &self.path);
        let path = self.path.clone();
        cx.spawn_in(window, async move |this: WeakEntity<Self>, cx| {
            let Ok(meta) = call.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                if this.reading.is_some() || this.path != path || !reads_text(&meta) {
                    return;
                }
                let workspace = this.workspace.clone();
                this.reading =
                    Some(cx.new(|cx| MediaView::new(path, Kind::Document, workspace, window, cx)));
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for OtherView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(reading) = &self.reading {
            return reading.clone().into_any_element();
        }
        let palette = cx.palette().clone();
        let entry_size = self
            .workspace
            .read(cx)
            .entry(&self.path)
            .map(|entry| entry.size);
        let status = match entry_size {
            Some(size) => format!("File · {}", format_bytes(size)),
            None => "File".to_owned(),
        };
        let header = Header::for_path(
            &self.workspace,
            &self.path,
            paths::basename(&self.path).to_owned(),
        )
        .status(status);

        let note = match &self.saved {
            Some(Ok(path)) => Some((format!("Saved to {path}"), palette.text_muted)),
            Some(Err(reason)) => Some((reason.clone(), palette.danger)),
            None => None,
        };

        let view = cx.entity().downgrade();
        let download = ui::Button::new("download")
            .label("Download")
            .icon(IconName::Download)
            .primary()
            .busy(self.downloading)
            .disabled(self.downloading)
            .on_click(move |window, cx| {
                view.update(cx, |this, cx| this.download(window, cx)).ok();
            });

        let mut empty = div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .p(px(24.))
            .text_center()
            .child(
                div()
                    .mb(px(8.))
                    .child(ui::icon(IconName::File, px(40.), palette.icon)),
            )
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child("No preview for this file"),
            )
            .child(
                div()
                    .max_w(px(480.))
                    .mb(px(12.))
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.text_muted)
                    .child(SharedString::from(self.path.clone())),
            )
            .child(download);
        if let Some((text, color)) = note {
            empty = empty.child(
                div()
                    .max_w(px(480.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(color)
                    .child(text),
            );
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(empty)
            .into_any_element()
    }
}

/// Whether the server keeps the file's text, or is reading it: what the reading view shows.
fn reads_text(meta: &FileMeta) -> bool {
    meta.media.as_ref().is_some_and(|media| {
        media.text.is_some() || matches!(media.status.as_str(), "queued" | "processing" | "failed")
    })
}
