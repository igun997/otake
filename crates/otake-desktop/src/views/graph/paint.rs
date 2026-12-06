//! Draws the graph onto its canvas: links, then each note with its label,
//! the way the web canvas does (same sizes, same dimming, same labels).

use std::time::Instant;

use gpui_kit::prelude::*;
use gpui_kit::{
    font, point, px, quad, size, transparent_black, App, BorderStyle, Bounds, CursorStyle, Hitbox,
    Hsla, PathBuilder, Pixels, Point, SharedString, TextAlign, TextRun, Window,
};

use super::scene::Scene;
use crate::theme::{Palette, FONT_UI};

/// Labels show from this zoom on; below it only the hovered note is labelled.
const LABEL_MIN_ZOOM: f64 = 0.6;
const LABEL_SIZE: f32 = 12.0;
const LABEL_LINE: f32 = 16.0;
/// Notes further off the canvas than this are not drawn: their labels reach right.
const CULL_MARGIN: f64 = 300.0;
/// Notes that are not lit (not hovered, not a neighbour of it) are drawn at this opacity.
const DIM: f32 = 0.25;
/// The spinner's turn, as in the web UI.
const SPIN_SECONDS: f32 = 0.8;
const SPIN_SIZE: f32 = 12.0;
const SPIN_STROKE: f32 = 2.0;

/// A graph point as a point on the window.
fn window_point(scene: &Scene, world: (f64, f64)) -> Point<Pixels> {
    let (x, y) = scene.to_local(world);
    point(
        px((scene.origin.0 + x) as f32),
        px((scene.origin.1 + y) as f32),
    )
}

/// The canvas cursor: a hand over a note, open hand elsewhere.
pub fn set_cursor(scene: &Scene, hitbox: &Hitbox, window: &mut Window) {
    let style = if scene.hovered.is_some() {
        CursorStyle::PointingHand
    } else {
        CursorStyle::OpenHand
    };
    window.set_cursor_style(style, hitbox);
}

pub fn paint(scene: &Scene, palette: &Palette, window: &mut Window, cx: &mut App) {
    paint_links(scene, palette, window);
    paint_nodes(scene, palette, window, cx);
}

/// Links are painted in chunks of this many per path. A path is binned on
/// a grid sized for its whole extent, so one path for thousands of links
/// lists every link in many cells and costs far more than several small ones.
const LINKS_PER_PATH: usize = 48;

/// Four batches: normal and hovered links, each solid and dashed (embeds).
/// The hovered ones go last so that they show on top.
fn paint_links(scene: &Scene, palette: &Palette, window: &mut Window) {
    let (width, height) = scene.size;
    let bodies = scene.sim.bodies();
    // A link with both ends off the canvas is not drawn.
    let on_canvas = |i: usize| {
        let (x, y) = scene.to_local((bodies[i].x, bodies[i].y));
        x >= -CULL_MARGIN
            && x <= width + CULL_MARGIN
            && y >= -CULL_MARGIN
            && y <= height + CULL_MARGIN
    };
    for hot in [false, true] {
        for embed in [false, true] {
            let stroke = if hot { px(1.5) } else { px(1.) };
            let color = if hot {
                palette.graph_edge_hot
            } else {
                palette.graph_edge
            };
            let new_path = || {
                let path = PathBuilder::stroke(stroke);
                if embed {
                    path.dash_array(&[px(4.), px(3.)])
                } else {
                    path
                }
            };
            let mut path = None;
            let mut in_path = 0;
            for link in &scene.links {
                if link.embed != embed || scene.is_hot(link) != hot {
                    continue;
                }
                if !on_canvas(link.source) && !on_canvas(link.target) {
                    continue;
                }
                let (source, target) = (bodies[link.source], bodies[link.target]);
                let builder = path.get_or_insert_with(new_path);
                builder.move_to(window_point(scene, (source.x, source.y)));
                builder.line_to(window_point(scene, (target.x, target.y)));
                in_path += 1;
                if in_path == LINKS_PER_PATH {
                    paint_built(path.take(), color, window);
                    in_path = 0;
                }
            }
            paint_built(path, color, window);
        }
    }
}

