//! Embeds: `![[picture]]`, `![[note]]`, and the media files the web shows
//! with native controls. Pictures are drawn; audio, video and PDF are shown as
//! the file they are until the app has a player for them.

use gpui_kit::prelude::*;
use gpui_kit::{
    div, img, px, relative, AnyElement, Context, FontWeight, HighlightStyle, MouseButton,
    ObjectFit, TextStyleRefinement, UnderlineStyle,
};

use crate::api::Kind;
use crate::assets::IconName;
use crate::markdown::{file_name, note_title};
use crate::theme;
use crate::ui;

use super::blocks::Flow;
use super::inline::hit;
use super::{Pass, Reader, ReaderEvent, Slot};

impl Reader {
    /// One embed, as a block: what the target is decides how it is shown.
    pub(super) fn embed(
        &self,
        target: &str,
        alias: Option<&str>,
        alt: Option<&str>,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(found) = hit(&pass.resolved, target).cloned() else {
            return div()
                .font_family(theme::FONT_MONO)
                .text_size(px(14.))
                .text_color(pass.palette.text_faint)
                .child(format!("![[{target}]]"))
                .into_any_element();
        };
        match found.kind {
            Kind::Image => self.picture(&found.path, alias, pass),
            Kind::Audio | Kind::Video | Kind::Pdf => {
                let label = match alt {
                    Some(alt) if !alt.is_empty() => alt.to_owned(),
                    _ => file_name(&found.path).to_owned(),
                };
                self.media(found.kind, &label, pass)
            }
            Kind::Note if pass.depth == 0 => self.note_embed(&found.path, pass, cx),
            Kind::Note | Kind::Folder | Kind::Other => {
                let label = match alt {
                    Some(alt) if !alt.is_empty() => alt.to_owned(),
                    _ => file_name(&found.path).to_owned(),
                };
                self.open_link(&found.path, &label, pass, cx)
            }
        }
    }

    /// A picture, centred, at its own size unless the alias gives a width.
    fn picture(&self, path: &str, alias: Option<&str>, pass: &mut Pass) -> AnyElement {
        match self.images.get(path) {
            Some(Slot::Ready(image)) => {
                let mut picture = img(image.clone())
                    .object_fit(ObjectFit::Contain)
                    .max_w(relative(1.))
                    .rounded(px(2.));
                if let Some(width) = alias
                    .filter(|alias| !alias.is_empty() && alias.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|alias| alias.parse::<f32>().ok())
                {
                    picture = picture.w(px(width));
                }
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .my(px(8.))
                    .child(picture)
                    .into_any_element()
            }
            Some(Slot::Failed(message)) => div()
                .my(px(8.))
                .text_color(pass.palette.text_faint)
                .text_size(theme::TEXT_UI)
                .child(message.clone())
                .into_any_element(),
            Some(Slot::Loading) | None => div().my(px(8.)).into_any_element(),
        }
    }

    /// A media file as a bordered box with its name: where the web has audio,
    /// video or PDF controls.
    fn media(&self, kind: Kind, label: &str, pass: &mut Pass) -> AnyElement {
        let icon = match kind {
            Kind::Audio => IconName::AudioLines,
            Kind::Video => IconName::Film,
            _ => IconName::FileText,
        };
        div()
            .w_full()
            .my(px(8.))
            .px(px(12.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(pass.palette.border_strong)
            .child(ui::icon(icon, px(16.), pass.palette.icon))
            .child(self.plain(label, pass))
            .into_any_element()
    }

    /// A note inside a note: its title, and its body when it is loaded. A note
    /// inside an embedded note is only its title as a link.
    fn note_embed(&self, path: &str, pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        let title = self.open_link(path, note_title(path), pass, cx);
        let card = div()
            .w_full()
            .my(px(8.))
            .px(px(16.))
            .py(px(12.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(pass.palette.border_strong)
            .child(
                div()
                    .mb(px(4.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            );
        let Some(Slot::Ready(loaded)) = self.notes.get(path).cloned() else {
            return card.into_any_element();
        };
        let outer_resolved = std::mem::replace(&mut pass.resolved, loaded.resolved.clone());
        let outer_depth = std::mem::replace(&mut pass.depth, 1);
        let body = self.blocks(
            &loaded.note.blocks,
            pass,
            cx,
            Flow {
                nested: true,
                tight: false,
            },
        );
        pass.resolved = outer_resolved;
        pass.depth = outer_depth;
        card.child(div().text_size(px(15.04)).child(body))
            .into_any_element()
    }

    /// A label that opens the file at `path` when clicked: underlined like a link.
    fn open_link(
        &self,
        path: &str,
        label: &str,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = pass.next_id();
        let underline = HighlightStyle {
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(pass.palette.link_underline),
                wavy: false,
            }),
            ..Default::default()
        };
        let run = self.run_with(
            label.to_owned(),
            TextStyleRefinement::default(),
            vec![(0..label.len(), underline)],
            pass,
        );
        let path = path.to_owned();
        div()
            .id(id)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(ReaderEvent::Open(path.clone()));
            }))
            .child(run)
            .into_any_element()
    }
}
