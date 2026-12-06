//! Mermaid diagrams: each one is drawn in the background, once per source and
//! colour scheme, and shown in a figure with a bordered box and an action bar.
//! A diagram wider than the page is shrunk to it; Expand opens it in a dialog
//! to zoom and pan, as the web does.

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    canvas, div, img, px, AnyElement, App, AsyncApp, Bounds, ClickEvent, ClipboardItem, Context,
    CursorStyle, FocusHandle, FontWeight, Hsla, Image, ImageFormat, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, WeakEntity, Window,
};

use crate::assets::IconName;
use crate::markdown::diagram::{self, Colors};
use crate::media::external;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, Modal, ModalSize, ToastKind};

use super::blocks::mono_style;
use super::{Pass, Reader, Slot};

/// A diagram drawn: its SVG, and the size its viewBox gives, in px (0 when unknown).
pub(super) struct Diagram {
    image: Arc<Image>,
    width: f32,
    height: f32,
}

/// What the figure takes off the page width: its border and the padding of the box.
const FIGURE_INSET: f32 = 34.;

/// The zoom limits and steps of the diagram dialog, as `DiagramDialog.svelte` has them.
const MIN_SCALE: f32 = 0.1;
const MAX_SCALE: f32 = 8.;
const FIT_MAX_SCALE: f32 = 2.;
const PAN_STEP: f32 = 40.;

/// The scale that shows a drawing of `natural` px in `available` px: it shrinks
/// to fit and never grows past its own size. Without a size, it is 1.
pub(super) fn fit_scale(natural: f32, available: f32) -> f32 {
    if natural <= 0. || available <= 0. {
        return 1.;
    }
    (available / natural).min(1.)
}

/// The key of a diagram in the cache: its source, drawn for one colour scheme.
fn diagram_key(source: &str, dark: bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    dark.hash(&mut hasher);
    source.hash(&mut hasher);
    hasher.finish()
}

/// A colour as CSS writes it: hex when opaque, `rgba()` otherwise.
fn css(color: Hsla) -> String {
    let rgba = color.to_rgb();
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    let (r, g, b) = (channel(rgba.r), channel(rgba.g), channel(rgba.b));
    if rgba.a >= 1. {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("rgba({r}, {g}, {b}, {:.3})", rgba.a)
    }
}

/// The theme's colours as the web's Mermaid configuration reads them.
fn colors(palette: &Palette) -> Colors {
    Colors {
        background: css(palette.bg),
        surface: css(palette.bg_sidebar),
        hover: css(palette.bg_hover),
        border: css(palette.border),
        border_strong: css(palette.border_strong),
        text: css(palette.text),
        muted: css(palette.text_muted),
        faint: css(palette.text_faint),
        accent: css(palette.accent),
        accent_strong: css(palette.accent_strong),
        accent_contrast: css(palette.accent_contrast),
        warn: css(palette.warn),
        ok: css(palette.ok),
        danger: css(palette.danger),
        graph_attach: css(palette.graph_attach),
        font: format!("{}, sans-serif", theme::FONT_UI),
    }
}

/// A diagram in the large view: zoom, pan and fit, as the web's diagram dialog.
pub(super) struct Viewer {
    image: Arc<Image>,
    width: f32,
    height: f32,
    /// The height of the dialog's body, in px.
    frame: f32,
    scale: f32,
    /// Where the drawing's top left corner sits in the viewport.
    x: f32,
    y: f32,
    /// The pointer and the drawing's place when a drag began.
    drag: Option<(Point<Pixels>, f32, f32)>,
    /// The viewport's bounds from the last paint.
    viewport: Rc<Cell<Bounds<Pixels>>>,
    fitted: bool,
    focus: FocusHandle,
}

impl Viewer {
    fn new(image: Arc<Image>, width: f32, height: f32, frame: f32, cx: &mut App) -> Viewer {
        Viewer {
            image,
            width,
            height,
            frame,
            scale: 1.,
            x: 0.,
            y: 0.,
            drag: None,
            viewport: Rc::new(Cell::new(Bounds::default())),
            fitted: false,
            focus: cx.focus_handle(),
        }
    }

