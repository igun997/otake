//! An image, a recording, a video or a PDF in its tab, with the AI panel
//! beside it. Measures and strings follow `MediaView.svelte`; the bar under a
//! recording stands in for the browser's own player controls.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    canvas, div, img, px, relative, App, AsyncApp, Bounds, ClickEvent, Context, Div, Entity,
    FocusHandle, FontWeight, Image, ImageFormat, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Stateful, Subscription, WeakEntity, Window,
};

use crate::api::Kind;
use crate::assets::IconName;
use crate::media::format::{format_bytes, format_clock};
use crate::media::pdf::PdfPages;
use crate::media::player::{Load, Player};
use crate::media::source::Source;
use crate::panels::ai::AiPanel;
use crate::paths;
use crate::shell::header::Header;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui;
use crate::workspace::{Changed, Workspace};

/// How far the arrow keys move a recording, in seconds.
const SEEK_STEP: f64 = 5.0;

pub struct MediaView {
    workspace: Entity<Workspace>,
    path: String,
    kind: Kind,
    body: Body,
    panel: Entity<AiPanel>,
    /// The image is fitted to the view; otherwise it shows at its own size.
    fit: bool,
    focus: FocusHandle,
    /// Where the scrub bar and the volume bar are on screen, for clicks.
    scrub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    drag: Drag,
    _subscriptions: Vec<Subscription>,
}

enum Body {
    /// An image is being fetched.
    Loading,
    Image(Arc<Image>),
    Player {
        player: Entity<Player>,
        _watching: Subscription,
    },
    Failed(String),
    Pdf(Entity<PdfPages>),
}

/// What a mouse drag on a bar is changing.
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    /// The scrub bar, with the time it is dragged to. The seek happens when
    /// the drag ends, so that dragging does not start a decoder per pixel.
    Scrub(f64),
    Volume,
}

