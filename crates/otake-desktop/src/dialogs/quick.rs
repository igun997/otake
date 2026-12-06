//! The quick switcher: go to a file by name (Ctrl+O). From
//! `web/src/lib/dialogs/QuickSwitcher.svelte`. The command palette uses the
//! same search line, list and scoring, so the helpers for them live here.

use std::cmp::Ordering;
use std::ops::Range;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, px, uniform_list, App, ClickEvent, Context, Div, Entity, KeyDownEvent, Pixels,
    ScrollStrategy, Subscription, UniformListScrollHandle, Window,
};

use crate::api::{Entry, Kind};
use crate::assets::IconName;
use crate::paths;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, show_toast, Modal, ModalSize, ToastKind};
use crate::workspace::{Target, Workspace};

/// The most rows a finder lists.
pub(crate) const MAX_ROWS: usize = 50;

/// A row of a finder: 36 px high and 1 px of air under it.
pub(crate) const ROW_PITCH: Pixels = px(37.);

/// Shown in place of the rows when there are none.
const EMPTY_HEIGHT: Pixels = px(44.);

/// `fuzzyScore` of the web UI (`web/src/lib/util.ts`): a higher score is a
/// better match, -1 means `query` is not in `text`. A match scores more when
/// it is early, exact, one run of letters, or starts a word. Positions count
/// UTF-16 units as JavaScript does, so the numbers are the web's numbers.
pub(crate) fn fuzzy_score(query: &str, text: &str) -> f64 {
    let q: Vec<u16> = query.to_lowercase().encode_utf16().collect();
    if q.is_empty() {
        return 0.0;
    }
    let t: Vec<u16> = text.to_lowercase().encode_utf16().collect();
    if let Some(index) = t.windows(q.len()).position(|window| window == q.as_slice()) {
        let base = if t == q { 1000.0 } else { 500.0 };
        return base - index as f64 - (t.len() as f64 - q.len() as f64) * 0.1;
    }

    let mut matched = 0;
    let mut score = 0.0;
    let mut last: Option<usize> = None;
    for (ti, &unit) in t.iter().enumerate() {
        if matched == q.len() {
            break;
        }
        if unit == q[matched] {
            score += if last.is_some_and(|last| last + 1 == ti) {
                5.0
            } else {
                1.0
            };
            if ti == 0 || is_word_break(t[ti - 1]) {
                score += 3.0;
            }
            last = Some(ti);
            matched += 1;
        }
    }
    if matched == q.len() {
        score
    } else {
        -1.0
    }
}

/// The characters the web's `[\s/_\-.]` matches, as UTF-16 units.
fn is_word_break(unit: u16) -> bool {
    matches!(unit, 0x2F | 0x5F | 0x2D | 0x2E)
        || matches!(
            unit,
            0x09..=0x0D
                | 0x20
                | 0xA0
                | 0x1680
                | 0x2000..=0x200A
                | 0x2028
                | 0x2029
                | 0x202F
                | 0x205F
                | 0x3000
                | 0xFEFF
        )
}

/// The row after `index` (or before it) in a list of `count` rows, wrapping
/// round. `count` must not be zero.
pub(crate) fn step(index: usize, count: usize, down: bool) -> usize {
    if down {
        (index + 1) % count
    } else {
        (index + count - 1) % count
    }
}

/// One row of the switcher: a file to open, or the note to create when no
/// file matches what was typed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Row {
    File {
        path: String,
        kind: Kind,
        label: String,
    },
    Create {
        path: String,
        label: String,
    },
}

