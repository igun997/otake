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
    FocusHandle, Image, ImageFormat, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Stateful, Subscription, WeakEntity, Window,
};

use crate::api::{ApiError, FileMeta, Kind, MediaState};
use crate::assets::IconName;
use crate::dialogs::tags;
use crate::media::download;
use crate::media::external;
use crate::media::format::{format_bytes, format_clock};
use crate::media::pdf::{PagesEvent, PdfPages};
use crate::media::player::{Load, Player};
use crate::media::source::Source;
use crate::panels::ai::AiPanel;
use crate::panels::model::reference_hint;
use crate::paths;
use crate::shell::header::Header;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, Tone};
use crate::workspace::{Changed, Workspace};

use super::note::open_link;
use super::reader::{Reader, ReaderEvent};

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
    /// The image stage's size, measured at each layout.
    stage_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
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
    /// A Word, PowerPoint or Excel file, or a text file: its pages when the server draws
    /// them, and its extracted text, read as a note is read.
    Document(Document),
}

/// An office or text file as the view has it.
struct Document {
    reader: Entity<Reader>,
    /// Keeps the links and tags of the text working.
    _following: Subscription,
    /// Counts the loads asked for, so that only the last answer is shown.
    loads: u64,
    /// What the view says in place of the text, while there is none.
    note: Option<DocumentNote>,
    /// What went wrong when the file was opened in the system's viewer.
    problem: Option<String>,
    /// The pages of a Word or PowerPoint file, as the server draws them.
    pages: Option<Entity<PdfPages>>,
    /// Draws the view again when the pages come, or do not, and hears their bar.
    _watching: Vec<Subscription>,
    /// The text is shown although there are pages.
    as_text: bool,
}