    /// Shows the whole diagram, centred; a small one grows, up to twice its size.
    /// Does nothing until the viewport has been painted.
    fn fit(&mut self) {
        let viewport = self.viewport.get();
        let (vw, vh) = (
            f32::from(viewport.size.width),
            f32::from(viewport.size.height),
        );
        if self.width <= 0. || self.height <= 0. || vw <= 0. || vh <= 0. {
            return;
        }
        self.scale = (vw / self.width).min(vh / self.height).min(FIT_MAX_SCALE);
        self.x = (vw - self.width * self.scale) / 2.;
        self.y = (vh - self.height * self.scale) / 2.;
        self.fitted = true;
    }

    /// Zooms by `factor`, keeping the viewport point (`at_x`, `at_y`) in place.
    fn zoom_at(&mut self, at_x: f32, at_y: f32, factor: f32) {
        let next = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        let ratio = next / self.scale;
        self.x = at_x - (at_x - self.x) * ratio;
        self.y = at_y - (at_y - self.y) * ratio;
        self.scale = next;
    }

    fn zoom_centre(&mut self, factor: f32) {
        let size = self.viewport.get().size;
        self.zoom_at(
            f32::from(size.width) / 2.,
            f32::from(size.height) / 2.,
            factor,
        );
    }

    /// The keys of the dialog: + and - zoom, 0 fits, the arrows pan. Answers
    /// whether the key was one of them.
    fn key(&mut self, key: &str) -> bool {
        match key {
            "+" | "=" => self.zoom_centre(1.25),
            "-" | "_" => self.zoom_centre(0.8),
            "0" => self.fit(),
            "left" => self.x += PAN_STEP,
            "right" => self.x -= PAN_STEP,
            "up" => self.y += PAN_STEP,
            "down" => self.y -= PAN_STEP,
            _ => return false,
        }
        true
    }
}

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        if !self.fitted {
            self.fit();
        }
        let percent = (self.scale * 100.).round() as i32;
        let dragging = self.drag.is_some();
        let measured = self.viewport.clone();
        let picture = img(self.image.clone());
        let picture = if self.height > 0. {
            picture
                .w(px(self.width * self.scale))
                .h(px(self.height * self.scale))
        } else {
            picture.w(px(self.width * self.scale))
        };
        let viewport = div()
            .id("diagram-viewport")
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(palette.bg)
            .cursor(if dragging {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.drag = Some((event.position, this.x, this.y));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some((start, x, y)) = this.drag {
                    this.x = x + f32::from(event.position.x - start.x);
                    this.y = y + f32::from(event.position.y - start.y);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let origin = this.viewport.get().origin;
                let local = event.position - origin;
                let dy = f32::from(event.delta.pixel_delta(px(20.)).y);
                // A wheel step up zooms in, as the web's wheel listener does (about 15 % a notch).
                this.zoom_at(f32::from(local.x), f32::from(local.y), (dy * 0.0025).exp());
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.key(event.keystroke.key.as_str()) {
                    cx.notify();
                }
            }))
            .child(
                canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(px(self.x))
                    .top(px(self.y))
                    .child(picture),
            );
        let zoom = div()
            .absolute()
            .top(px(12.))
            .left(px(12.))
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(4.))
            .rounded(theme::RADIUS)
            .bg(palette.bg_elev)
            .child(
                ui::icon_button(
                    "diagram-zoom-out",
                    IconName::ZoomOut,
                    "Zoom out (-)",
                    px(28.),
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.zoom_centre(0.8);
                    cx.notify();
                })),
            )
            .child(
                div()
                    .min_w(px(48.))
                    .text_center()
                    .text_size(px(12.))
                    .text_color(palette.text_muted)
                    .child(format!("{percent}%")),
            )
            .child(
                ui::icon_button(
                    "diagram-zoom-in",
                    IconName::ZoomIn,
                    "Zoom in (+)",
                    px(28.),
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.zoom_centre(1.25);
                    cx.notify();
                })),
            )
            .child(
                ui::icon_button(
                    "diagram-fit",
                    IconName::RotateCcw,
                    "Fit to view (0)",
                    px(28.),
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.fit();
                    cx.notify();
                })),
            );
        div()
            .relative()
            .w_full()
            .h(px(self.frame))
            .flex()
            .flex_col()
            .child(viewport)
            .child(zoom)
    }
}

