//! The parts the agent hands back, drawn the same everywhere: the blocks of an
//! answer (text, figures, bars, a table, sources), a run's card with its plan,
//! the steps of a run while it works, and a job on a file with its stages.
//! Each is a function of data, so the gallery draws them from sample data.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, hsla, linear_color_stop, linear_gradient, px, relative, Animation, AnimationExt as _,
    AnyElement, App, Background, Div, ElementId, Entity, FontFeatures, FontWeight, Hsla, Pixels,
    SharedString, Window,
};

use crate::agent::Agent;
use crate::api::{Block, PlanItem, PlanPart, Run};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui;
use crate::workspace::Workspace;

/// The gesture of an arriving part: opacity from 0, 220 ms.
const ARRIVE: Duration = Duration::from_millis(220);

/// The easing of what arrives: the design's ease-out, cubic-bezier(0.32, 0.72, 0, 1).
fn ease_out() -> impl Fn(f32) -> f32 {
    gpui_kit::base::animation::cubic_bezier(0.32, 0.72, 0.0, 1.0)
}

/// What a part calls with a path, and the window.
pub type OpenFn = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// What a part calls with a run, its plan items and the window.
pub type ApplyFn = Rc<dyn Fn(&str, Vec<usize>, &mut Window, &mut App)>;
pub type PinFn = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
pub type AskFn = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
/// What a part calls with a run to take out of the history, and the window.
pub type RemoveFn = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// What a part calls with a run, a plan item's index, whether it is ticked, and the window.
pub type TickFn = Rc<dyn Fn(&str, usize, bool, &mut Window, &mut App)>;
/// What a part calls with a run and a plan item's index to open or fold that change in full.
pub type FullFn = Rc<dyn Fn(&str, usize, &mut Window, &mut App)>;

/// A change of a plan a person opened in full: the text of a note it writes, the code a
/// plugin is sent. The run carries a line per change; this is read when it is opened.
#[derive(Debug, Clone, PartialEq)]
pub enum Full {
    Reading,
    Read(Vec<PlanPart>),
    Failed(SharedString),
}

/// The changes of one run that are open in full, by their index in the plan.
pub type Fulls = HashMap<usize, Full>;

/// What the parts do when the person acts on them. A run's plan, its pin and the
/// file a source names are the agent's own; the window fills these in.
#[derive(Clone)]
pub struct Handlers {
    /// Opens a file of the workspace, by path.
    pub open: OpenFn,
    /// Applies the plan items at the given indexes of a run.
    pub apply: ApplyFn,
    pub pin: PinFn,
    /// Asks the agent with a request and its scope, again: the try again of a failed run.
    pub ask: AskFn,
    /// Takes a run out of the history.
    pub remove: RemoveFn,
    /// Ticks or unticks a plan item of a run.
    pub tick: TickFn,
    /// Opens a plan item of a run in full, or folds it again.
    pub full: FullFn,
}

/// Which parts arrived while the person watches, so that they animate. Parts
/// that were on the screen when it opened do not.
#[derive(Default, Clone)]
pub struct Arrivals {
    /// Runs that were not there when the view opened.
    pub runs: HashSet<String>,
    /// For each run, the index of its first step that arrived while open.
    pub steps: HashMap<String, usize>,
}

impl Arrivals {
    fn run(&self, id: &str) -> bool {
        self.runs.contains(id)
    }

    fn step(&self, run: &str, index: usize) -> bool {
        self.steps.get(run).is_some_and(|&first| index >= first)
    }
}

/// Fades a part in, when it is one that arrived while the person watches.
fn arriving(part: Div, id: impl Into<SharedString>, animate: bool) -> AnyElement {
    if !animate {
        return part.into_any_element();
    }
    part.with_animation(
        ElementId::from(id.into()),
        Animation::new(ARRIVE).with_easing(ease_out()),
        |el, t| el.opacity(t),
    )
    .into_any_element()
}

/// A paragraph of an answer, plain text.
fn text_block(text: &str, palette: &Palette) -> Div {
    div()
        .max_w(px(560.))
        .text_size(theme::TEXT_UI)
        .line_height(relative(1.5))
        .text_color(palette.text)
        .child(SharedString::from(text.to_owned()))
}