impl MediaView {
    pub fn new(
        path: String,
        kind: Kind,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MediaView {
        let changes =
            cx.subscribe(
                &workspace,
                |this: &mut Self, _, change: &Changed, cx| match change {
                    Changed::File { path, .. }
                        if *path == this.path && this.kind == Kind::Image =>
                    {
                        this.fetch_image(cx)
                    }
                    Changed::Tabs => this.follow_tab(cx),
                    Changed::Moved { from, to } if paths::is_within(&this.path, from) => {
                        this.path = paths::remap(&this.path, from, to);
                        this.reopen(cx);
                    }
                    _ => {}
                },
            );
        let (body, panel) = Self::open(&path, kind, &workspace, cx);
        let mut view = MediaView {
            workspace,
            path,
            kind,
            body,
            panel,
            fit: true,
            focus: cx.focus_handle(),
            scrub_bounds: Rc::new(Cell::new(None)),
            volume_bounds: Rc::new(Cell::new(None)),
            drag: Drag::None,
            _subscriptions: vec![changes],
        };
        // Keys reach the player from the start, as they do in the browser
        // once its element has the focus.
        window.focus(&view.focus, cx);
        if matches!(view.body, Body::Loading) {
            view.fetch_image(cx);
        }
        view
    }

    /// What shows the file, and the panel beside it.
    fn open(
        path: &str,
        kind: Kind,
        workspace: &Entity<Workspace>,
        cx: &mut Context<Self>,
    ) -> (Body, Entity<AiPanel>) {
        let body = match kind {
            Kind::Audio | Kind::Video => match source(workspace, path, cx) {
                Ok(source) => {
                    let player = Player::open(source, cx);
                    let watching = cx.observe(&player, |_, _, cx| cx.notify());
                    Body::Player {
                        player,
                        _watching: watching,
                    }
                }
                Err(reason) => Body::Failed(reason),
            },
            Kind::Image => Body::Loading,
            Kind::Pdf => Body::Pdf(PdfPages::open(workspace.clone(), path.to_owned(), cx)),
            Kind::Folder | Kind::Note | Kind::Other => {
                Body::Failed("This file cannot be shown here.".into())
            }
        };
        let player = match &body {
            Body::Player { player, .. } => Some(player.clone()),
            _ => None,
        };
        let panel = cx.new(|cx| AiPanel::new(workspace.clone(), path.to_owned(), player, cx));
        (body, panel)
    }

    /// The file moved: show it from its new place.
    fn reopen(&mut self, cx: &mut Context<Self>) {
        let (body, panel) = Self::open(&self.path, self.kind, &self.workspace, cx);
        self.body = body;
        self.panel = panel;
        if matches!(self.body, Body::Loading) {
            self.fetch_image(cx);
        }
        cx.notify();
    }

    fn fetch_image(&mut self, cx: &mut Context<Self>) {
        let Some(format) = image_format(&self.path) else {
            self.body = Body::Failed("Otake cannot show this kind of image.".into());
            return;
        };
        let workspace = self.workspace.read(cx);
        let call = workspace.api().raw(workspace.id(), &self.path);
        let path = self.path.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |view, cx| {
                // The tab may have moved on to another file while this was read.
                if view.path != path {
                    return;
                }
                view.body = match answer {
                    Ok(bytes) => Body::Image(Arc::new(Image::from_bytes(format, bytes))),
                    Err(e) => Body::Failed(e.message),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A recording that is no longer on screen stops, as a browser's player
    /// does when its element leaves the page.
    fn follow_tab(&mut self, cx: &mut Context<Self>) {
        let shown = self.workspace.read(cx).active_key() == Some(self.path.as_str());
        if shown {
            return;
        }
        if let Some(player) = self.player() {
            player.update(cx, |player, cx| player.pause(cx));
        }
    }

    fn player(&self) -> Option<Entity<Player>> {
        match &self.body {
            Body::Player { player, .. } => Some(player.clone()),
            _ => None,
        }
    }

    // ----- what the user does ---------------------------------------------------

    fn toggle_playing(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player() {
            player.update(cx, |player, cx| player.toggle(cx));
        }
    }

    fn seek_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        if let Some(player) = self.player() {
            player.update(cx, |player, cx| {
                let to = player.position() + delta;
                player.seek(to, cx);
            });
        }
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.player() {
            player.update(cx, |player, cx| player.toggle_mute(cx));
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "space" => self.toggle_playing(cx),
            "left" => self.seek_by(-SEEK_STEP, cx),
            "right" => self.seek_by(SEEK_STEP, cx),
            "m" => self.toggle_mute(cx),
            _ => {}
        }
    }

    /// The time at `x` on the scrub bar, for a recording of `duration`.
    fn scrub_time(&self, x: Pixels, cx: &App) -> Option<f64> {
        let bounds = self.scrub_bounds.get()?;
        let duration = self.player()?.read(cx).duration()?;
        Some(fraction_across(x, bounds) * duration)
    }

    fn set_volume_at(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(bounds) = self.volume_bounds.get() else {
            return;
        };
        let volume = fraction_across(x, bounds) as f32;
        if let Some(player) = self.player() {
            player.update(cx, |player, cx| player.set_volume(volume, cx));
        }
    }

    fn on_pointer_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        match self.drag {
            Drag::Scrub(_) => {
                if let Some(time) = self.scrub_time(event.position.x, cx) {
                    self.drag = Drag::Scrub(time);
                    cx.notify();
                }
            }
            Drag::Volume => self.set_volume_at(event.position.x, cx),
            Drag::None => {}
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let Drag::Scrub(time) = self.drag {
            if let Some(player) = self.player() {
                player.update(cx, |player, cx| player.seek(time, cx));
            }
        }
        self.drag = Drag::None;
        cx.notify();
    }
}

impl Render for MediaView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        // Pictures the player let go of leave the window's sprite atlas.
        if let Some(player) = self.player() {
            for picture in player.update(cx, |player, _| player.take_retired()) {
                let _ = window.drop_image(picture);
            }
        }

        let size = self
            .workspace
            .read(cx)
            .entry(&self.path)
            .map(|entry| entry.size);
        let status = match size {
            Some(size) => format!("{} · {}", kind_label(self.kind), format_bytes(size)),
            None => kind_label(self.kind).to_owned(),
        };
        let header = Header::for_path(
            &self.workspace,
            &self.path,
            paths::basename(&self.path).to_owned(),
        )
        .status(status);

        let viewer = match &self.body {
            Body::Loading => div().flex_1().into_any_element(),
            Body::Failed(reason) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .text_color(palette.danger)
                .child(reason.clone())
                .into_any_element(),
            Body::Image(image) => self.render_image(image.clone(), cx).into_any_element(),
            Body::Player { player, .. } => self.render_player(player, cx).into_any_element(),
            Body::Pdf(pages) => pages.clone().into_any_element(),
        };

        div().size_full().flex().flex_col().child(header).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(viewer),
                )
                .child(
                    div()
                        .w(theme::RIGHT_W)
                        .flex_none()
                        .h_full()
                        .overflow_hidden()
                        .border_l_1()
                        .border_color(palette.border)
                        .bg(palette.bg)
                        .child(self.panel.clone()),
                ),
        )
    }
}

