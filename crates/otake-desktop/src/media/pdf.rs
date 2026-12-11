//! PDF files, drawn page by page with hayro, a pure Rust renderer on the CPU.
//! Pages are drawn off the UI thread, only while they are near the window,
//! and dropped again when the reader scrolls away: a long document never
//! holds more than a screen or two of pictures.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, img, px, App, AsyncApp, ClickEvent, Context, Entity, RenderImage, ScrollHandle, Stateful,
    WeakEntity, Window,
};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use image::{Frame, RgbaImage};

use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui;
use crate::workspace::Workspace;

use super::external;

/// A PDF point is a 72nd of an inch; a pixel of the screen at 96 dpi.
const PX_PER_PT: f32 = 96.0 / 72.0;
/// The space between pages, and above the first and below the last.
const PAGE_GAP: f32 = 16.0;
/// The zoom levels the buttons step through: 1.0 is the page at 96 dpi.
const ZOOMS: [f32; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

/// A PDF file read into pages. Shared with the threads that draw them.
#[derive(Clone)]
pub struct Document {
    pdf: Arc<Pdf>,
    /// The size of each page in points, as it is drawn.
    points: Arc<[(f32, f32)]>,
}

impl Document {
    pub fn open(bytes: Vec<u8>) -> Result<Document, String> {
        let pdf = Pdf::new(bytes).map_err(|e| format!("This PDF cannot be read: {e:?}"))?;
        let points: Arc<[(f32, f32)]> = pdf
            .pages()
            .iter()
            .map(|page| page.render_dimensions())
            .collect();
        Ok(Document {
            pdf: Arc::new(pdf),
            points,
        })
    }
}

/// Page `index` drawn at `scale` pixels to the point, as BGRA rows from the
/// top, on a white page.
pub fn render_page(pdf: &Pdf, index: usize, scale: f32) -> Option<RgbaImage> {
    let page = pdf.pages().get(index)?;
    let settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let pixmap = render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &settings,
    );
    let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    let mut bgra = pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied);
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    RgbaImage::from_raw(width, height, bgra)
}

/// The size of a page on the screen, in logical pixels, at `zoom`.
pub fn page_size(points: (f32, f32), zoom: f32) -> (f32, f32) {
    (points.0 * PX_PER_PT * zoom, points.1 * PX_PER_PT * zoom)
}

/// The zoom at which a page `points` wide fills a view `stage` pixels wide, with the gap
/// beside it: never less than a quarter, never more than three times.
pub fn fit_zoom(points: f32, stage: f32) -> f32 {
    ((stage - 2.0 * PAGE_GAP) / (points * PX_PER_PT)).clamp(0.25, 3.0)
}

/// The zoom one step in from `zoom`; the largest stays.
pub fn zoom_in(zoom: f32) -> f32 {
    ZOOMS
        .iter()
        .copied()
        .find(|level| *level > zoom + 1e-4)
        .unwrap_or(zoom)
}

/// The zoom one step out from `zoom`; the smallest stays.
pub fn zoom_out(zoom: f32) -> f32 {
    ZOOMS
        .iter()
        .rev()
        .copied()
        .find(|level| *level < zoom - 1e-4)
        .unwrap_or(zoom)
}

/// The pages that show in a window that starts `top` pixels into the pages
/// and is `height` pixels high, with `reach` pixels more above and below.
/// `heights` are the pages' heights in pixels, from the top.
pub fn visible_pages(heights: &[f32], top: f32, height: f32, reach: f32) -> Range<usize> {
    let (from, to) = (top - reach, top + height + reach);
    let mut start = None;
    let mut end = 0;
    let mut y = PAGE_GAP;
    for (index, page) in heights.iter().enumerate() {
        let bottom = y + page;
        if bottom >= from && y <= to {
            start.get_or_insert(index);
            end = index + 1;
        }
        y = bottom + PAGE_GAP;
    }
    let start = start.unwrap_or(0);
    start..end.max(start)
}

enum State {
    /// With what is going on, when the server said.
    Loading(Option<String>),
    Ready(Document),
    Failed(String),
}

/// Where the pages come from.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// The file is a PDF.
    File,
    /// The file is a Word or PowerPoint file: the server draws its pages.
    Drawn,
}

/// How long to wait before asking again for pages that are being made.
const ASK_AGAIN: std::time::Duration = std::time::Duration::from_millis(1500);

/// What a person asked for in the bar above the pages of a document, for the view around
/// them to do.
pub enum PagesEvent {
    /// Show the text of the document instead of its pages.
    Text,
    /// Save the file.
    Download,
}

