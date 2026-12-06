//! Parts that show a state: chips, notices, banners, the spinner, the hint bar
//! of a finder, shortcut text and empty states. From `.chip`, `.notice`,
//! `.spinner`, `.banner` in the web UI and the hint bars of its dialogs.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{
    canvas, div, point, px, Animation, AnimationElement, AnimationExt as _, App, Div, Hsla,
    PathBuilder, Pixels, SharedString,
};

use super::icon;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};

/// The meaning of a chip, notice or banner. `Neutral` is the default; the
/// others tint the text and the soft background.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Neutral,
    Accent,
    Ok,
    Warn,
    Danger,
}

impl Tone {
    /// The text color and the soft background of the tone.
    fn colors(self, p: &Palette) -> (Hsla, Hsla) {
        match self {
            Tone::Neutral => (p.text_muted, p.bg_tag),
            Tone::Accent => (p.accent_text, p.accent_soft),
            Tone::Ok => (p.ok, p.ok_soft),
            Tone::Warn => (p.warn, p.warn_soft),
            Tone::Danger => (p.danger, p.danger_soft),
        }
    }

    /// The color of a line or icon that shows the tone.
    fn strong(self, p: &Palette) -> Hsla {
        match self {
            Tone::Neutral => p.text_muted,
            Tone::Accent => p.accent_text,
            Tone::Ok => p.ok,
            Tone::Warn => p.warn,
            Tone::Danger => p.danger,
        }
    }
}

/// A short status or label, 20 px high, 12 px medium.
pub fn chip(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    let p = cx.palette();
    let (fg, bg) = tone.colors(p);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(20.))
        .px(px(6.))
        .rounded(theme::RADIUS_SM)
        .bg(bg)
        .text_color(fg)
        .text_size(theme::TEXT_SMALL)
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(text.into())
}

/// A quiet block of text, with an optional leading icon. A neutral notice
/// sits on the callout background; the other tones tint it.
pub fn notice(
    text: impl Into<SharedString>,
    tone: Tone,
    icon_name: Option<IconName>,
    cx: &App,
) -> Div {
    let p = cx.palette();
    let bg = if tone == Tone::Neutral {
        p.bg_callout
    } else {
        tone.colors(p).1
    };
    let mut block = div()
        .flex()
        .items_start()
        .gap(px(8.))
        .min_w_0()
        .px(px(12.))
        .py(px(10.))
        .rounded(theme::RADIUS)
        .bg(bg)
        .text_color(p.text)
        .text_size(theme::TEXT_UI)
        .line_height(px(21.));
    if let Some(name) = icon_name {
        block = block.child(icon(name, px(16.), tone.strong(p)).mt(px(3.)));
    }
    block.child(div().flex_1().min_w_0().child(text.into()))
}

/// A row across the top of a page for a state that needs attention (a
/// workspace that cannot be reached, a sync that failed). Its bottom line
/// takes the tone; the caller adds the content as children.
pub fn banner(tone: Tone, cx: &App) -> Div {
    let p = cx.palette();
    let line = match tone {
        Tone::Neutral => p.border,
        other => other.strong(p),
    };
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .py(px(8.))
        .border_b_1()
        .border_color(line)
        .bg(p.bg_sidebar)
        .text_size(theme::TEXT_UI)
}

/// The spinner of a waiting control: the web UI's ring, a 2 px circle with its top
/// quarter in `color`, turning once every 0.8 s. The track is the color at a quarter
/// of its strength, since the caller gives one color only.
pub fn spinner(size: Pixels, color: Hsla) -> AnimationElement<Div> {
    div().flex_none().size(size).with_animation(
        "spinner",
        Animation::new(Duration::from_millis(800)).repeat(),
        move |el, turn| el.child(ring(color, turn)),
    )
}

/// One frame of the ring, turned by `turn` (0 to 1): the track, then the top quarter.
fn ring(color: Hsla, turn: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            const WIDTH: f32 = 2.;
            const STEPS: u32 = 48;
            let center = bounds.center();
            let radius = bounds.size.width.min(bounds.size.height) / 2. - px(WIDTH / 2.);
            let at = |angle: f32| {
                point(
                    center.x + radius * angle.cos(),
                    center.y + radius * angle.sin(),
                )
            };
            let mut track = PathBuilder::stroke(px(WIDTH));
            track.move_to(at(0.));
            for step in 1..=STEPS {
                track.line_to(at(TAU * step as f32 / STEPS as f32));
            }
            if let Ok(path) = track.build() {
                window.paint_path(path, color.opacity(0.25));
            }
            let start = -3. * FRAC_PI_4 + turn * TAU;
            let mut top = PathBuilder::stroke(px(WIDTH));
            top.move_to(at(start));
            for step in 1..=12 {
                top.line_to(at(start + FRAC_PI_2 * step as f32 / 12.));
            }
            if let Ok(path) = top.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size_full()
}

/// The keys a finder lists under its list: 32 px high, muted, on a hairline.
pub fn hint_bar(hints: &[&str], cx: &App) -> Div {
    let p = cx.palette();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(16.))
        .h(px(32.))
        .px(px(16.))
        .border_t_1()
        .border_color(p.border)
        .text_size(theme::TEXT_SMALL)
        .text_color(p.text_muted)
        .whitespace_nowrap()
        .children(hints.iter().map(|hint| div().child(hint.to_string())))
}

/// The text of a keyboard shortcut next to a command, 12 px muted.
pub fn shortcut(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(theme::TEXT_SMALL)
        .text_color(cx.palette().text_muted)
        .whitespace_nowrap()
        .child(text.into())
}

/// A page or a panel with nothing in it yet: a muted icon, a title and what
/// to do next. Add the action as a child after it.
pub fn empty_state(
    icon_name: IconName,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let p = cx.palette();
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p(px(24.))
        .text_center()
        .child(icon(icon_name, px(32.), p.icon).mb(px(8.)))
        .child(
            div()
                .text_size(theme::TEXT_PAGE)
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(px(480.))
                .text_size(theme::TEXT_UI)
                .text_color(p.text_muted)
                .child(detail.into()),
        )
}

/// The note that stands in an empty list: 12 px faint, in the list's own
/// padding.
pub fn empty_note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px(px(10.))
        .py(px(8.))
        .text_size(theme::TEXT_SMALL)
        .text_color(cx.palette().text_faint)
        .child(text.into())
}