impl MediaView {
    fn render_image(&self, image: Arc<Image>, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette().clone();
        let picture = img(image).object_fit(ObjectFit::Contain);
        let picture = if self.fit {
            picture.max_w_full().max_h_full()
        } else {
            picture
        };
        let label = if self.fit {
            "Actual size"
        } else {
            "Fit to view"
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("image-stage")
                    .flex_1()
                    .min_h_0()
                    .p(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_scrollbar()
                    .child(picture),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .p(px(6.))
                    .border_t_1()
                    .border_color(palette.border)
                    .child(text_button("fit-toggle", label, cx).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.fit = !this.fit;
                            cx.notify();
                        },
                    ))),
            )
    }

    fn render_player(&self, player: &Entity<Player>, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = cx.palette().clone();
        let state = player.read(cx);
        let frame = state.frame().cloned();
        let has_picture = state.has_picture();
        let note = state.sound_note().map(str::to_owned);
        let failed = match state.load() {
            Load::Failed(reason) => Some(reason.clone()),
            Load::Loading | Load::Ready => None,
        };

        let body = div()
            .id("player")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.on_key(event, cx)))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(24.))
            .gap(px(12.));
        if let Some(reason) = failed {
            return body.text_color(palette.danger).child(reason);
        }

        let mut body = body;
        if has_picture {
            let picture = match frame {
                Some(frame) => img(frame)
                    .object_fit(ObjectFit::Contain)
                    .size_full()
                    .into_any_element(),
                None => div().into_any_element(),
            };
            body = body.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.toggle_playing(cx);
                        }),
                    )
                    .child(picture),
            );
        }
        body = body.child(self.render_controls(player, cx));
        if let Some(note) = note {
            body = body.child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(palette.text_muted)
                    .child(note),
            );
        }
        body
    }

    /// The bar under the picture: play, time, scrub bar, mute, volume.
    fn render_controls(&self, player: &Entity<Player>, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette().clone();
        let state = player.read(cx);
        let playing = state.is_playing();
        let duration = state.duration();
        let shown = match self.drag {
            Drag::Scrub(time) => time,
            Drag::None | Drag::Volume => state.position(),
        };
        let fraction = match duration {
            Some(duration) if duration > 0.0 => (shown / duration).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        };
        let muted = state.muted();
        let volume = if muted { 0.0 } else { state.volume() };
        let time = match duration {
            Some(duration) => format!("{} / {}", format_clock(shown), format_clock(duration)),
            None => format_clock(shown),
        };

        let play = ui::icon_button(
            "play-pause",
            if playing {
                IconName::Pause
            } else {
                IconName::Play
            },
            if playing { "Pause" } else { "Play" },
            px(28.),
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_playing(cx)));

        let scrub = slider(
            "scrub",
            fraction,
            self.scrub_bounds.clone(),
            &palette,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                window.focus(&this.focus, cx);
                if let Some(time) = this.scrub_time(event.position.x, cx) {
                    this.drag = Drag::Scrub(time);
                    cx.notify();
                }
            }),
        );

        let mute = ui::icon_button(
            "mute",
            if volume == 0.0 {
                IconName::VolumeX
            } else {
                IconName::Volume2
            },
            if muted { "Unmute" } else { "Mute" },
            px(28.),
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_mute(cx)));

        let volume_bar = slider(
            "volume",
            volume,
            self.volume_bounds.clone(),
            &palette,
            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                this.drag = Drag::Volume;
                this.set_volume_at(event.position.x, cx);
            }),
        )
        .w(px(72.));

        div()
            .w_full()
            .max_w(px(640.))
            .h(px(44.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(theme::RADIUS_XL)
            .bg(palette.bg_callout)
            .text_size(theme::TEXT_UI)
            .text_color(palette.text)
            .on_mouse_move(
                cx.listener(|this, event: &MouseMoveEvent, _, cx| this.on_pointer_move(event, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.end_drag(cx)),
            )
            .child(play)
            .child(div().flex_none().whitespace_nowrap().child(time))
            .child(scrub)
            .child(mute)
            .child(volume_bar)
    }
}

/// A bar filled to `fraction`. Its bounds are kept in `bounds` for the
/// clicks; the caller gives it the press handler.
fn slider(
    id: &'static str,
    fraction: f32,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    palette: &Palette,
    on_press: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(16.))
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, on_press)
        .child(div().absolute().inset_0().child(canvas(
            move |now, _, _| bounds.set(Some(now)),
            |_, _, _, _| {},
        )))
        .child(
            div()
                .w_full()
                .h(px(4.))
                .rounded(px(2.))
                .bg(palette.bg_active)
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded(px(2.))
                        .bg(palette.accent),
                ),
        )
}