/// Up to four figures in a row: the label small above, the value 22px, the note under it.
fn stats_block(items: &[crate::api::StatItem], palette: &Palette) -> Div {
    let mut row = div().flex().flex_wrap().gap(px(20.));
    for item in items.iter().take(4) {
        let mut value = div().min_w_0().flex().flex_col().gap(px(2.)).child(
            div()
                .text_size(theme::TEXT_TITLE)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.text)
                .child(SharedString::from(item.value.clone())),
        );
        if let Some(note) = item.note.as_ref().filter(|note| !note.is_empty()) {
            value = value.child(
                div()
                    .min_w_0()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(palette.text_muted)
                    .child(SharedString::from(note.clone())),
            );
        }
        row = row.child(
            div()
                .min_w(px(96.))
                .flex_1()
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.text_muted)
                        .child(SharedString::from(item.label.clone())),
                )
                .child(value),
        );
    }
    row
}

/// A title and rows of a label, a bar and a value. A bar is its value over the largest;
/// bars grow from nothing once, when they arrive.
fn bars_block(title: &str, rows: &[crate::api::BarRow], grow: bool, palette: &Palette) -> Div {
    let largest = rows
        .iter()
        .map(|row| row.value)
        .fold(0.0_f64, f64::max)
        .max(f64::EPSILON);
    let mut list = div().flex().flex_col().gap(px(8.));
    for row in rows.iter().take(8) {
        let share = (row.value / largest).clamp(0.0, 1.0) as f32;
        let fill = div()
            .h(px(8.))
            .rounded(theme::RADIUS_PILL)
            .bg(palette.accent)
            .w(relative(share));
        let fill = if grow {
            fill.with_animation(
                ElementId::from(SharedString::from(format!("bar:{}", row.label))),
                Animation::new(Duration::from_millis(400)).with_easing(ease_out()),
                move |el, t| el.w(relative(share * t)),
            )
            .into_any_element()
        } else {
            fill.into_any_element()
        };
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(140.))
                        .flex_none()
                        .min_w_0()
                        .truncate()
                        .text_size(theme::TEXT_UI)
                        .text_color(palette.text)
                        .child(SharedString::from(row.label.clone())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(8.))
                        .rounded(theme::RADIUS_PILL)
                        .bg(palette.bg_input)
                        .child(fill),
                )
                .child(
                    div()
                        .w(px(48.))
                        .flex_none()
                        .text_right()
                        .text_size(theme::TEXT_UI)
                        .text_color(palette.text)
                        .child(format_number(row.value)),
                ),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(block_title(title, palette))
        .child(list)
}

/// A figure as it reads in a bar: whole numbers without a point.
fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

/// A title above a block: 15px, weight 600.
fn block_title(text: &str, palette: &Palette) -> Div {
    div()
        .text_size(theme::TEXT_UI)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.text)
        .child(SharedString::from(text.to_owned()))
}

/// The longest cell a column keeps on one line, in characters; a longer one wraps at its words.
const SHORT_CELL: usize = 16;

