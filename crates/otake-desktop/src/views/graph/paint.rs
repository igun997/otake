//! Draws the graph onto its canvas: links, then each note with its label,
//! the way the web canvas does (same sizes, same dimming, same labels).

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
/// Notes and links further off the canvas than this are not drawn: their labels reach right.
const CULL_MARGIN: f64 = 300.0;
/// Notes that are not lit (not hovered, not a neighbour of it) are drawn at this opacity.
const DIM: f32 = 0.25;
/// Links are painted in chunks of this many per path. A path is binned on
/// a grid sized for its whole extent, so one path for thousands of links
/// lists every link in many cells and costs far more than several small ones.
const LINKS_PER_PATH: usize = 48;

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

/// Four batches: normal and hovered links, each solid and dashed (embeds).
/// The hovered ones go last so that they show on top.
fn paint_links(scene: &Scene, palette: &Palette, window: &mut Window) {
    let positions = &scene.positions;
    // A link is drawn when its segment reaches the canvas: both ends beyond
    // the same side leave it out.
    let off_canvas = |a: (f64, f64), b: (f64, f64)| {
        outside_canvas(scene.to_local(a), scene.to_local(b), scene.size)
    };
    let thinned = scene.thinned();
    for hot in [false, true] {
        if thinned && !hot {
            continue;
        }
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
                let (source, target) = (positions[link.source], positions[link.target]);
                if off_canvas(source, target) {
                    continue;
                }
                let builder = path.get_or_insert_with(new_path);
                builder.move_to(window_point(scene, source));
                builder.line_to(window_point(scene, target));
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
    let thinned = scene.thinned();
    let mut labels = scene.labels.borrow_mut();
    for (i, node) in scene.nodes.iter().enumerate() {
        let world = scene.positions[i];
        let (x, y) = scene.to_local(world);
        if x < -CULL_MARGIN
            || x > width + CULL_MARGIN
            || y < -CULL_MARGIN
            || y > height + CULL_MARGIN
        {
            continue;
        }
        let lit = scene.is_lit(i);
        let alpha = if lit { 1.0 } else { DIM };
        let r = node.radius() * scene.view.scale;
        let centre = window_point(scene, world);
        let bounds = Bounds::new(
            point(centre.x - px(r as f32), centre.y - px(r as f32)),
            size(px((2.0 * r) as f32), px((2.0 * r) as f32)),
        );
        // A note is filled in accent, an attachment in content-tertiary and a memory in warn; a
        // link to a missing note is a hollow ring.
        if node.exists {
            let fill = if node.memory {
                palette.graph_memory
            } else if node.note {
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

        if (scene.view.scale > LABEL_MIN_ZOOM && !thinned) || scene.hovered == Some(i) {
            let color = palette.text_muted.opacity(alpha);
            // Shaping a label is the costly part of a frame: each look is shaped
            // once and kept until the colours or the graph change.
            let slot = &mut labels[i][usize::from(!lit)];
            if slot.as_ref().is_none_or(|(shaped, _)| *shaped != color) {
                let text: SharedString = node.title.clone();
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window
                    .text_system()
                    .shape_line(text, px(LABEL_SIZE), &[run], None);
                *slot = Some((color, line));
            }
            if let Some((_, line)) = slot.as_ref() {
                let origin = point(
                    centre.x + px(r as f32 + 3.0),
                    centre.y - px(LABEL_LINE / 2.0),
                );
                // A label that cannot be drawn is simply left out.
                let _ = line.paint(origin, px(LABEL_LINE), TextAlign::Left, None, window, cx);
            }
        }
    }
}

/// Whether the segment from `a` to `b` (canvas coordinates) lies beyond the
/// canvas by more than the margin: both ends past the same side.
fn outside_canvas(a: (f64, f64), b: (f64, f64), (width, height): (f64, f64)) -> bool {
    let m = CULL_MARGIN;
    (a.0 < -m && b.0 < -m)
        || (a.0 > width + m && b.0 > width + m)
        || (a.1 < -m && b.1 < -m)
        || (a.1 > height + m && b.1 > height + m)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: (f64, f64) = (800.0, 600.0);

    #[test]
    fn a_link_with_an_end_on_the_canvas_is_drawn() {
        assert!(!outside_canvas((-2000.0, 10.0), (100.0, 10.0), CANVAS));
    }

    #[test]
    fn a_link_crossing_the_canvas_is_drawn_though_both_ends_are_off_it() {
        assert!(!outside_canvas((-2000.0, 300.0), (2000.0, 300.0), CANVAS));
    }

    #[test]
    fn a_link_wholly_past_one_side_is_left_out() {
        assert!(outside_canvas((-900.0, -10.0), (-1200.0, 500.0), CANVAS));
        assert!(outside_canvas((1200.0, 700.0), (1300.0, 1200.0), CANVAS));
    }

    #[test]
    fn the_margin_keeps_links_that_just_leave_the_canvas() {
        assert!(!outside_canvas((-250.0, 10.0), (-280.0, 20.0), CANVAS));
    }
}