impl gpui_kit::EventEmitter<PagesEvent> for PdfPages {}

/// A PDF file as a column of pages, with the zoom buttons above it.
pub struct PdfPages {
    workspace: Entity<Workspace>,
    path: String,
    source: Source,
    state: State,
    /// The zoom a person chose with the buttons.
    zoom: f32,
    /// The pages are as wide as the view, whatever `zoom` says. So a file opens.
    fit: bool,
    /// How wide the view was when it was last drawn, in pixels: what `fit` fits to.
    stage: f32,
    /// The raster scale of the pictures in `images`: zoom times the screen.
    scale: f32,
    /// Bumped when the pictures are thrown away, so that pictures drawn for
    /// the old scale do not come back.
    generation: u64,
    images: HashMap<usize, Arc<RenderImage>>,
    pending: HashSet<usize>,
    /// Why the file could not be opened in the system viewer, when it could not.
    note: Option<String>,
    scroll: ScrollHandle,
}

impl PdfPages {
    pub fn open(workspace: Entity<Workspace>, path: String, cx: &mut App) -> Entity<PdfPages> {
        Self::open_from(workspace, path, Source::File, cx)
    }

    /// The pages of a Word or PowerPoint file, as the server draws them.
    pub fn open_drawn(
        workspace: Entity<Workspace>,
        path: String,
        cx: &mut App,
    ) -> Entity<PdfPages> {
        Self::open_from(workspace, path, Source::Drawn, cx)
    }

    fn open_from(
        workspace: Entity<Workspace>,
        path: String,
        source: Source,
        cx: &mut App,
    ) -> Entity<PdfPages> {
        cx.new(|cx| {
            let mut pages = PdfPages {
                workspace,
                path,
                source,
                state: State::Loading(None),
                zoom: 1.0,
                fit: true,
                stage: 0.0,
                scale: 0.0,
                generation: 0,
                images: HashMap::new(),
                pending: HashSet::new(),
                note: None,
                scroll: ScrollHandle::new(),
            };
            pages.fetch(cx);
            pages
        })
    }

    /// Why there are no pages, when there are none and none are coming.
    pub fn failed(&self) -> Option<&str> {
        match &self.state {
            State::Failed(reason) => Some(reason),
            _ => None,
        }
    }