/// A table: a header in content-secondary, rows with a hairline between them, no cell boxes.
/// A column of short values (an id, a name, a date) is as wide as its longest value and never
/// breaks it; a column of sentences keeps a readable measure. A table wider than its card is
/// scrolled sideways rather than squeezed.
fn table_block(
    index: usize,
    title: &str,
    columns: &[String],
    rows: &[Vec<String>],
    palette: &Palette,
) -> Div {
    const GAP: f32 = 16.;
    let width = columns.len().max(1);
    let hints: Vec<(gpui_kit::Pixels, bool)> = (0..width)
        .map(|index| {
            let longest = rows
                .iter()
                .take(30)
                .map(|row| row.get(index).map_or(0, |cell| cell.chars().count()))
                .chain(std::iter::once(
                    columns.get(index).map_or(0, |name| name.chars().count()),
                ))
                .max()
                .unwrap_or(0);
            if longest <= SHORT_CELL {
                (px((longest as f32 * 8.5).max(40.)), false)
            } else {
                (px(190.), true)
            }
        })
        .collect();
    let natural = hints.iter().map(|(hint, _)| f32::from(*hint)).sum::<f32>()
        + GAP * (width.saturating_sub(1)) as f32;
    // As the reader's tables: every cell has a floor, the grid is at least the sum of the floors
    // and otherwise as wide as the card, and the card scrolls sideways when it is narrower.
    let cell = |hint: gpui_kit::Pixels, long: bool| {
        let cell = div().min_w(hint);
        if long {
            cell.flex_1()
        } else {
            cell.flex_none().w(hint).whitespace_nowrap()
        }
    };
    let mut head = div()
        .flex()
        .gap(px(GAP))
        .pb(px(6.))
        .border_b_1()
        .border_color(palette.border);
    for (column, (hint, long)) in columns.iter().zip(&hints) {
        head = head.child(
            cell(*hint, *long)
                .text_size(theme::TEXT_SMALL)
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text_muted)
                .child(SharedString::from(column.clone())),
        );
    }
    let mut body = div().flex().flex_col();
    for row in rows.iter().take(30) {
        let mut line = div()
            .flex()
            .gap(px(16.))
            .py(px(8.))
            .border_b_1()
            .border_color(palette.border_table)
            .text_size(theme::TEXT_UI)
            .text_color(palette.text);
        for (index, (hint, long)) in hints.iter().enumerate() {
            line = line.child(cell(*hint, *long).child(SharedString::from(
                row.get(index).cloned().unwrap_or_default(),
            )));
        }
        body = body.child(line);
    }
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(block_title(title, palette))
        .child(
            div()
                .id(("agent-table", index))
                .w_full()
                .overflow_x_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(natural))
                        .w_full()
                        .child(head)
                        .child(body),
                ),
        )
}