impl Reader {
    /// Starts drawing a diagram that is not drawn yet. Each source is drawn once.
    pub(super) fn request_diagram(&mut self, source: &str, cx: &mut Context<Self>) {
        let key = diagram_key(source, cx.palette().dark);
        if self.diagrams.contains_key(&key) {
            return;
        }
        self.diagrams.insert(key, Slot::Loading);
        let colors = colors(cx.palette());
        let source = source.to_owned();
        let drawing = cx.background_spawn(async move {
            let drawn = diagram::render(&source, &colors)?;
            Ok::<_, String>(Diagram {
                image: Arc::new(Image::from_bytes(ImageFormat::Svg, drawn.svg.into_bytes())),
                width: drawn.width,
                height: drawn.height,
            })
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = drawing.await;
            this.update(cx, |this, cx| {
                let slot = match answer {
                    Ok(diagram) => Slot::Ready(diagram),
                    Err(message) => Slot::Failed(message),
                };
                this.diagrams.insert(key, slot);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A diagram as its figure: the drawing, or the pending line, or the error
    /// with the source, and the action bar that shows on hover.
    pub(super) fn diagram(
        &self,
        source: &str,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = diagram_key(source, pass.palette.dark);
        let body = match self.diagrams.get(&key) {
            Some(Slot::Ready(diagram)) => {
                let scale = fit_scale(diagram.width, pass.width - FIGURE_INSET);
                let mut picture = img(diagram.image.clone());
                if diagram.width > 0. {
                    picture = picture.w(px(diagram.width * scale));
                    if diagram.height > 0. {
                        picture = picture.h(px(diagram.height * scale));
                    }
                }
                div()
                    .id(pass.next_id())
                    .min_h(px(96.))
                    .p(px(16.))
                    .flex()
                    .justify_center()
                    .child(picture)
                    .into_any_element()
            }
            Some(Slot::Failed(message)) => self.diagram_error(source, message, pass),
            Some(Slot::Loading) | None => div()
                .h(px(64.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme::TEXT_UI)
                .text_color(pass.palette.text_muted)
                .child("Rendering diagram…")
                .into_any_element(),
        };
        let group = format!("diagram-{key}");
        let mut figure = div()
            .group(group.clone())
            .relative()
            .w_full()
            .mt(px(8.))
            .mb(px(16.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(pass.palette.border)
            .child(body);
        if let Some(Slot::Ready(diagram)) = self.diagrams.get(&key) {
            figure = figure.child(self.diagram_toolbar(source, diagram, &group, pass, cx));
        } else if let Some(Slot::Failed(_)) = self.diagrams.get(&key) {
            figure = figure.child(self.diagram_toolbar_source(source, &group, pass, cx));
        }
        figure.into_any_element()
    }

    /// The actions of a drawn diagram, shown on hover: expand it to a dialog,
    /// copy its source, download its SVG.
    fn diagram_toolbar(
        &self,
        source: &str,
        diagram: &Diagram,
        group: &str,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let image = diagram.image.clone();
        let (width, height) = (diagram.width, diagram.height);
        let expand_id = pass.next_id();
        let expand = div()
            .id(expand_id)
            .w(px(24.))
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS_SM)
            .cursor_pointer()
            .hover(|style| style.bg(pass.palette.bg_hover))
            .on_click(move |_, window, cx| {
                let frame = (f32::from(window.viewport_size().height) * 0.72).min(720.);
                let viewer = cx.new(|cx| Viewer::new(image.clone(), width, height, frame, cx));
                let focus = viewer.read(cx).focus.clone();
                // The viewport is measured by the first paint: fit once that has happened.
                let weak = viewer.downgrade();
                cx.spawn(async move |cx: &mut AsyncApp| {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    weak.update(cx, |viewer, cx| {
                        viewer.fit();
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                ui::open_modal(
                    window,
                    cx,
                    Modal::new("Diagram")
                        .size(ModalSize::Large)
                        .focus(focus)
                        .body(viewer),
                );
            })
            .child(ui::icon(IconName::Maximize2, px(15.), pass.palette.icon));
        let mut bar = div()
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .flex()
            .gap(px(2.))
            .p(px(2.))
            .rounded(theme::RADIUS)
            .bg(pass.palette.bg_elev)
            .opacity(0.)
            .group_hover(group.to_owned(), |style| style.opacity(1.))
            .child(expand);
        bar = bar.child(self.diagram_copy(source, pass, cx));
        let svg = diagram.image.bytes().to_vec();
        let download_id = pass.next_id();
        let download = div()
            .id(download_id)
            .w(px(24.))
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS_SM)
            .cursor_pointer()
            .hover(|style| style.bg(pass.palette.bg_hover))
            .on_click(
                move |_, window, cx| match external::download("diagram.svg", &svg) {
                    Ok(path) => ui::show_toast(
                        window,
                        cx,
                        ToastKind::Ok,
                        format!("Saved {}", path.display()),
                    ),
                    Err(error) => ui::show_toast(
                        window,
                        cx,
                        ToastKind::Error,
                        format!("The diagram could not be saved: {error}"),
                    ),
                },
            )
            .child(ui::icon(IconName::Download, px(15.), pass.palette.icon));
        bar.child(download).into_any_element()
    }

    /// The copy button, which copies the diagram's source.
    fn diagram_copy(&self, source: &str, pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        let _ = cx;
        let source = source.to_owned();
        let id = pass.next_id();
        div()
            .id(id)
            .w(px(24.))
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS_SM)
            .cursor_pointer()
            .hover(|style| style.bg(pass.palette.bg_hover))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(source.clone()));
            })
            .child(ui::icon(IconName::Copy, px(15.), pass.palette.icon))
            .into_any_element()
    }

    /// The action bar of a diagram that failed: only the copy of its source.
    fn diagram_toolbar_source(
        &self,
        source: &str,
        group: &str,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .p(px(2.))
            .rounded(theme::RADIUS)
            .bg(pass.palette.bg_elev)
            .opacity(0.)
            .group_hover(group.to_owned(), |style| style.opacity(1.))
            .child(self.diagram_copy(source, pass, cx))
            .into_any_element()
    }

    /// The error box: the renderer's message and the source, as text.
    fn diagram_error(&self, source: &str, message: &str, pass: &mut Pass) -> AnyElement {
        let palette = pass.palette.clone();
        let id = pass.next_id();
        let source_id = pass.next_id();
        let source_box = div()
            .id(source_id)
            .max_h(px(160.))
            .px(px(8.))
            .py(px(6.))
            .rounded(theme::RADIUS_SM)
            .bg(palette.bg_code)
            .overflow_y_scroll()
            .child(self.run(source, mono_style(px(14.), px(21.)), pass));
        div()
            .id(id)
            .m(px(8.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(theme::RADIUS)
            .bg(palette.danger_soft)
            .text_size(theme::TEXT_UI)
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.danger)
                    .child("Diagram could not be rendered"),
            )
            .child(self.plain(message, pass))
            .child(source_box)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_diagram_shrinks_to_the_page_and_a_narrow_one_keeps_its_size() {
        assert_eq!(fit_scale(1000., 500.), 0.5);
        assert_eq!(fit_scale(200., 500.), 1.);
        assert_eq!(fit_scale(1000., 0.), 1.);
        assert_eq!(fit_scale(0., 500.), 1.);
    }
}
