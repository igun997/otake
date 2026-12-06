//! One run of text as the reading view draws it: a paragraph, a heading, a
//! table cell, a code block. The whole run is one element, so that it is
//! selected, copied, double clicked and triple clicked as one text, and wraps
//! the way a text does. Links and tags are spans of the text: each is painted
//! in its own look, and a click on it is found by position.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui_kit::{
    fill, px, AnyElement, App, Bounds, CursorStyle, DispatchPhase, Element, ElementId, FontStyle,
    FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, IntoElement,
    LayoutId, MouseDownEvent, MouseUpEvent, Pixels, Point, SharedString, StrikethroughStyle,
    StyledText, Subscription, TextLayout, TextRun, TextStyleRefinement, UnderlineStyle, WeakEntity,
    Window,
};

use crate::markdown::Link;
use crate::theme;

use super::{Reader, ReaderEvent, Resolutions};

/// The look of a span of text, relative to the text style of the run.
#[derive(Clone, Copy, Default)]
pub(super) struct Look {
    pub bold: bool,
    pub italic: bool,
    /// A code font, where the run's own font is the text font.
    pub mono: bool,
    pub strike: bool,
    pub color: Option<Hsla>,
    pub background: Option<Hsla>,
    pub underline: Option<Hsla>,
}

/// What a click on a span does.
#[derive(Clone)]
pub(super) enum Click {
    Link(Link, Rc<Resolutions>),
    Tag(String),
}

/// A span of the run: its bytes, its look and what a click on it does.
#[derive(Clone)]
struct Segment {
    range: Range<usize>,
    look: Look,
    click: Option<Click>,
}

/// The text of a run, span by span, as it is built from the note.
#[derive(Default)]
pub(super) struct Runs {
    text: String,
    segments: Vec<Segment>,
}

impl Runs {
    pub fn push(&mut self, piece: &str, look: Look, click: Option<Click>) {
        if piece.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(piece);
        self.segments.push(Segment {
            range: start..self.text.len(),
            look,
            click,
        });
    }
}

/// The run as an element. Everything the paint needs is here; the text and
/// the spans are fixed once it is built.
pub(super) struct Passage {
    id: ElementId,
    text: SharedString,
    segments: Rc<[Segment]>,
    /// The text style the run is laid out in, for a code block's font and size.
    style: Option<TextStyleRefinement>,
    order: u64,
    selection: Hsla,
    /// Every run painted on the page, so that Select All can reach them.
    registry: Rc<RefCell<Vec<TextSelectionHandle>>>,
    reader: WeakEntity<Reader>,
}

/// What a run keeps between its layout and its paint.
pub(super) struct Laid {
    handle: TextSelectionHandle,
    styled: StyledText,
    /// The text the run painted as selected, which a copy takes.
    copied: Rc<RefCell<String>>,
}

/// What a run keeps across frames: its selection, and the text a copy takes from it.
struct Retained {
    handle: TextSelectionHandle,
    copied: Rc<RefCell<String>>,
    _refresh: Subscription,
}

impl Reader {
    /// The run as one element; `style` is laid out around it.
    pub(super) fn passage(
        &self,
        runs: Runs,
        style: Option<TextStyleRefinement>,
        pass: &mut super::Pass,
    ) -> AnyElement {
        Passage {
            id: pass.next_id(),
            text: runs.text.into(),
            segments: runs.segments.into(),
            style,
            order: pass.next_order(),
            selection: pass.palette.selection,
            registry: pass.selectable.clone(),
            reader: pass.reader.clone(),
        }
        .into_any_element()
    }
}

impl Passage {
    /// The position in `segments` of the span that holds byte `index`.
    fn segment_at(segments: &[Segment], index: usize) -> Option<usize> {
        segments
            .iter()
            .position(|segment| segment.range.contains(&index))
    }

    /// The runs of text in the style the run is drawn with.
    fn text_runs(&self, window: &Window) -> Vec<TextRun> {
        let base = window.text_style();
        self.segments
            .iter()
            .map(|segment| {
                let look = segment.look;
                let mut font = base.font();
                if look.mono {
                    font.family = theme::FONT_MONO.into();
                }
                if look.bold {
                    font.weight = FontWeight::SEMIBOLD;
                }
                if look.italic {
                    font.style = FontStyle::Italic;
                }
                TextRun {
                    len: segment.range.len(),
                    font,
                    color: look.color.unwrap_or(base.color),
                    // A span with a background is a chip, painted by `chips`.
                    background_color: None,
                    underline: look.underline.map(|color| UnderlineStyle {
                        thickness: px(1.),
                        color: Some(color),
                        wavy: false,
                    }),
                    strikethrough: look.strike.then_some(StrikethroughStyle {
                        thickness: px(1.),
                        color: None,
                    }),
                }
            })
            .collect()
    }

