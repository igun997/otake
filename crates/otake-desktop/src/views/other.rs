//! A file Otake has no view for: its name, its size, and a way to get it.
//! Follows `OtherView.svelte`: the empty state with a download button.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, ClickEvent, Context, Entity, FontWeight, SharedString, Window};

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

    /// Fetch the file from the API and save it to the Downloads folder.
    fn download(&mut self, cx: &mut Context<Self>) {
        if self.downloading {
            return;
        }
        self.downloading = true;
        let workspace = self.workspace.read(cx);
        let call = workspace.api().raw(workspace.id(), &self.path);
        let name = paths::basename(&self.path).to_owned();
        cx.spawn(
            async move |this: gpui_kit::WeakEntity<Self>, cx: &mut gpui_kit::AsyncApp| {
                let bytes = call.await;
                let saved = match bytes {
                    Ok(bytes) => {
                        let name = name.clone();
                        cx.background_spawn(async move { external::download(&name, &bytes) })
                            .await
                            .map(|path| path.display().to_string())
                            .map_err(|e| format!("The file could not be saved: {e}"))
                    }
                    Err(e) => Err(e.message),
                };
                this.update(cx, |this, cx| {
                    this.downloading = false;
                    this.saved = Some(saved);
                    cx.notify();
                })
                .ok();
            },
        )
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

        let (note, note_color) = match &self.saved {
            Some(Ok(path)) => (Some(format!("Saved to {path}")), palette.text_muted),
            Some(Err(reason)) => (Some(reason.clone()), palette.danger),
            None => (None, palette.text_muted),
        };
        let download_hover = palette.accent_strong;

        let download = div()
            .id("download")
            .h(px(32.))
            .px(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .rounded(theme::RADIUS)
            .bg(palette.accent)
            .text_color(palette.accent_contrast)
            .text_size(theme::TEXT_UI)
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .hover(move |style| style.bg(download_hover))
            .child(ui::icon(
                IconName::Download,
                px(14.),
                palette.accent_contrast,
            ))
            .child("Download")
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.download(cx)));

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
        if let Some(note) = note {
            empty = empty.child(
                div()
                    .max_w(px(480.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(note_color)
                    .child(note),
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