    /// Read the file from the API, and parse it off the UI thread. Pages the server is
    /// still drawing are asked for again until they are there.
    fn fetch(&mut self, cx: &mut Context<Self>) {
        let (api, id) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let (path, source) = (self.path.clone(), self.source);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = loop {
                if source == Source::File {
                    break api.raw(&id, &path).await;
                }
                match api.pages(&id, &path).await {
                    Ok(crate::api::PagesAnswer::Ready(bytes)) => break Ok(bytes),
                    Ok(crate::api::PagesAnswer::Pending(doing)) => {
                        let shown = this.update(cx, |this, cx| {
                            this.state = State::Loading(Some(doing));
                            cx.notify();
                        });
                        // The view is gone: nobody waits for the pages.
                        if shown.is_err() {
                            return;
                        }
                        cx.background_executor().timer(ASK_AGAIN).await;
                    }
                    Err(e) => break Err(e),
                }
            };
            let opened = match answer {
                Ok(bytes) => {
                    cx.background_spawn(async move { Document::open(bytes) })
                        .await
                }
                Err(e) => Err(e.message),
            };
            this.update(cx, |this, cx| {
                this.state = match opened {
                    Ok(document) => State::Ready(document),
                    Err(reason) => State::Failed(reason),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Draw page `index` at the current scale, off the UI thread.
    fn request(&mut self, index: usize, cx: &mut Context<Self>) {
        let State::Ready(document) = &self.state else {
            return;
        };
        let pdf = document.pdf.clone();
        let scale = self.scale;
        let generation = self.generation;
        self.pending.insert(index);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let drawn = cx
                .background_spawn(async move { render_page(&pdf, index, scale) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.pending.remove(&index);
                if let Some(picture) = drawn {
                    let frame = Frame::new(picture);
                    this.images
                        .insert(index, Arc::new(RenderImage::new(vec![frame])));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Throw every picture away: the scale changed, or the file did.
    fn rescale(&mut self, scale: f32, window: &mut Window) {
        for (_, picture) in self.images.drain() {
            let _ = window.drop_image(picture);
        }
        self.pending.clear();
        self.generation += 1;
        self.scale = scale;
    }

    fn open_externally(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let api = workspace.api().clone();
        let id = workspace.id().to_owned();
        let path = self.path.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let note = external::open_copy(&api, &id, &path, cx).await;
            this.update(cx, |this, cx| {
                this.note = note;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        self.zoom = zoom;
        self.fit = false;
        cx.notify();
    }

    /// The zoom the pages are drawn at: the one that fits the widest page to the view, or
    /// the one a person chose.
    fn zoom_now(&self) -> f32 {
        let State::Ready(document) = &self.state else {
            return self.zoom;
        };
        if !self.fit || self.stage <= 0.0 {
            return self.zoom;
        }
        let widest = document
            .points
            .iter()
            .map(|(width, _)| *width)
            .fold(1.0, f32::max);
        fit_zoom(widest, self.stage)
    }

    /// A button of the bar that says what it does in words.
    fn word_button(
        id: &'static str,
        icon: Option<IconName>,
        label: &'static str,
        palette: &Palette,
    ) -> Stateful<gpui_kit::Div> {
        div()
            .id(id)
            .h(px(28.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(theme::RADIUS)
            .text_color(palette.text_muted)
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .cursor_pointer()
            .hover({
                let hover = palette.bg_hover;
                move |style| style.bg(hover)
            })
            .children(icon.map(|icon| ui::icon(icon, px(14.), palette.icon)))
            .child(label)
    }

    fn toolbar(&self, cx: &mut Context<Self>, palette: &Palette) -> impl IntoElement {
        let zoom = self.zoom_now();
        let zoom_label = format!("{:.0}%", zoom * 100.0);
        let zoom_out_to = zoom_out(zoom);
        let zoom_in_to = zoom_in(zoom);
        let fit = ui::icon_button(
            "pdf-fit-width",
            IconName::Maximize2,
            "Fit the width",
            px(28.),
            cx,
        )
        .when(self.fit, |button| button.bg(palette.bg_hover))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.fit = true;
            cx.notify();
        }));
        let drawn = self.source == Source::Drawn && matches!(self.state, State::Ready(_));
        let mut actions = div().flex().items_center().gap(px(4.));
        if drawn {
            actions = actions.child(
                Self::word_button("pdf-as-text", None, "Text", palette)
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(PagesEvent::Text))),
            );
        }
        actions = actions.child(
            Self::word_button(
                "pdf-open-external",
                Some(IconName::ExternalLink),
                "Open in the system viewer",
                palette,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_externally(cx))),
        );
        if drawn {
            actions = actions.child(
                ui::icon_button("pdf-download", IconName::Download, "Download", px(28.), cx)
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(PagesEvent::Download)),
                    ),
            );
        }
        div()
            .h(px(40.))
            .flex_none()
            .px(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(palette.border)
            .text_size(theme::TEXT_SMALL)
            .text_color(palette.text_muted)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        ui::icon_button("pdf-zoom-out", IconName::ZoomOut, "Zoom out", px(28.), cx)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_zoom(zoom_out_to, cx)
                            })),
                    )
                    .child(div().w(px(48.)).flex().justify_center().child(zoom_label))
                    .child(
                        ui::icon_button("pdf-zoom-in", IconName::ZoomIn, "Zoom in", px(28.), cx)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_zoom(zoom_in_to, cx)
                            })),
                    )
                    .child(fit),
            )
            .child(actions)
    }
}

impl Render for PdfPages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        // The width of the view is known from the frame before: when it changed, the pages
        // are fitted to it in the next one.
        let stage = f32::from(self.scroll.bounds().size.width);
        let measured = matches!(self.state, State::Ready(_));
        if measured && (stage - self.stage).abs() > 0.5 {
            self.stage = stage;
        }
        if measured && self.fit {
            // Once this frame is laid out, its width is the one to fit: drawn again only
            // when that is another width than the pages were fitted to.
            let (me, scroll, fitted) = (cx.entity().downgrade(), self.scroll.clone(), self.stage);
            window.on_next_frame(move |_, cx| {
                let now = f32::from(scroll.bounds().size.width);
                if (now - fitted).abs() > 0.5 {
                    me.update(cx, |_, cx| cx.notify()).ok();
                }
            });
        }
        let zoom = self.zoom_now();
        let scale = zoom * PX_PER_PT * window.scale_factor();
        if (scale - self.scale).abs() > f32::EPSILON {
            self.rescale(scale, window);
        }

        let body = match &self.state {
            State::Loading(doing) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.text_muted)
                .child(match doing {
                    Some(doing) => format!("{doing}…"),
                    None => "Loading…".to_owned(),
                })
                .into_any_element(),
            State::Failed(reason) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.))
                .text_color(palette.danger)
                .child(reason.clone())
                .into_any_element(),
            State::Ready(document) => {
                let sizes: Vec<(f32, f32)> = document
                    .points
                    .iter()
                    .map(|points| page_size(*points, zoom))
                    .collect();
                // Nothing is drawn before the width to fit is known: it would be thrown away.
                if !self.fit || self.stage > 0.0 {
                    self.load_visible(&sizes, window, cx);
                }
                self.pages_column(&sizes, &palette).into_any_element()
            }
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.toolbar(cx, &palette))
            .when_some(self.note.clone(), |column, note| {
                column.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.danger)
                        .child(note),
                )
            })
            .child(body)
    }
}