    /// The selection participant of this run, kept with the element, and the
    /// text it copies. The library's own copy text is empty for a run that is
    /// selected as a whole (Select All), so the copy comes from the paint.
    fn handle(
        &self,
        global_id: &GlobalElementId,
        window: &mut Window,
        cx: &mut App,
    ) -> (TextSelectionHandle, Rc<RefCell<String>>) {
        window.with_element_state(global_id, |retained: Option<Retained>, window| {
            let retained = retained.unwrap_or_else(|| {
                let handle = TextSelectionHandle::new(String::new(), cx);
                let copied = Rc::new(RefCell::new(String::new()));
                let text = copied.clone();
                handle.copy_with(move |_| text.borrow().clone(), cx);
                let refresh = handle.refresh_window_on_change(window, cx);
                Retained {
                    handle,
                    copied,
                    _refresh: refresh,
                }
            });
            ((retained.handle.clone(), retained.copied.clone()), retained)
        })
    }

    /// Makes the spans with a click a pointing hand, and follows a click that
    /// presses and releases on the same span.
    fn clicks(
        &self,
        global_id: &GlobalElementId,
        layout: &TextLayout,
        hitbox: &Hitbox,
        window: &mut Window,
    ) {
        if !self.segments.iter().any(|segment| segment.click.is_some()) {
            return;
        }
        let pressed: Rc<Cell<Option<usize>>> =
            window.with_element_state(global_id, |state: Option<Rc<Cell<Option<usize>>>>, _| {
                let state = state.unwrap_or_default();
                (state.clone(), state)
            });
        if hitbox.is_hovered(window) {
            if let Ok(index) = layout.index_for_position(window.mouse_position()) {
                let clickable = Self::segment_at(&self.segments, index)
                    .is_some_and(|span| self.segments[span].click.is_some());
                if clickable {
                    window.set_cursor_style(CursorStyle::PointingHand, hitbox);
                }
            }
        }
        window.on_mouse_event({
            let (layout, hitbox, pressed) = (layout.clone(), hitbox.clone(), pressed.clone());
            move |event: &MouseDownEvent, phase, window, _| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let index = hitbox
                    .is_hovered(window)
                    .then(|| layout.index_for_position(event.position).ok())
                    .flatten();
                pressed.set(index);
            }
        });
        window.on_mouse_event({
            let (layout, hitbox, segments, reader) = (
                layout.clone(),
                hitbox.clone(),
                self.segments.clone(),
                self.reader.clone(),
            );
            move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                    return;
                }
                let Some(down) = pressed.take() else {
                    return;
                };
                let Ok(up) = layout.index_for_position(event.position) else {
                    return;
                };
                let Some(span) = Self::segment_at(&segments, down) else {
                    return;
                };
                if Self::segment_at(&segments, up) != Some(span) {
                    return;
                }
                match segments[span].click.clone() {
                    Some(Click::Link(link, resolved)) => {
                        reader
                            .update(cx, |reader, cx| reader.follow(&link, &resolved, cx))
                            .ok();
                    }
                    Some(Click::Tag(name)) => {
                        reader
                            .update(cx, |_, cx| cx.emit(ReaderEvent::Tag(name)))
                            .ok();
                    }
                    None => {}
                }
            }
        });
    }
}