/// "From" and the files the answer rests on, each a link that opens the file.
fn sources_block(items: &[crate::api::SourceItem], open: &OpenFn, palette: &Palette) -> Div {
    let mut list = div().flex().flex_col().gap(px(4.));
    for (index, item) in items.iter().take(12).enumerate() {
        let path = item.path.clone();
        let open = open.clone();
        list = list.child(
            div()
                .id(("source", index))
                .min_w_0()
                .truncate()
                .text_size(theme::TEXT_UI)
                .text_color(palette.accent_text)
                .cursor_pointer()
                .on_click(move |_, window, cx| open(&path, window, cx))
                .child(SharedString::from(item.title.clone())),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child("From"),
        )
        .child(list)
}

/// A video, a picture or a sound of the workspace: named, and opened in its own tab, where it
/// plays.
fn media_block(index: usize, path: &str, open: &OpenFn, palette: &Palette) -> Div {
    let name = path.rsplit('/').next().unwrap_or(path).to_owned();
    let (path, open) = (path.to_owned(), open.clone());
    div().flex().child(
        div()
            .id(("media", index))
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .px(px(12.))
            .py(px(8.))
            .rounded(theme::RADIUS)
            .bg(palette.accent_soft)
            .text_size(theme::TEXT_UI)
            .text_color(palette.accent_text)
            .cursor_pointer()
            .on_click(move |_, window, cx| open(&path, window, cx))
            .child(crate::ui::icon(
                IconName::Play,
                px(14.),
                palette.accent_text,
            ))
            .child(div().min_w_0().truncate().child(SharedString::from(name))),
    )
}

/// The blocks of an answer, one after the other. A block of a kind this build does not know
/// is left out.
pub fn blocks(blocks: &[Block], open: &OpenFn, grow: bool, palette: &Palette) -> Div {
    let mut column = div().flex().flex_col().gap(px(16.));
    for (index, block) in blocks.iter().enumerate() {
        let part = match block {
            Block::Text { text } => text_block(text, palette),
            Block::Stats { items } => stats_block(items, palette),
            Block::Bars { title, rows } => bars_block(title, rows, grow, palette),
            Block::Table {
                title,
                columns,
                rows,
            } => table_block(index, title, columns, rows, palette),
            Block::Sources { items } => sources_block(items, open, palette),
            Block::Media { path } => media_block(index, path, open, palette),
            Block::Unknown => continue,
        };
        column = column.child(part);
    }
    column
}

/// A plan row's checkbox: 18px, accent when ticked, with the ink check on it.
fn tick_box(checked: bool, palette: &Palette) -> Div {
    let face = div()
        .size(px(18.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(if checked {
            palette.accent
        } else {
            palette.border_strong
        })
        .when(checked, |face| face.bg(palette.accent));
    if checked {
        face.child(ui::icon(IconName::Check, px(12.), palette.accent_contrast))
    } else {
        face
    }
}

/// The plan of a run: "Proposed changes", a row per item with a checkbox, and the button that
/// applies the ticked ones. While applying, each row shows its spinner, check or error.
pub fn plan(
    run: &Run,
    ticks: &[bool],
    fulls: &Fulls,
    handlers: &Handlers,
    animate: bool,
    palette: &Palette,
) -> Div {
    let applied = run.plan.iter().all(|item| item.state != "proposed");
    // A scheduled run may have applied some by itself: only what is still proposed is to apply.
    let tick_at = |index: usize| {
        run.plan[index].state == "proposed" && ticks.get(index).copied().unwrap_or(true)
    };
    let ticked = (0..run.plan.len()).filter(|&index| tick_at(index)).count();
    let mut rows = div().flex().flex_col();
    for (index, item) in run.plan.iter().enumerate() {
        let row_id = format!("{}:plan:{index}", run.id);
        let tick = ticks.get(index).copied().unwrap_or(true);
        let run_id = run.id.clone();
        let tick_handler = handlers.tick.clone();
        let proposed = item.state == "proposed";
        let row = plan_row(
            index,
            item,
            tick,
            fulls.get(&index),
            palette,
            run.applying,
            &run_id,
            tick_handler,
            handlers.full.clone(),
        )
        .when(!proposed, |row| row.opacity(0.92));
        rows = rows.child(arriving(row, row_id, animate));
    }
    let mut column = div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(block_title("Proposed changes", palette))
        .child(rows);
    if applied {
        let done = run.plan.iter().filter(|item| item.state == "done").count();
        let skipped = run
            .plan
            .iter()
            .filter(|item| item.state == "skipped")
            .count();
        let failed = run
            .plan
            .iter()
            .filter(|item| item.state == "failed")
            .count();
        let mut line = format!("{done} changes applied");
        if skipped > 0 {
            line.push_str(&format!(", {skipped} skipped"));
        }
        if failed > 0 {
            line.push_str(&format!(", {failed} failed"));
        }
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child(ui::icon(IconName::Check, px(14.), palette.text))
                .child(SharedString::from(line)),
        );
    } else {
        let items: Vec<usize> = (0..run.plan.len())
            .filter(|&index| tick_at(index))
            .collect();
        let run_id = run.id.clone();
        let apply = handlers.apply.clone();
        let label = format!(
            "Apply {} {}",
            ticked,
            if ticked == 1 { "change" } else { "changes" }
        );
        column = column.child(
            ui::Button::new(SharedString::from(format!("apply:{}", run.id)))
                .label(label)
                .primary()
                .busy(run.applying)
                .disabled(ticked == 0 || run.applying)
                .on_click(move |window, cx| apply(&run_id, items.clone(), window, cx)),
        );
    }
    column
}

/// The most of a change shown at once, in pixels: past it the block scrolls.
const FULL_MAX_H: f32 = 360.;

/// A change in full: "Show in full" that opens and folds, and under it each part with its
/// name and its text set as code, as it will be written or sent.
fn plan_full(
    index: usize,
    full: Option<&Full>,
    palette: &Palette,
    run_id: &str,
    handler: FullFn,
) -> Div {
    let hover = palette.text;
    let run = run_id.to_owned();
    let line = div()
        .id(ElementId::from(SharedString::from(format!(
            "full:{run_id}:{index}"
        ))))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(theme::TEXT_SMALL)
        .text_color(palette.text_muted)
        .cursor_pointer()
        .hover(move |style| style.text_color(hover))
        .on_click(move |_, window, cx| handler(&run, index, window, cx))
        .child(ui::icon(
            if full.is_some() {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            },
            px(12.),
            palette.text_muted,
        ))
        .child("Show in full");
    let mut column = div()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(8.))
        .pt(px(4.))
        .child(div().flex().child(line));
    let note = |text: SharedString, color| {
        div()
            .text_size(theme::TEXT_SMALL)
            .text_color(color)
            .child(text)
    };
    match full {
        None => {}
        Some(Full::Reading) => column = column.child(note("Reading…".into(), palette.text_muted)),
        Some(Full::Failed(error)) => column = column.child(note(error.clone(), palette.danger)),
        Some(Full::Read(parts)) => {
            for (at, part) in parts.iter().enumerate() {
                column = column.child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text_muted)
                                .child(SharedString::from(part.label.clone())),
                        )
                        .child(
                            div()
                                .id(ElementId::from(SharedString::from(format!(
                                    "full:{run_id}:{index}:{at}"
                                ))))
                                .min_w_0()
                                .max_h(px(FULL_MAX_H))
                                .overflow_y_scroll()
                                .px(px(12.))
                                .py(px(10.))
                                .rounded(theme::RADIUS)
                                .border_1()
                                .border_color(palette.border)
                                .bg(palette.bg_code)
                                .font_family(theme::FONT_MONO)
                                // Read sign by sign before it is applied: `!=` stays two.
                                .font_features(FontFeatures::disable_ligatures())
                                .text_size(px(12.5))
                                .line_height(relative(1.5))
                                .text_color(palette.text)
                                .child(SharedString::from(part.text.clone())),
                        ),
                );
            }
        }
    }
    column
}