/// A text button of the page: 28 px high, muted, darkens on hover.
fn text_button(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    let palette = cx.palette();
    let hover = palette.bg_hover;
    let pressed = palette.bg_active;
    div()
        .id(id)
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text_muted)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .child(label)
}

/// Where ffmpeg reads the file: the API's file route, with the token.
fn source(workspace: &Entity<Workspace>, path: &str, cx: &App) -> Result<Source, String> {
    let workspace = workspace.read(cx);
    let url = workspace.api().file_url(workspace.id(), path)?;
    Ok(Source::new(url, workspace.api().token().to_owned()))
}

/// The label of a kind of file, as the web UI's header writes it.
fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Image => "Image",
        Kind::Audio => "Audio",
        Kind::Video => "Video",
        Kind::Pdf => "PDF",
        Kind::Folder => "Folder",
        Kind::Note => "Note",
        Kind::Other => "File",
    }
}

/// The image format of a file, read from its extension, if the UI can show it.
fn image_format(path: &str) -> Option<ImageFormat> {
    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        "svg" => ImageFormat::Svg,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        _ => return None,
    })
}

/// Where `x` is across `bounds`: 0 at the left edge, 1 at the right.
fn fraction_across(x: Pixels, bounds: Bounds<Pixels>) -> f64 {
    let width = f32::from(bounds.size.width);
    if width <= 0.0 {
        return 0.0;
    }
    f64::from(((f32::from(x - bounds.origin.x)) / width).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_read_by_their_extension_in_any_case() {
        assert_eq!(image_format("Photos/Team.JPG"), Some(ImageFormat::Jpeg));
        assert_eq!(image_format("a.png"), Some(ImageFormat::Png));
        assert_eq!(image_format("a.tiff"), Some(ImageFormat::Tiff));
        assert_eq!(image_format("a.heic"), None);
        assert_eq!(image_format("README"), None);
    }
}
