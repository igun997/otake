//! Embeds: `![[picture]]`, `![[note]]`, and the media files the web shows with
//! native controls. Audio and video play in a compact player with the same
//! controls the media tab has; a PDF is a frame of its pages.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::App;
use gpui_kit::{
    canvas, div, img, px, relative, AnyElement, Bounds, Context, Div, Entity, FontWeight,
    HighlightStyle, MouseButton, MouseDownEvent, ObjectFit, Pixels, RenderImage,
    TextStyleRefinement, UnderlineStyle,
};

use crate::api::Kind;
use crate::assets::IconName;
use crate::markdown::{file_name, note_title};
use crate::media::format::format_clock;
use crate::media::pdf::PdfPages;
use crate::media::player::{Load, Player};
use crate::media::source::Source;
use crate::theme;
use crate::ui;
use crate::workspace::Workspace;

use super::blocks::Flow;
use super::inline::hit;
use super::{Pass, Reader, ReaderEvent, Slot};

/// What a media file is shown as: a player, its PDF pages, or why it cannot be shown.
pub(super) enum Media {
    Player(Entity<Player>),
    Pages(Entity<PdfPages>),
    Failed(String),
}

/// Where the file of the workspace is read from, as the player and the PDF pages read it.
fn source(workspace: &Entity<Workspace>, path: &str, cx: &App) -> Result<Source, String> {
    let workspace = workspace.read(cx);
    let url = workspace.api().file_url(workspace.id(), path)?;
    Ok(Source::new(url, workspace.api().token().to_owned()))
}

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
            Kind::Image => self.picture(&found.path, alias, alt.unwrap_or(""), pass),
            Kind::Audio | Kind::Video | Kind::Pdf => self.media(&found.path, found.kind, pass, cx),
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

    /// Starts reading a media file the note embeds: a PDF opens its pages, audio
    /// and video open a player on the file of the workspace.
    pub(super) fn request_media(&mut self, path: &str, kind: Kind, cx: &mut Context<Self>) {
        if self.media.contains_key(path) {
            return;
        }
        let media = if matches!(kind, Kind::Pdf) {
            Media::Pages(PdfPages::open(self.workspace.clone(), path.to_owned(), cx))
        } else {
            match source(&self.workspace, path, cx) {
                Ok(source) => {
                    let player = Player::open(source, cx);
                    self.watching
                        .push(cx.observe(&player, |_, _, cx| cx.notify()));
                    Media::Player(player)
                }
                Err(reason) => Media::Failed(reason),
            }
        };
        self.media.insert(path.to_owned(), media);
    }

    /// A picture, centred, at its own size unless the alias gives a width. A
    /// picture that cannot be shown is its alt text, or the reason.
    pub(super) fn picture(
        &self,
        path: &str,
        alias: Option<&str>,
        alt: &str,
        pass: &mut Pass,
    ) -> AnyElement {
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
            Some(Slot::Failed(message)) => {
                let text = if alt.is_empty() { message } else { alt };
                div()
                    .my(px(8.))
                    .text_color(pass.palette.text_faint)
                    .text_size(theme::TEXT_UI)
                    .child(text.to_owned())
                    .into_any_element()
            }
            Some(Slot::Loading) | None => div().my(px(8.)).into_any_element(),
        }
    }

    /// Audio, video or PDF: what the media is, or the file's name while it loads.
    fn media(&self, path: &str, kind: Kind, pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        match self.media.get(path) {
            Some(Media::Player(player)) => self.player(player.clone(), kind, pass, cx),
            Some(Media::Pages(pages)) => {
                let height = if pass.view_height > 0. {
                    pass.view_height * 0.7
                } else {
                    560.
                };
                div()
                    .w_full()
                    .h(px(height))
                    .my(px(8.))
                    .rounded(theme::RADIUS)
                    .border_1()
                    .border_color(pass.palette.border_strong)
                    .overflow_hidden()
                    .child(pages.clone())
                    .into_any_element()
            }
            Some(Media::Failed(reason)) => self.file_box(reason, pass),
            None => self.file_box(file_name(path), pass),
        }
    }

    /// A bordered line of text where a media file is shown.
    fn file_box(&self, text: &str, pass: &mut Pass) -> AnyElement {
        div()
            .w_full()
            .my(px(8.))
            .px(px(12.))
            .py(px(10.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(pass.palette.border_strong)
            .text_size(theme::TEXT_UI)
            .text_color(pass.palette.text_muted)
            .child(text.to_owned())
            .into_any_element()
    }

    /// A player as the web's native controls: the picture of a video above its
    /// controls, in a box with a hairline border.
    fn player(
        &self,
        player: Entity<Player>,
        kind: Kind,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = pass.palette.clone();
        let state = player.read(cx);
        if let Load::Failed(reason) = state.load() {
            let reason = reason.clone();
            return self.file_box(&reason, pass);
        }
        let ready = matches!(state.load(), Load::Ready);
        let frame = state.frame().cloned();
        let controls = Controls {
            playing: state.is_playing(),
            muted: state.muted(),
            position: state.position(),
            duration: state.duration(),
            ready,
        };
        let note = state.sound_note().map(str::to_owned);
        let mut column = div()
            .w_full()
            .my(px(8.))
            .flex()
            .flex_col()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(palette.border_strong)
            .overflow_hidden();
        if let (Kind::Video, Some(frame)) = (kind, frame) {
            column = column.child(self.frame(frame, pass));
        }
        column = column.child(controls_row(&player, &controls, pass, cx));
        if let Some(note) = note {
            column = column.child(
                div()
                    .px(px(8.))
                    .pb(px(6.))
                    .text_size(px(12.))
                    .text_color(palette.text_faint)
                    .child(note),
            );
        }
        column.into_any_element()
    }

    /// The picture of a video, as large as the page allows, keeping its shape.
    fn frame(&self, frame: Arc<RenderImage>, pass: &Pass) -> AnyElement {
        let size = frame.size(0);
        let (natural_w, natural_h) = (size.width.0 as f32, size.height.0 as f32);
        let width = if pass.width > 0. {
            natural_w.min(pass.width)
        } else {
            natural_w
        };
        let height = if natural_w > 0. {
            natural_h * width / natural_w
        } else {
            natural_h
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(img(frame).w(px(width)).h(px(height)))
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

/// What the controls of a player show, read from the player at paint time.
struct Controls {
    playing: bool,
    muted: bool,
    position: f64,
    duration: Option<f64>,
    ready: bool,
}

/// Play or pause, the seek bar with the clock, and mute: 28 px buttons, the
/// bar as wide as the room left. Clicking the bar seeks to that place.
fn controls_row(player: &Entity<Player>, controls: &Controls, pass: &mut Pass, cx: &App) -> Div {
    let palette = pass.palette.clone();
    let total = controls.duration.filter(|total| *total > 0.);
    let fraction = total.map_or(0., |total| (controls.position / total).clamp(0., 1.)) as f32;
    let clock = if controls.ready {
        format!(
            "{} / {}",
            format_clock(controls.position),
            format_clock(total.unwrap_or(0.))
        )
    } else {
        "Loading…".to_owned()
    };

    let toggle = player.clone();
    let (icon, name) = if controls.playing {
        (IconName::Pause, "Pause")
    } else {
        (IconName::Play, "Play")
    };
    let play =
        ui::icon_button(pass.next_id(), icon, name, px(28.), cx).on_click(move |_, _, cx| {
            toggle.update(cx, |player, cx| player.toggle(cx));
        });

    // The bar's own box is measured at paint, so that a click can say where it is.
    let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::new(Cell::new(Bounds::default()));
    let painted = bounds.clone();
    let seek = player.clone();
    let track = div()
        .id(pass.next_id())
        .flex_1()
        .min_w_0()
        .h(px(16.))
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
            let Some(total) = total else {
                return;
            };
            let bar = bounds.get();
            let width = f32::from(bar.size.width).max(1.);
            let across = (f32::from(event.position.x - bar.origin.x) / width).clamp(0., 1.);
            let to = total * f64::from(across);
            seek.update(cx, |player, cx| player.seek(to, cx));
        })
        .child(
            div()
                .relative()
                .w_full()
                .h(px(4.))
                .rounded(px(2.))
                .bg(palette.border_strong)
                .child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px(0.))
                        .h_full()
                        .w(relative(fraction))
                        .rounded(px(2.))
                        .bg(palette.text),
                )
                .child(
                    canvas(move |bar, _, _| painted.set(bar), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                ),
        );

    let mute_target = player.clone();
    let mute_icon = if controls.muted {
        IconName::VolumeX
    } else {
        IconName::Volume2
    };
    let mute_name = if controls.muted { "Unmute" } else { "Mute" };
    let mute = ui::icon_button(pass.next_id(), mute_icon, mute_name, px(28.), cx).on_click(
        move |_, _, cx| {
            mute_target.update(cx, |player, cx| player.toggle_mute(cx));
        },
    );

    div()
        .w_full()
        .px(px(8.))
        .py(px(4.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(palette.text_muted)
        .child(play)
        .child(track)
        .child(div().whitespace_nowrap().child(clock))
        .child(mute)
}