/// One row of the plan: the checkbox, the verb in 600 and what it acts on, the target and the
/// reason under it, and the state at the right while the plan applies.
#[allow(clippy::too_many_arguments)]
fn plan_row(
    index: usize,
    item: &PlanItem,
    tick: bool,
    full: Option<&Full>,
    palette: &Palette,
    applying: bool,
    run_id: &str,
    tick_handler: TickFn,
    full_handler: FullFn,
) -> Div {
    let mut text = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .text_size(theme::TEXT_UI)
                .text_color(palette.text)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(item.verb.clone())),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .child(SharedString::from(item.what.clone())),
                ),
        );
    if let Some(to) = item.to.as_ref().filter(|to| !to.is_empty()) {
        text = text.child(
            div()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child(SharedString::from(format!("to {to}"))),
        );
    }
    text = text.child(
        div()
            .text_size(theme::TEXT_SMALL)
            .text_color(palette.text_muted)
            .child(SharedString::from(item.why.clone())),
    );
    if let Some(error) = item.error.as_ref().filter(|_| item.state == "failed") {
        text = text.child(
            div()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.danger)
                .child(SharedString::from(error.clone())),
        );
    }
    if item.more {
        text = text.child(plan_full(index, full, palette, run_id, full_handler));
    }

    let state: AnyElement = match item.state.as_str() {
        "done" => ui::icon(IconName::Check, px(16.), palette.text).into_any_element(),
        "failed" => ui::icon(IconName::OctagonAlert, px(16.), palette.danger).into_any_element(),
        "proposed" if applying && tick => ui::spinner(px(14.), palette.accent).into_any_element(),
        _ => div().size(px(16.)).into_any_element(),
    };

    let mut row = div()
        .flex()
        .items_start()
        .gap(px(12.))
        .py(px(10.))
        .border_b_1()
        .border_color(palette.border_table);
    if item.state == "proposed" && !applying {
        let run_id = run_id.to_owned();
        row = row.child(
            div()
                .id(("tick", index))
                .pt(px(2.))
                .cursor_pointer()
                .on_click(move |_, window, cx| tick_handler(&run_id, index, !tick, window, cx))
                .child(tick_box(tick, palette)),
        );
    } else {
        row = row.child(div().pt(px(2.)).child(tick_box(
            item.state == "done" || item.state == "failed",
            palette,
        )));
    }
    row.child(text).child(div().pt(px(2.)).child(state))
}

