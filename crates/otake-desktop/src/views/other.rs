//! A file Otake has no view for: its name, its size, and a way to get it.
//! Follows `OtherView.svelte`: the empty state with a download button. The
//! download asks where to save the file, then writes it as it arrives.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, AsyncApp, Context, Entity, FontWeight, SharedString, WeakEntity, Window};

use crate::assets::IconName;
use crate::media::external;
use crate::media::format::format_bytes;
use crate::paths;
use crate::shell::header::Header;
use crate::theme::{self, ActivePalette as _};
use crate::ui;
use crate::workspace::Workspace;

pub struct OtherView {
    workspace: Entity<Workspace>,
    path: String,
    /// Where the last download went, or why it failed.
    saved: Option<Result<String, String>>,
    downloading: bool,
}

impl OtherView {
    pub fn new(
        path: String,
        workspace: Entity<Workspace>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> OtherView {
        OtherView {
            workspace,
            path,
            saved: None,
            downloading: false,
        }
    }

    /// Ask where to save the file, then write it there as it arrives. A
    /// cancelled dialog saves nothing and leaves the last note as it was.
    fn download(&mut self, cx: &mut Context<Self>) {
        if self.downloading {
            return;
        }
        let name = paths::basename(&self.path).to_owned();
        let picked = cx.prompt_for_new_path(&external::downloads_dir(), Some(&name));
        let workspace = self.workspace.read(cx);
        let api = workspace.api().clone();
        let (id, path) = (workspace.id().to_owned(), self.path.clone());
        self.downloading = true;
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let outcome: Option<Result<String, String>> = match picked.await {
                Ok(Ok(Some(chosen))) => {
                    Some(match api.save_raw(&id, &path, chosen.clone()).await {
                        Ok(_) => Ok(chosen.display().to_string()),
                        Err(e) => Err(e.message),
                    })
                }
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(e)) => Some(Err(format!("The save dialog could not be opened: {e}"))),
            };
            this.update(cx, |this, cx| {
                this.downloading = false;
                if outcome.is_some() {
                    this.saved = outcome;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for OtherView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .on_click(move |_, cx| {
                view.update(cx, |this, cx| this.download(cx)).ok();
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
    }
}