impl PdfPages {
    /// Ask for the pages in and near the window, and let go of the ones
    /// far from it.
    fn load_visible(&mut self, sizes: &[(f32, f32)], window: &mut Window, cx: &mut Context<Self>) {
        let heights: Vec<f32> = sizes.iter().map(|size| size.1).collect();
        let top = (-f32::from(self.scroll.offset().y)).max(0.0);
        let height = f32::from(window.viewport_size().height);
        let wanted = visible_pages(&heights, top, height, height);
        let kept = visible_pages(&heights, top, height, 2.0 * height);
        let far: Vec<usize> = self
            .images
            .keys()
            .filter(|index| !kept.contains(index))
            .copied()
            .collect();
        for index in far {
            if let Some(picture) = self.images.remove(&index) {
                let _ = window.drop_image(picture);
            }
        }
        for index in wanted {
            if !self.images.contains_key(&index) && !self.pending.contains(&index) {
                self.request(index, cx);
            }
        }
    }

    /// The pages in a column, each as its picture or, until it is drawn, as
    /// a blank of the same size.
    fn pages_column(&self, sizes: &[(f32, f32)], palette: &Palette) -> Stateful<gpui_kit::Div> {
        // The column is as wide as the widest page, or the view when that is wider: a page
        // wider than the view scrolls sideways in its own stage and never runs under the panel.
        let widest = sizes.iter().map(|(width, _)| *width).fold(0.0, f32::max);
        let mut column = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(PAGE_GAP))
            .py(px(PAGE_GAP))
            .min_w_full()
            .w(px(widest));
        for (index, (width, height)) in sizes.iter().enumerate() {
            // A sheet of paper, drawn as a blank until its picture comes.
            let mut sheet = div()
                .w(px(*width))
                .h(px(*height))
                .flex_none()
                .overflow_hidden()
                .bg(palette.bg_elev)
                .shadow(palette.shadow());
            if let Some(picture) = self.images.get(&index) {
                sheet = sheet.child(img(picture.clone()).size_full());
            }
            column = column.child(sheet);
        }
        div()
            .id("pdf-pages")
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .bg(palette.bg_sidebar)
            .child(column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_drawn_at_96_dpi_times_the_zoom() {
        let (width, height) = page_size((612.0, 792.0), 1.0);
        assert!((width - 816.0).abs() < 1e-3);
        assert!((height - 1056.0).abs() < 1e-3);
        assert!((page_size((612.0, 792.0), 0.5).0 - 408.0).abs() < 1e-3);
    }

    #[test]
    fn a_page_is_fitted_to_the_width_of_the_view_within_bounds() {
        // A slide 960 points wide in a view of 672 pixels: half size, less the gaps.
        assert!((fit_zoom(960.0, 672.0) - 0.5).abs() < 1e-4);
        assert_eq!(fit_zoom(612.0, 100.0), 0.25);
        assert_eq!(fit_zoom(100.0, 4000.0), 3.0);
        // From a fitted zoom the buttons step to the next level, not past it.
        assert_eq!(zoom_in(0.67), 0.75);
        assert_eq!(zoom_out(0.67), 0.5);
    }

    #[test]
    fn zoom_steps_through_the_levels_and_stops_at_the_ends() {
        assert_eq!(zoom_in(1.0), 1.25);
        assert_eq!(zoom_out(1.0), 0.75);
        assert_eq!(zoom_in(3.0), 3.0);
        assert_eq!(zoom_out(0.5), 0.5);
    }

    #[test]
    fn only_the_pages_near_the_window_are_wanted() {
        // Three pages of 100 px: their tops are at 16, 132 and 248.
        let heights = [100.0, 100.0, 100.0];
        assert_eq!(visible_pages(&heights, 0.0, 100.0, 0.0), 0..1);
        assert_eq!(visible_pages(&heights, 120.0, 100.0, 0.0), 1..2);
        assert_eq!(visible_pages(&heights, 0.0, 100.0, 200.0), 0..3);
        // Past the end, nothing shows.
        assert_eq!(visible_pages(&heights, 1000.0, 100.0, 0.0), 0..0);
    }
}