/// The steps of a run: one small line each, a check when it is done and a spinner on the last
/// step while the run is running. A step that arrived while watched fades in.
pub fn steps(run: &Run, arrivals: &Arrivals, palette: &Palette) -> Div {
    let mut column = div().flex().flex_col().gap(px(4.));
    let last = run.steps.len().saturating_sub(1);
    for (index, step) in run.steps.iter().enumerate() {
        let running_now = run.state == "running" && index == last;
        let mark = if running_now {
            ui::spinner(px(12.), palette.text_muted).into_any_element()
        } else {
            ui::icon(IconName::Check, px(12.), palette.text_muted).into_any_element()
        };
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(theme::TEXT_SMALL)
            .text_color(palette.text_muted)
            .child(
                div()
                    .size(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(mark),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(SharedString::from(step.clone())),
            );
        column = column.child(arriving(
            line,
            format!("step:{}:{index}", run.id),
            arrivals.step(&run.id, index),
        ));
    }
    column
}

/// The steps of a run that has ended, folded into one line: a check, how many there were, and a
/// chevron. A click opens the list under it and the chevron turns.
pub fn steps_fold(
    run: &Run,
    open: bool,
    arrivals: &Arrivals,
    palette: &Palette,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let label = match run.steps.len() {
        1 => "1 step".to_owned(),
        count => format!("{count} steps"),
    };
    let hover = palette.text;
    let line = div()
        .id(ElementId::from(SharedString::from(format!(
            "fold:{}",
            run.id
        ))))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(theme::TEXT_SMALL)
        .text_color(palette.text_muted)
        .cursor_pointer()
        .hover(move |style| style.text_color(hover))
        .on_click(move |_, window, cx| on_toggle(window, cx))
        .child(
            div()
                .size(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(ui::icon(IconName::Check, px(12.), palette.text_muted)),
        )
        .child(SharedString::from(label))
        .child(ui::icon(
            if open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            },
            px(12.),
            palette.text_muted,
        ));
    let column = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().flex().child(line));
    if open {
        column.child(steps(run, arrivals, palette))
    } else {
        column
    }
}

/// How long the ring of colour takes to turn once.
const RING_TURN: Duration = Duration::from_millis(2600);

/// The ring's paint at `turn` (0 to 1) of its round: two hues a third of the wheel apart, the
/// gradient's angle and both hues moving with the turn. One round ends where it began.
fn ring_paint(turn: f32) -> Background {
    linear_gradient(
        turn * 360.,
        linear_color_stop(hsla(turn, 0.85, 0.62, 1.), 0.),
        linear_color_stop(hsla((turn + 0.33).fract(), 0.85, 0.62, 1.), 1.),
    )
}

/// The ring of colour around a composer while the agent works. `frame` is the wrapper the caller
/// sized; it gets 2 px of padding around `card`, whose corners are `radius`. Without work the
/// wrapper is clear and the card keeps its own border, so nothing shifts when the ring comes.
/// With `still` (reduced motion) the colours do not move.
pub fn busy_ring(
    id: impl Into<ElementId>,
    frame: Div,
    card: impl IntoElement,
    radius: Pixels,
    busy: bool,
    still: bool,
) -> AnyElement {
    let frame = frame.p(px(2.)).rounded(radius + px(2.)).child(card);
    if !busy {
        return frame.into_any_element();
    }
    if still {
        return frame.bg(ring_paint(0.42)).into_any_element();
    }
    frame
        .with_animation(id, Animation::new(RING_TURN).repeat(), |frame, turn| {
            frame.bg(ring_paint(turn))
        })
        .into_any_element()
}