/// The rows for `query`. An empty query lists the first files of the tree,
/// folders left out. Otherwise the files that match, best first, and when
/// none does, a note to create under the typed name.
pub(crate) fn switcher_rows(query: &str, entries: &[Entry]) -> Vec<Row> {
    let query = query.trim();
    let files = entries.iter().filter(|entry| entry.kind != Kind::Folder);
    if query.is_empty() {
        return files.take(MAX_ROWS).map(file_row).collect();
    }

    let mut ranked: Vec<(f64, &Entry)> = files
        .filter_map(|entry| {
            let score = fuzzy_score(query, &entry.path).max(fuzzy_score(query, &entry.name) * 1.2);
            (score >= 0.0).then_some((score, entry))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
    if !ranked.is_empty() {
        return ranked
            .into_iter()
            .take(MAX_ROWS)
            .map(|(_, entry)| file_row(entry))
            .collect();
    }

    let path = if query.to_lowercase().ends_with(".md") {
        query.to_owned()
    } else {
        format!("{query}.md")
    };
    vec![Row::Create {
        path,
        label: query.to_owned(),
    }]
}

fn file_row(entry: &Entry) -> Row {
    let label = match entry.kind {
        Kind::Note => paths::note_title(&entry.path).to_owned(),
        _ => entry.path.clone(),
    };
    Row::File {
        path: entry.path.clone(),
        kind: entry.kind,
        label,
    }
}

/// The search line of a finder: a magnifier and a borderless field, 48 px
/// high over a hairline. The field's text starts 44 px from the left edge.
pub(crate) fn finder_head(input: &Entity<InputState>, palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(48.))
        .pl(px(16.))
        .pr(px(16.))
        .border_b_1()
        .border_color(palette.border)
        .child(ui::icon(IconName::Search, px(18.), palette.icon))
        .child(
            div()
                .flex()
                .items_center()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(
                    Input::new(input)
                        .appearance(false)
                        .text_size(px(16.))
                        .text_color(palette.text)
                        .flex_1()
                        .min_w_0(),
                ),
        )
}

/// The box of the results: as tall as its rows, at most 52 % of the window
/// and 420 px, padded 4 px. Rows scroll inside it.
pub(crate) fn results_box(rows: usize, window: &Window) -> Div {
    let wanted = if rows == 0 {
        EMPTY_HEIGHT
    } else {
        ROW_PITCH * rows as f32 + px(7.)
    };
    let height = wanted
        .min(window.viewport_size().height * 0.52)
        .min(px(420.));
    div().flex().flex_col().min_h_0().h(height).p(px(4.))
}

/// The line that stands in an empty results box: 14 px muted, padded 8 px.
pub(crate) fn empty_results(text: &str, palette: &Palette) -> Div {
    div()
        .p(px(8.))
        .text_size(theme::TEXT_UI)
        .text_color(palette.text_muted)
        .child(text.to_owned())
}

/// Shows the quick switcher over the window. The body starts with an empty
/// query each time.
pub fn open(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let body = cx.new(|cx| QuickSwitcher::new(workspace.clone(), window, cx));
    let focus = body.read(cx).input.read(cx).focus_handle(cx);
    ui::open_modal(
        window,
        cx,
        Modal::new("Quick switcher")
            .size(ModalSize::Search)
            .top()
            .bare()
            .closable(false)
            .focus(focus)
            .body(body),
    );
}

/// The body of the switcher.
pub struct QuickSwitcher {
    workspace: Entity<Workspace>,
    input: Entity<InputState>,
    query: String,
    rows: Vec<Row>,
    index: usize,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl QuickSwitcher {
    fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find a file by name…"));
        let subscriptions = vec![
            cx.subscribe_in(
                &input,
                window,
                |this: &mut Self, input: &Entity<InputState>, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.query = input.read(cx).value().to_string();
                        this.index = 0;
                        this.refresh(cx);
                    }
                },
            ),
            cx.observe(&workspace, |this: &mut Self, _, cx| this.refresh(cx)),
        ];
        let mut switcher = Self {
            workspace,
            input,
            query: String::new(),
            rows: Vec::new(),
            index: 0,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        switcher.refresh(cx);
        switcher
    }

    /// Recomputes the rows for the query and the files on screen.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.rows = switcher_rows(&self.query, &self.workspace.read(cx).entries);
        self.index = self.index.min(self.rows.len().saturating_sub(1));
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.rows.len();
        match event.keystroke.key.as_str() {
            key @ ("down" | "up") if count > 0 => {
                self.index = step(self.index, count, key == "down");
                self.scroll
                    .scroll_to_item(self.index, ScrollStrategy::Nearest);
                cx.notify();
            }
            "enter" => self.choose(self.index, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Closes the switcher, then opens the row's file, or creates its note.
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(index).cloned() else {
            return;
        };
        ui::close_modal(window, cx);
        match row {
            Row::File { path, .. } => self.workspace.update(cx, |workspace, cx| {
                workspace.reveal(&path, cx);
                workspace.open_path(&path, cx);
            }),
            Row::Create { path, .. } => create_note(&self.workspace, path, window, cx),
        }
    }
}

/// Creates the note at `path` with no text, then opens it. A failure is a
/// toast, as in the web UI.
fn create_note(workspace: &Entity<Workspace>, path: String, window: &mut Window, cx: &mut App) {
    let (api, id) = {
        let workspace = workspace.read(cx);
        (workspace.api().clone(), workspace.id().to_owned())
    };
    let call = api.create_note(&id, &path, Some(""));
    let workspace = workspace.clone();
    window
        .spawn(cx, async move |cx| match call.await {
            Ok(_) => {
                workspace.update(cx, |workspace, cx| {
                    workspace.load_tree(cx);
                    workspace.reveal(&path, cx);
                    workspace.open(
                        Target::File {
                            path,
                            kind: Kind::Note,
                        },
                        cx,
                    );
                });
            }
            Err(err) => {
                let _ = cx.update(|window, cx| {
                    show_toast(window, cx, ToastKind::Error, err.message);
                });
            }
        })
        .detach();
}

impl Render for QuickSwitcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let row_palette = palette.clone();
        let list = if self.rows.is_empty() {
            empty_results("Type to search files.", &palette)
        } else {
            results_box(self.rows.len(), window).child(
                uniform_list(
                    "switcher-rows",
                    self.rows.len(),
                    cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
                        let active = this.index;
                        range
                            .filter_map(|index| {
                                this.rows.get(index).map(|row| {
                                    row_element(index, row, index == active, &row_palette, cx)
                                })
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            )
        };

        div()
            .id("quick-switcher")
            .flex()
            .flex_col()
            .min_h_0()
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window: &mut Window, cx| {
                    this.on_key(event, window, cx);
                }),
            )
            .child(finder_head(&self.input, &palette))
            .child(list)
            .child(ui::hint_bar(&["↑↓ Select", "↵ Open", "Esc Close"], cx))
    }
}

