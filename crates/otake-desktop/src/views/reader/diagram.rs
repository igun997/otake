//! Mermaid diagrams: each one is drawn in the background, once per source and
//! colour scheme, and shown in a figure with a bordered box and an action bar.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, img, px, relative, AnyElement, AsyncApp, ClipboardItem, Context, FontWeight, Hsla, Image,
    ImageFormat, ObjectFit, WeakEntity,
};

use crate::assets::IconName;
use crate::markdown::diagram::{self, Colors};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui;

use super::blocks::mono_style;
use super::{Pass, Reader, Slot};

/// A diagram drawn: its SVG, and the width it wants, in px. A figure shows it
/// at that width when the column has room, and shrinks it to 60% at most, then
/// scrolls sideways, as the web's Mermaid figure does.
pub(super) struct Diagram {
    image: Arc<Image>,
    width: f32,
}

/// The narrowest a diagram shrinks to, as a share of its own width.
const MIN_SCALE: f32 = 0.6;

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
                let mut picture = img(diagram.image.clone())
                    .object_fit(ObjectFit::Contain)
                    .max_w(relative(1.));
                if diagram.width > 0. {
                    picture = picture
                        .w(px(diagram.width))
                        .min_w(px(diagram.width * MIN_SCALE));
                }
                div()
                    .id(pass.next_id())
                    .min_h(px(96.))
                    .p(px(16.))
                    .flex()
                    .justify_center()
                    .overflow_x_scroll()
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
        if matches!(
            self.diagrams.get(&key),
            Some(Slot::Ready(_)) | Some(Slot::Failed(_))
        ) {
            figure = figure.child(self.diagram_toolbar(source, &group, pass, cx));
        }
        figure.into_any_element()
    }

    /// The actions of a diagram: copy its source. Shown on hover.
    fn diagram_toolbar(
        &self,
        source: &str,
        group: &str,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let source = source.to_owned();
        let id = pass.next_id();
        let copy = div()
            .id(id)
            .w(px(24.))
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS_SM)
            .cursor_pointer()
            .hover(|style| style.bg(pass.palette.bg_hover))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(source.clone()));
            }))
            .child(ui::icon(IconName::Copy, px(15.), pass.palette.icon));
        div()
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
            .child(copy)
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
