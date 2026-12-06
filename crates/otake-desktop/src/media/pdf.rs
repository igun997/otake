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
    Loading,
    Ready(Document),
    Failed(String),
}

/// A PDF file as a column of pages, with the zoom buttons above it.
pub struct PdfPages {
    workspace: Entity<Workspace>,
    path: String,
    state: State,
    zoom: f32,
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
        cx.new(|cx| {
            let mut pages = PdfPages {
                workspace,
                path,
                state: State::Loading,
                zoom: 1.0,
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

    /// Read the file from the API, and parse it off the UI thread.
    fn fetch(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let call = workspace.api().raw(workspace.id(), &self.path);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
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
        let name = crate::paths::basename(&self.path).to_owned();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            // The copy is written as it arrives, so a large file is not held in memory.
            let note = match external::viewer_copy(&name) {
                Ok(copy) => match api.save_raw(&id, &path, copy.clone()).await {
                    Ok(_) => cx
                        .background_spawn(async move { external::open_in_system_viewer(&copy) })
                        .await
                        .err()
                        .map(|e| format!("The system viewer could not be started: {e}")),
                    Err(e) => Some(e.message),
                },
                Err(e) => Some(format!("The file could not be copied: {e}")),
            };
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
        cx.notify();
    }

    fn toolbar(&self, cx: &mut Context<Self>, palette: &Palette) -> impl IntoElement {
        let zoom_label = format!("{:.0}%", self.zoom * 100.0);
        let zoom_out_to = zoom_out(self.zoom);
        let zoom_in_to = zoom_in(self.zoom);
        div()
            .h(px(36.))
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
                    ),
            )
            .child(
                div()
                    .id("pdf-open-external")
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
    }
}

impl Render for PdfPages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let scale = self.zoom * PX_PER_PT * window.scale_factor();
        if (scale - self.scale).abs() > f32::EPSILON {
            self.rescale(scale, window);
        }

        let body = match &self.state {
            State::Loading => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(palette.text_muted)
                .child("Loading…")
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
                    .map(|points| page_size(*points, self.zoom))
                    .collect();
                self.load_visible(&sizes, window, cx);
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