/// The row of a switcher list: kind icon, name, and for a note its path.
/// Hover selects it, a click chooses it.
fn row_element(
    index: usize,
    row: &Row,
    active: bool,
    palette: &Palette,
    cx: &mut Context<QuickSwitcher>,
) -> Div {
    let content = match row {
        Row::File { path, kind, label } => {
            let mut line = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .min_w_0()
                .child(ui::icon(file_icon(*kind), px(16.), palette.icon))
                .child(div().min_w_0().truncate().child(label.clone()));
            if *kind == Kind::Note {
                line = line.child(detail(path, palette));
            }
            line
        }
        Row::Create { path, label } => div()
            .flex()
            .items_center()
            .gap(px(8.))
            .w_full()
            .min_w_0()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(format!("Create note “{label}”")),
            )
            .child(detail(path, palette)),
    };

    let hover = palette.bg_hover;
    let row = div()
        .id(("switcher-row", index))
        .flex()
        .items_center()
        .h(px(36.))
        .px(px(8.))
        .py(px(4.))
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .cursor_pointer()
        .when(active, |row| row.bg(hover))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered {
                this.index = index;
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.choose(index, window, cx);
        }))
        .child(content);
    div().h(ROW_PITCH).pb(px(1.)).child(row)
}

/// The path at the end of a row: 12 px muted, pushed to the right.
fn detail(path: &str, palette: &Palette) -> Div {
    div()
        .ml_auto()
        .min_w_0()
        .truncate()
        .text_size(theme::TEXT_SMALL)
        .text_color(palette.text_muted)
        .child(path.to_owned())
}