/// The round send button at the end of a composer, 36 px. It is the accent with the ink arrow when
/// it can send; neutral with a faint arrow when there is nothing to send or no model; a spinner
/// while the agent works.
pub fn send_button(
    id: impl Into<ElementId>,
    busy: bool,
    sendable: bool,
    palette: &Palette,
    on_send: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let button = div()
        .id(id)
        .size(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full();
    if busy {
        return button
            .bg(palette.bg_active)
            .child(ui::spinner(px(14.), palette.text_muted))
            .into_any_element();
    }
    if !sendable {
        return button
            .bg(palette.bg_active)
            .child(ui::icon(IconName::ArrowUp, px(18.), palette.text_faint))
            .into_any_element();
    }
    let hover = palette.accent_strong;
    button
        .bg(palette.accent)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(move |_, window, cx| on_send(window, cx))
        .child(ui::icon(
            IconName::ArrowUp,
            px(18.),
            palette.accent_contrast,
        ))
        .into_any_element()
}

/// A run's request as the person wrote it: a bubble on accent-tint, to the right.
pub fn ask_bubble(ask: &str, scope: &str, attached: &[String], palette: &Palette) -> Div {
    let mut bubble = div()
        .max_w(px(320.))
        .px(px(14.))
        .py(px(10.))
        .rounded(theme::RADIUS_LG)
        .bg(palette.accent_soft)
        .text_size(theme::TEXT_UI)
        .line_height(relative(1.4))
        .text_color(palette.text)
        .child(SharedString::from(ask.to_owned()));
    if !scope.is_empty() {
        bubble = bubble.child(
            div()
                .mt(px(4.))
                .font_family(theme::FONT_MONO)
                .text_size(theme::TEXT_CAPTION)
                .text_color(palette.text_muted)
                .child(SharedString::from(scope.to_owned())),
        );
    }
    if !attached.is_empty() {
        let names: Vec<&str> = attached
            .iter()
            .map(|path| path.rsplit('/').next().unwrap_or(path))
            .collect();
        bubble = bubble.child(
            div()
                .mt(px(4.))
                .text_size(theme::TEXT_CAPTION)
                .text_color(palette.text_muted)
                .child(SharedString::from(format!("With {}", names.join(", ")))),
        );
    }
    div().w_full().flex().justify_end().child(bubble)
}

/// The side of an icon button of a card, the same as the web app's.
const CARD_BUTTON: f32 = 32.;

/// The card of a finished run: its title, its blocks and its plan. A view (a run without a
/// plan) can be pinned to home; in the thread a run can also be taken out of the history.
pub fn card(
    run: &Run,
    ticks: &[bool],
    fulls: &Fulls,
    in_thread: bool,
    handlers: &Handlers,
    arrivals: &Arrivals,
    cx: &App,
) -> Div {
    let palette = cx.palette();
    let pinned = run.pinned;
    let mut head = div().flex().items_start().gap(px(4.)).child(
        div()
            .flex_1()
            .min_w_0()
            .text_size(theme::TEXT_TITLE)
            .font_weight(FontWeight::SEMIBOLD)
            .line_height(relative(1.2))
            .text_color(palette.text)
            .child(SharedString::from(run.title.clone())),
    );
    if run.plan.is_empty() {
        let (id, pin) = (run.id.clone(), handlers.pin.clone());
        head = head.child(
            ui::icon_button(
                SharedString::from(format!("pin:{id}")),
                if pinned {
                    IconName::PinOff
                } else {
                    IconName::Pin
                },
                if pinned {
                    "Unpin from home"
                } else {
                    "Pin to home"
                },
                px(CARD_BUTTON),
                cx,
            )
            .on_click(move |_, window, cx| pin(&id, !pinned, window, cx)),
        );
    }
    if in_thread {
        let (id, remove) = (run.id.clone(), handlers.remove.clone());
        head = head.child(
            ui::icon_button(
                SharedString::from(format!("remove:{id}")),
                IconName::Trash,
                "Remove from the history",
                px(CARD_BUTTON),
                cx,
            )
            .on_click(move |_, window, cx| remove(&id, window, cx)),
        );
    }

    let mut column = div().flex().flex_col().gap(px(16.)).child(head);
    column = column.child(blocks(
        &run.blocks,
        &handlers.open,
        arrivals.run(&run.id),
        palette,
    ));
    if !run.plan.is_empty() {
        column = column.child(plan(
            run,
            ticks,
            fulls,
            handlers,
            arrivals.run(&run.id),
            palette,
        ));
    }
    div()
        .w_full()
        .p(px(20.))
        .rounded(theme::RADIUS_LG)
        .bg(palette.bg_elev)
        .shadow(palette.shadow())
        .child(column)
}

/// A job on a file: the file's name, one bar for the whole job, and under it the stages: a check
/// before the running one, a spinner at it, a hollow dot after it. `progress` None is an
/// indeterminate bar.
pub fn job(
    name: &str,
    progress: Option<u8>,
    stages: &[String],
    stage: Option<usize>,
    palette: &Palette,
) -> Div {
    let mut bar = div()
        .w_full()
        .h(px(6.))
        .rounded(theme::RADIUS_PILL)
        .bg(palette.bg_input)
        .overflow_hidden();
    bar = match progress {
        Some(percent) => bar.child(
            div()
                .h_full()
                .w(relative(f32::from(percent.min(100)) / 100.))
                .rounded(theme::RADIUS_PILL)
                .bg(palette.accent),
        ),
        None => bar.child(
            div()
                .h_full()
                .w(relative(0.35))
                .rounded(theme::RADIUS_PILL)
                .bg(palette.accent),
        ),
    };
    let mut list = div().flex().flex_col().gap(px(6.));
    for (index, name) in stages.iter().enumerate() {
        let (mark, color): (AnyElement, Hsla) = match stage {
            Some(running) if index < running => (
                ui::icon(IconName::Check, px(12.), palette.text).into_any_element(),
                palette.text_muted,
            ),
            Some(running) if index == running => (
                ui::spinner(px(12.), palette.accent).into_any_element(),
                palette.text,
            ),
            _ => (
                div()
                    .size(px(6.))
                    .rounded_full()
                    .border_1()
                    .border_color(palette.text_faint)
                    .into_any_element(),
                palette.text_faint,
            ),
        };
        list = list.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(theme::TEXT_SMALL)
                .text_color(color)
                .child(
                    div()
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(mark),
                )
                .child(SharedString::from(name.clone())),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme::TEXT_UI)
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text)
                .child(SharedString::from(name.to_owned())),
        )
        .child(bar)
        .child(list)
}