impl Element for Passage {
    type RequestLayoutState = Laid;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Laid) {
        let global_id = global_id.expect("a run of text has a stable element id");
        let (handle, copied) = self.handle(global_id, window, cx);
        self.registry.borrow_mut().push(handle.clone());
        let (styled, layout_id) = window.with_text_style(self.style.clone(), |window| {
            let runs = self.text_runs(window);
            let mut styled = StyledText::new(self.text.clone()).with_runs(runs);
            let (layout_id, ()) = styled.request_layout(Some(global_id), inspector_id, window, cx);
            (styled, layout_id)
        });
        (
            layout_id,
            Laid {
                handle,
                styled,
                copied,
            },
        )
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        laid.styled
            .prepaint(global_id, inspector_id, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&laid.handle, window, cx);
        laid.handle.register(registration, window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = laid.styled.layout().clone();
        let projection = laid.handle.update_runs(
            &[
                TextSelectionRun::new(self.text.clone(), layout.clone(), bounds)
                    .with_document_order(self.order),
            ],
            cx,
        );
        // Select All selects the whole run; a drag paints the part it covers.
        let selected: Vec<Range<usize>> = if laid.handle.has_local_selection(cx) {
            std::iter::once(0..self.text.len()).collect()
        } else {
            projection.ranges().iter().flatten().cloned().collect()
        };
        *laid.copied.borrow_mut() = selected
            .iter()
            .flat_map(|range| self.text[range.clone()].chars())
            .filter(|c| *c != CHIP_SPACE)
            .collect();
        chips(&self.segments, &layout, window);
        for range in selected {
            paint_selection(&layout, range, self.selection, window);
        }
        if let Some(global_id) = global_id {
            self.clicks(global_id, &layout, hitbox, window);
        }
        laid.styled.paint(
            global_id,
            inspector_id,
            bounds,
            &mut (),
            &mut (),
            window,
            cx,
        );
    }
}

/// The padding inside a chip: part of the text, so that lines wrap around
/// the whole chip, and left out of what is copied.
pub(super) const CHIP_SPACE: char = '\u{2009}';

/// How far a chip reaches past its text on each side, and how much shorter
/// than the line it is, top and bottom.
const CHIP_PAD: f32 = 1.;
const CHIP_INSET: f32 = 2.;

/// Paints the chips behind the spans that have a background (tags, inline
/// code): a rounded box around the text, as the web's `.tag` and `code` have.
/// A span that wraps gets one box per line.
fn chips(segments: &[Segment], layout: &TextLayout, window: &mut Window) {
    for segment in segments {
        let Some(color) = segment.look.background else {
            continue;
        };
        let (Some(start), Some(end)) = (
            layout.position_for_index(segment.range.start),
            layout.position_for_index(segment.range.end),
        ) else {
            continue;
        };
        let line_height = layout.line_height();
        for band in selection_bands(start, end, layout.bounds(), line_height) {
            if band.size.width <= px(0.) {
                continue;
            }
            let chip = Bounds::from_corners(
                Point::new(band.left() - px(CHIP_PAD), band.top() + px(CHIP_INSET)),
                Point::new(band.right() + px(CHIP_PAD), band.bottom() - px(CHIP_INSET)),
            );
            window.paint_quad(fill(chip, color).corner_radii(theme::RADIUS_SM));
        }
    }
}

/// Paints the selection over `range`: one band per line it crosses.
fn paint_selection(layout: &TextLayout, range: Range<usize>, color: Hsla, window: &mut Window) {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return;
    };
    for bounds in selection_bands(start, end, layout.bounds(), layout.line_height()) {
        window.paint_quad(fill(bounds, color));
    }
}

fn selection_bands(
    start: Point<Pixels>,
    end: Point<Pixels>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
) -> Vec<Bounds<Pixels>> {
    if start.y == end.y {
        return vec![Bounds::from_corners(
            start,
            Point::new(end.x, end.y + line_height),
        )];
    }
    let mut bands = vec![Bounds::from_corners(
        start,
        Point::new(bounds.right(), start.y + line_height),
    )];
    if end.y > start.y + line_height {
        bands.push(Bounds::from_corners(
            Point::new(bounds.left(), start.y + line_height),
            Point::new(bounds.right(), end.y),
        ));
    }
    bands.push(Bounds::from_corners(
        Point::new(bounds.left(), end.y),
        Point::new(end.x, end.y + line_height),
    ));
    bands
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Segment {
        Segment {
            range: 0..0,
            look: Look::default(),
            click: None,
        }
    }

    #[test]
    fn a_span_is_found_by_any_byte_it_covers() {
        let segments = [
            Segment {
                range: 0..4,
                ..plain()
            },
            Segment {
                range: 4..9,
                ..plain()
            },
        ];
        assert_eq!(Passage::segment_at(&segments, 0), Some(0));
        assert_eq!(Passage::segment_at(&segments, 4), Some(1));
        assert_eq!(Passage::segment_at(&segments, 9), None);
    }

    #[test]
    fn runs_keep_their_bytes_in_order() {
        let mut runs = Runs::default();
        runs.push("See ", Look::default(), None);
        runs.push("", Look::default(), None);
        runs.push("policy", Look::default(), None);
        assert_eq!(runs.text, "See policy");
        assert_eq!(runs.segments.len(), 2);
        assert_eq!(runs.segments[1].range, 4..10);
    }
}