fn paint_built(builder: Option<PathBuilder>, color: Hsla, window: &mut Window) {
    if let Some(Ok(path)) = builder.map(PathBuilder::build) {
        window.paint_path(path, color);
    }
}

fn paint_nodes(scene: &Scene, palette: &Palette, window: &mut Window, cx: &mut App) {
    let (width, height) = scene.size;
    let font = font(FONT_UI);
    let bodies = scene.sim.bodies();
    for (i, node) in scene.nodes.iter().enumerate() {
        let body = bodies[i];
        let (x, y) = scene.to_local((body.x, body.y));
        if x < -CULL_MARGIN
            || x > width + CULL_MARGIN
            || y < -CULL_MARGIN
            || y > height + CULL_MARGIN
        {
            continue;
        }
        let alpha = if scene.is_lit(i) { 1.0 } else { DIM };
        let r = node.radius() * scene.view.scale;
        let centre = window_point(scene, (body.x, body.y));
        let bounds = Bounds::new(
            point(centre.x - px(r as f32), centre.y - px(r as f32)),
            size(px((2.0 * r) as f32), px((2.0 * r) as f32)),
        );
        // A note that exists is filled; a link to a missing one is a dashed ring.
        if node.exists {
            let fill = if node.note {
                palette.graph_note
            } else {
                palette.graph_attach
            };
            window.paint_quad(quad(
                bounds,
                px(r as f32),
                fill.opacity(alpha),
                px(0.),
                transparent_black(),
                BorderStyle::Solid,
            ));
        } else {
            window.paint_quad(quad(
                bounds,
                px(r as f32),
                palette.bg.opacity(alpha),
                px(1.5),
                palette.graph_missing.opacity(alpha),
                BorderStyle::Dashed,
            ));
        }

        if scene.view.scale > LABEL_MIN_ZOOM || scene.hovered == Some(i) {
            let text: SharedString = node.title.clone();
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color: palette.text_muted.opacity(alpha),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window
                .text_system()
                .shape_line(text, px(LABEL_SIZE), &[run], None);
            let origin = point(
                centre.x + px(r as f32 + 3.0),
                centre.y - px(LABEL_LINE / 2.0),
            );
            // A label that cannot be drawn is simply left out.
            let _ = line.paint(origin, px(LABEL_LINE), TextAlign::Left, None, window, cx);
        }
    }
}

/// The spinner of the loading status: a 12 px ring with a quarter in the accent colour,
/// turning once every 0.8 s from `started`.
pub fn spinner(started: Instant, palette: &Palette) -> impl IntoElement {
    let track = palette.border_strong;
    let arc = palette.accent;
    gpui_kit::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.request_animation_frame();
            let (ox, oy) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let centre = (ox + SPIN_SIZE / 2.0, oy + SPIN_SIZE / 2.0);
            let radius = SPIN_SIZE / 2.0 - SPIN_STROKE / 2.0;
            let turn = (started.elapsed().as_secs_f32() / SPIN_SECONDS).fract();
            let top = -std::f32::consts::FRAC_PI_2 + turn * std::f32::consts::TAU;
            let ring = |from: f32, to: f32, steps: usize| {
                let mut path = PathBuilder::stroke(px(SPIN_STROKE));
                for step in 0..=steps {
                    let angle = from + (to - from) * step as f32 / steps as f32;
                    let p = point(
                        px(centre.0 + radius * angle.cos()),
                        px(centre.1 + radius * angle.sin()),
                    );
                    if step == 0 {
                        path.move_to(p);
                    } else {
                        path.line_to(p);
                    }
                }
                path.build().ok()
            };
            if let Some(path) = ring(0.0, std::f32::consts::TAU, 48) {
                window.paint_path(path, track);
            }
            let quarter = std::f32::consts::FRAC_PI_4;
            if let Some(path) = ring(top - quarter, top + quarter, 12) {
                window.paint_path(path, arc);
            }
        },
    )
    .size(px(SPIN_SIZE))
    .flex_none()
}