/// What the reading view says in place of the text.
enum DocumentNote {
    Plain(String),
    Failed(String),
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
        let changes = cx.subscribe_in(
            &workspace,
            window,
            |this: &mut Self, _, change: &Changed, window, cx| match change {
                Changed::File { path, .. } if *path == this.path && this.kind == Kind::Image => {
                    this.fetch_image(cx)
                }
                Changed::File { path, .. } if *path == this.path && this.kind == Kind::Document => {
                    // Other content: other pages.
                    this.draw_pages(window, cx);
                    this.fetch_document(cx)
                }
                Changed::Meta { path } if *path == this.path && this.kind == Kind::Document => {
                    this.fetch_document(cx)
                }
                Changed::Tabs => this.follow_tab(cx),
                Changed::Moved { from, to } if paths::is_within(&this.path, from) => {
                    this.path = paths::remap(&this.path, from, to);
                    this.reopen(window, cx);
                }
                _ => {}
            },
        );
        let (body, panel) = Self::open(&path, kind, &workspace, window, cx);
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
            stage_bounds: Rc::new(Cell::new(None)),
            drag: Drag::None,
            _subscriptions: vec![changes],
        };
        // Keys reach the player from the start, as they do in the browser
        // once its element has the focus.
        window.focus(&view.focus, cx);
        if matches!(view.body, Body::Loading) {
            view.fetch_image(cx);
        } else if matches!(view.body, Body::Document(_)) {
            view.fetch_document(cx);
        }
        view
    }

    /// What shows the file, and the panel beside it.
    fn open(
        path: &str,
        kind: Kind,
        workspace: &Entity<Workspace>,
        window: &mut Window,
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
            Kind::Document => Body::Document(Self::document(path, workspace, window, cx)),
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
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (body, panel) = Self::open(&self.path, self.kind, &self.workspace, window, cx);
        self.body = body;
        self.panel = panel;
        match self.body {
            Body::Loading => self.fetch_image(cx),
            Body::Document(_) => self.fetch_document(cx),
            _ => {}
        }
        cx.notify();
    }

    /// A Word or PowerPoint file: the reader of its extracted text, with a note until the text comes.
    fn document(
        path: &str,
        workspace: &Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Document {
        let reader = cx.new(|cx| Reader::new(workspace.clone(), path.to_owned(), window, cx));
        let following = cx.subscribe_in(
            &reader,
            window,
            |this: &mut Self, _, event: &ReaderEvent, window, cx| {
                this.document_event(event, window, cx)
            },
        );
        let mut document = Document {
            reader,
            _following: following,
            loads: 0,
            note: Some(DocumentNote::Plain("Loading…".into())),
            problem: None,
            pages: None,
            _watching: Vec::new(),
            as_text: false,
        };
        Self::pages_of(&mut document, path, workspace, window, cx);
        document
    }

    /// Asks for the pages of a Word or PowerPoint file. Other documents have none.
    fn pages_of(
        document: &mut Document,
        path: &str,
        workspace: &Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !otake_core::pages::has_pages(path) {
            return;
        }
        let pages = PdfPages::open_drawn(workspace.clone(), path.to_owned(), cx);
        document._watching = vec![
            cx.observe(&pages, |_, _, cx| cx.notify()),
            // The bar above the pages holds the document's own actions too.
            cx.subscribe_in(
                &pages,
                window,
                |this: &mut Self, _, event: &PagesEvent, window, cx| match event {
                    PagesEvent::Text => {
                        if let Body::Document(document) = &mut this.body {
                            document.as_text = true;
                        }
                        cx.notify();
                    }
                    PagesEvent::Download => this.download(window, cx),
                },
            ),
        ];
        document.pages = Some(pages);
    }

    /// The file changed: its pages are drawn anew.
    fn draw_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (path, workspace) = (self.path.clone(), self.workspace.clone());
        if let Body::Document(document) = &mut self.body {
            Self::pages_of(document, &path, &workspace, window, cx);
        }
    }

    /// Asks the server for the text of the document. Only the last load asked for is shown.
    fn fetch_document(&mut self, cx: &mut Context<Self>) {
        let Body::Document(document) = &mut self.body else {
            return;
        };
        document.loads += 1;
        let seq = document.loads;
        let (api, id) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let call = api.meta(&id, &self.path);
        let path = self.path.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |view, cx| {
                if view.path == path {
                    view.show_document(seq, answer, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Shows the answer to a document load, unless a later load was asked for.
    fn show_document(
        &mut self,
        seq: u64,
        answer: Result<FileMeta, ApiError>,
        cx: &mut Context<Self>,
    ) {
        let path = self.path.clone();
        let Body::Document(document) = &mut self.body else {
            return;
        };
        if document.loads != seq {
            return;
        }
        match answer {
            Ok(FileMeta {
                media: Some(media), ..
            }) => match media.text.as_deref() {
                Some(text) => {
                    document.note = None;
                    document
                        .reader
                        .update(cx, |reader, cx| reader.set_source(&path, text, cx));
                }
                None => document.note = Some(document_note(&media)),
            },
            Ok(_) => {}
            // The file is gone: its tab says so.
            Err(err) if err.status == 404 => {}
            Err(err) => document.note = Some(DocumentNote::Failed(err.message)),
        }
        cx.notify();
    }

    /// A link or a tag in the text is followed as it is in a note. The text stays read only.
    fn document_event(&mut self, event: &ReaderEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ReaderEvent::Open(path) => {
                let path = path.clone();
                self.workspace
                    .update(cx, |workspace, cx| workspace.open_path(&path, cx));
            }
            ReaderEvent::Link(target) => open_link(&self.workspace, target, &self.path, cx),
            ReaderEvent::Tag(tag) => tags::open_with(&self.workspace, tag, window, cx),
            ReaderEvent::Create(_) | ReaderEvent::ToggleTask { .. } => {}
        }
    }

    /// Copies the document to the system's viewer, which opens it in the program it belongs to.
    fn open_externally(&mut self, cx: &mut Context<Self>) {
        let (api, id) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let path = self.path.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let problem = external::open_copy(&api, &id, &path, cx).await;
            this.update(cx, |view, cx| {
                if let Body::Document(document) = &mut view.body {
                    document.problem = problem;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The document: the file's own actions above its pages, or above its text, which
    /// scrolls.
    fn render_document(&self, document: &Document, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette().clone();
        // Why the pages are not there, when the server could not draw them.
        let no_pages = document
            .pages
            .as_ref()
            .and_then(|pages| pages.read(cx).failed().map(str::to_owned));
        let pages = document.pages.clone().filter(|_| no_pages.is_none());
        let switch = pages.is_some().then(|| {
            div()
                .id("document-pages-or-text")
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(theme::RADIUS)
                .text_color(palette.text_muted)
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .cursor_pointer()
                .hover({
                    let hover = palette.bg_hover;
                    move |style| style.bg(hover)
                })
                .child(if document.as_text { "Pages" } else { "Text" })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Body::Document(document) = &mut this.body {
                        document.as_text = !document.as_text;
                    }
                    cx.notify();
                }))
        });
        let actions = div()
            .flex_none()
            .h(px(40.))
            .px(px(12.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .border_b_1()
            .border_color(palette.border)
            .children(switch)
            .child(
                div()
                    .id("document-open-external")
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(theme::RADIUS)
                    .text_color(palette.text_muted)
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .cursor_pointer()
                    .hover({
                        let hover = palette.bg_hover;
                        move |style| style.bg(hover)
                    })
                    .child(ui::icon(IconName::ExternalLink, px(14.), palette.icon))
                    .child(div().ml(px(6.)).child("Open in the system viewer"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_externally(cx))),
            )
            .child(
                ui::icon_button(
                    "document-download",
                    IconName::Download,
                    "Download",
                    px(28.),
                    cx,
                )
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.download(window, cx)),
                ),
            );
        // The pages bring their own bar, with these actions in it.
        if let Some(pages) = pages.filter(|_| !document.as_text) {
            return div().size_full().child(pages);
        }
        let text = match &document.note {
            Some(DocumentNote::Plain(text)) => div()
                .text_color(palette.text_muted)
                .child(text.clone())
                .into_any_element(),
            Some(DocumentNote::Failed(text)) => ui::notice(text.clone(), Tone::Danger, None, cx)
                .w_full()
                .into_any_element(),
            None => document.reader.clone().into_any_element(),
        };
        let problem = document
            .problem
            .clone()
            .map(|text| ui::notice(text, Tone::Danger, None, cx).w_full());
        let why = no_pages.map(|reason| {
            div()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child(format!("Shown as its text, not as its pages. {reason}"))
        });
        let page = div()
            .mx_auto()
            .w_full()
            .max_w(theme::PAGE_W + theme::PAGE_PAD * 2.)
            .px(theme::PAGE_PAD)
            .pt(px(48.))
            .pb(px(96.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .text_size(theme::TEXT_PAGE)
            .line_height(relative(1.5))
            .children(problem)
            .children(why)
            .child(text);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(actions)
            .child(div().flex_1().min_h_0().child(page).overflow_y_scrollbar())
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

    fn download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        download::save(&self.workspace, &self.path, window, cx).detach();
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
            Body::Document(document) => self.render_document(document, cx).into_any_element(),
        };

        // The job on this file, when it is being processed: one bar and its stages.
        let job_row = self
            .workspace
            .read(cx)
            .status
            .as_ref()
            .map(|status| status.media.clone())
            .filter(|media| media.processing.as_deref() == Some(self.path.as_str()))
            .map(|media| {
                div()
                    .flex_none()
                    .px(px(24.))
                    .py(px(16.))
                    .border_b_1()
                    .border_color(palette.border)
                    .child(ui::agent::job(
                        paths::basename(&self.path),
                        media.progress,
                        &media.stages,
                        media.stage,
                        &palette,
                    ))
            });

        // A document and a PDF are read in the viewer itself: a second copy of the text
        // beside it says nothing.
        let side = (!matches!(self.body, Body::Document(_) | Body::Pdf(_))).then(|| {
            div()
                .w(theme::RIGHT_W)
                .flex_none()
                .h_full()
                .overflow_hidden()
                .border_l_1()
                .border_color(palette.border)
                .bg(palette.bg)
                .child(self.panel.clone())
        });

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .children(job_row)
            .child(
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
                    .children(side),
            )
    }
}

impl MediaView {
    fn render_image(&self, image: Arc<Image>, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette().clone();
        let natural = picture_size(&image);
        let picture = img(image).object_fit(ObjectFit::Contain);
        // Fitted, the picture takes the largest size with its own ratio that
        // fits the measured stage, so it is never stretched. Until the stage is
        // measured it fills the stage. At its own size it is centred while it
        // fits, and an oversized one starts at the edge, where the stage scrolls.
        let picture = match (self.fit, natural, self.stage_bounds.get()) {
            (true, Some(natural), Some(bounds)) => {
                let width = f32::from(bounds.size.width) - 2. * STAGE_PAD;
                let height = f32::from(bounds.size.height) - 2. * STAGE_PAD;
                let (w, h) = fitted_size(natural, width, height);
                picture.flex_none().w(px(w)).h(px(h))
            }
            (true, _, _) => picture.size_full(),
            (false, _, _) => picture.m_auto(),
        };
        let label = if self.fit {
            "Actual size"
        } else {
            "Fit to view"
        };
        let view = cx.entity().downgrade();
        let stage_bounds = self.stage_bounds.clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("image-stage")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .p(px(STAGE_PAD))
                    .flex()
                    .overflow_scrollbar()
                    .when(self.fit, |stage| stage.items_center().justify_center())
                    .child(
                        canvas(
                            move |now, window, _| {
                                if stage_bounds.get() != Some(now) {
                                    stage_bounds.set(Some(now));
                                    window.refresh();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(picture),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .p(px(6.))
                    .border_t_1()
                    .border_color(palette.border)
                    .child(ui::Button::new("fit-toggle").label(label).ghost().on_click(
                        move |_, cx| {
                            view.update(cx, |this, cx| {
                                this.fit = !this.fit;
                                cx.notify();
                            })
                            .ok();
                        },
                    )),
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
            "play-button",
            if playing {
                IconName::Pause
            } else {
                IconName::Play
            },
            if playing { "Pause" } else { "Play" },
            px(28.),
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            window.focus(&this.focus, cx);
            this.toggle_playing(cx);
        }));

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
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
            window.focus(&this.focus, cx);
            this.toggle_mute(cx);
        }));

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

        let download = ui::icon_button(
            "download-media",
            IconName::Download,
            "Download",
            px(28.),
            cx,
        )
        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.download(window, cx)));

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
            .child(download)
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

/// Where ffmpeg reads the file: through the relay of this process, which holds the API's token.
fn source(workspace: &Entity<Workspace>, path: &str, cx: &App) -> Result<Source, String> {
    let workspace = workspace.read(cx);
    Source::open(workspace.api(), workspace.id(), path)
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
        Kind::Document => "Document",
        Kind::Other => "File",
    }
}

/// What the reading view says for a document with no text yet, or with none to read.
fn document_note(media: &MediaState) -> DocumentNote {
    match media.status.as_str() {
        "reference" => DocumentNote::Plain(reference_hint(Kind::Document).to_owned()),
        "queued" => DocumentNote::Plain("Waiting for its turn.".to_owned()),
        "processing" => DocumentNote::Plain("Reading the text…".to_owned()),
        "failed" => DocumentNote::Failed(
            media
                .error
                .clone()
                .unwrap_or_else(|| "The text could not be read.".to_owned()),
        ),
        _ => DocumentNote::Plain("The file has no text.".to_owned()),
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

/// Inner padding of the image stage, in pixels.
const STAGE_PAD: f32 = 16.;

/// The natural size of a picture, read from its header alone.
fn picture_size(image: &Image) -> Option<(u32, u32)> {
    image::ImageReader::new(std::io::Cursor::new(image.bytes()))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// The largest size with the picture's ratio that fits `width` by `height`.
fn fitted_size((w, h): (u32, u32), width: f32, height: f32) -> (f32, f32) {
    let scale = (width / w as f32).min(height / h as f32).max(0.0);
    (w as f32 * scale, h as f32 * scale)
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