/// The handlers of the parts, for a view that acts on the workspace and its agent. `tick`
/// ticks a plan item of a run and `full` opens one in full: the view that keeps the ticks and
/// what is open says what they are.
pub fn handlers(
    workspace: &Entity<Workspace>,
    agent: &Entity<Agent>,
    tick: TickFn,
    full: FullFn,
) -> Handlers {
    let apply = {
        let agent = agent.clone();
        Rc::new(
            move |run: &str, items: Vec<usize>, _: &mut Window, cx: &mut App| {
                let run = run.to_owned();
                agent.update(cx, |agent, cx| agent.apply(&run, items, cx));
            },
        )
    };
    let pin = {
        let agent = agent.clone();
        Rc::new(
            move |run: &str, pinned: bool, _: &mut Window, cx: &mut App| {
                let run = run.to_owned();
                agent.update(cx, |agent, cx| agent.pin(&run, pinned, cx));
            },
        )
    };
    let ask = {
        let agent = agent.clone();
        Rc::new(
            move |ask: &str, scope: &str, _: &mut Window, cx: &mut App| {
                let (ask, scope) = (ask.to_owned(), scope.to_owned());
                agent.update(cx, |agent, cx| agent.ask(&ask, &scope, cx));
            },
        )
    };
    let open = {
        let workspace = workspace.clone();
        Rc::new(move |path: &str, _: &mut Window, cx: &mut App| {
            let path = path.to_owned();
            workspace.update(cx, |workspace, cx| workspace.open_path(&path, cx));
        })
    };
    let remove = {
        let agent = agent.clone();
        Rc::new(move |run: &str, _: &mut Window, cx: &mut App| {
            let run = run.to_owned();
            agent.update(cx, |agent, cx| agent.remove(&run, cx));
        })
    };
    Handlers {
        open,
        apply,
        pin,
        ask,
        remove,
        tick,
        full,
    }
}