/// The icon of a kind in the switcher. The web draws a PDF as a note, which
/// the shared kind icon does not.
fn file_icon(kind: Kind) -> IconName {
    match kind {
        Kind::Pdf => IconName::FileText,
        kind => ui::kind_icon(kind, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, kind: Kind) -> Entry {
        Entry {
            path: path.to_owned(),
            name: path.rsplit('/').next().unwrap_or(path).to_owned(),
            kind,
            size: 0,
            mtime: 0,
            tables: 0,
        }
    }

    fn paths_of(rows: &[Row]) -> Vec<&str> {
        rows.iter()
            .map(|row| match row {
                Row::File { path, .. } | Row::Create { path, .. } => path.as_str(),
            })
            .collect()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn scores_match_the_web_fuzzy_score() {
        // Values from the web's fuzzyScore, run on the same inputs.
        assert!(close(fuzzy_score("ab", "xaxb"), 2.0));
        assert!(close(fuzzy_score("Meet", "Notes/Meeting note.md"), 492.3));
        assert!(close(fuzzy_score("nm", "Notes/Meeting note.md"), 8.0));
        assert!(close(fuzzy_score("note", "Notes/Meeting note.md"), 498.3));
        assert!(close(
            fuzzy_score("PROD", "Product Notes/product-notes.md"),
            497.4
        ));
        assert!(close(fuzzy_score("a.md", "a.md"), 1000.0));
        assert!(close(fuzzy_score("zz", "abc"), -1.0));
        assert!(close(fuzzy_score("gh", "ghost"), 499.7));
        assert!(close(fuzzy_score("abc", "abc"), 1000.0));
        let long = format!("{}x", "a".repeat(600));
        assert!(close(fuzzy_score("x", &long), -160.0));
    }

    #[test]
    fn an_empty_query_scores_zero() {
        assert!(close(fuzzy_score("", "anything"), 0.0));
    }

    #[test]
    fn empty_query_lists_the_first_files_without_folders() {
        let mut entries = vec![entry("Notes", Kind::Folder)];
        for i in 0..60 {
            entries.push(entry(&format!("n{i:02}.md"), Kind::Note));
        }
        let rows = switcher_rows("", &entries);
        assert_eq!(rows.len(), MAX_ROWS);
        assert_eq!(paths_of(&rows)[0], "n00.md");
        assert_eq!(paths_of(&rows)[MAX_ROWS - 1], "n49.md");
    }

    #[test]
    fn matches_rank_best_first_like_the_web() {
        let entries = vec![
            entry("Roadmap.md", Kind::Note),
            entry("Notes/Meeting note.md", Kind::Note),
            entry("Notes/meet.md", Kind::Note),
            entry("Archive/old meeting.md", Kind::Note),
            entry("diagram.png", Kind::Image),
            entry("Meeting.md", Kind::Note),
        ];
        let rows = switcher_rows("meet", &entries);
        assert_eq!(
            paths_of(&rows),
            [
                "Notes/meet.md",
                "Meeting.md",
                "Notes/Meeting note.md",
                "Archive/old meeting.md",
            ]
        );
        assert_eq!(
            switcher_rows("Roadmap", &entries),
            vec![Row::File {
                path: "Roadmap.md".into(),
                kind: Kind::Note,
                label: "Roadmap".into(),
            }]
        );
    }

    #[test]
    fn a_note_lists_its_title_and_other_files_their_path() {
        let entries = vec![entry("Notes/diagram.png", Kind::Image)];
        assert_eq!(
            switcher_rows("diag", &entries),
            vec![Row::File {
                path: "Notes/diagram.png".into(),
                kind: Kind::Image,
                label: "Notes/diagram.png".into(),
            }]
        );
    }

    #[test]
    fn no_match_offers_a_note_under_the_typed_name() {
        let entries = vec![entry("Roadmap.md", Kind::Note)];
        assert_eq!(
            switcher_rows("zzz", &entries),
            vec![Row::Create {
                path: "zzz.md".into(),
                label: "zzz".into(),
            }]
        );
        assert_eq!(
            switcher_rows(" Ideas.MD ", &entries),
            vec![Row::Create {
                path: "Ideas.MD".into(),
                label: "Ideas.MD".into(),
            }]
        );
    }

    #[test]
    fn arrows_wrap_round_the_list() {
        assert_eq!(step(0, 3, false), 2);
        assert_eq!(step(2, 3, true), 0);
        assert_eq!(step(1, 3, true), 2);
    }
}
