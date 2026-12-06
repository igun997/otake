//! Search over the whole workspace (Ctrl+K): the query field, the mode, and the
//! hits with their snippets. From `web/src/lib/dialogs/SearchDialog.svelte`.

use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, AsyncApp, ClickEvent, Context, Div, Entity, FocusHandle, Focusable as _,
    FontWeight, Global, HighlightStyle, KeyDownEvent, Render, ScrollHandle, SharedString, Stateful,
    StyledText, Subscription, Task, WeakEntity, Window, WindowId,
};

use crate::api::{ApiError, Hit, SearchMode, SearchResponse};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, Modal, ModalSize, SelectOption, ToastKind, Tone};
use crate::workspace::{Changed, Workspace};

/// How long the query must rest before it is searched.
const DEBOUNCE: Duration = Duration::from_millis(300);
/// The most hits one search asks for.
const LIMIT: u32 = 30;
/// The results list is at most this share of the window's height.
const RESULTS_SHARE: f32 = 0.52;
/// Words too common to be worth marking in a snippet.
const STOP_WORDS: &[&str] = &[
    "about", "also", "and", "are", "been", "being", "but", "can", "did", "does", "for", "from",
    "had", "has", "have", "her", "his", "how", "into", "its", "just", "may", "more", "not", "only",
    "other", "our", "over", "she", "should", "some", "such", "than", "that", "the", "their",
    "them", "then", "there", "these", "they", "this", "those", "through", "too", "was", "were",
    "what", "when", "where", "which", "while", "who", "why", "will", "with", "would", "you",
    "your",
];

/// The mode the user chose last: the web UI keeps it while the app runs.
struct LastMode(SearchMode);

impl Default for LastMode {
    fn default() -> Self {
        LastMode(SearchMode::Hybrid)
    }
}

impl Global for LastMode {}

/// The search open in each window. Ctrl+K while one is open gives it the
/// focus back, as the web UI does, and keeps its query.
#[derive(Default)]
struct OpenSearches(HashMap<WindowId, WeakEntity<SearchView>>);

impl Global for OpenSearches {}

/// Shows the search over `workspace`.
pub fn open(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let window_id = window.window_handle().window_id();
    let open = cx
        .default_global::<OpenSearches>()
        .0
        .get(&window_id)
        .and_then(WeakEntity::upgrade);
    if let Some(view) = open {
        view.update(cx, |view, cx| view.focus_input(window, cx));
        return;
    }
    let body = cx.new(|cx| SearchView::new(workspace.clone(), window, cx));
    let focus = body.read(cx).input.read(cx).focus_handle(cx).clone();
    let weak = body.downgrade();
    cx.default_global::<OpenSearches>()
        .0
        .insert(window_id, weak);
    ui::open_modal(
        window,
        cx,
        Modal::new("Search")
            .size(ModalSize::Search)
            .top()
            .bare()
            .closable(false)
            .body(body)
            .focus(focus),
    );
}

/// Opens the note at `path` in its tab and closes the dialog over it. A file
/// that is gone says so instead.
pub(super) fn open_file(
    workspace: &Entity<Workspace>,
    path: &str,
    window: &mut Window,
    cx: &mut App,
) {
    ui::close_modal(window, cx);
    if workspace.read(cx).entry(path).is_none() {
        ui::show_toast(window, cx, ToastKind::Error, "That file no longer exists.");
        return;
    }
    workspace.update(cx, |workspace, cx| {
        workspace.reveal(path, cx);
        workspace.open_path(path, cx);
    });
}

/// Numbers the requests of a view, so that an answer to an old request is
/// dropped when a newer one was asked for.
#[derive(Default)]
pub(super) struct Latest(u64);

impl Latest {
    /// A new request: the one before it is no longer the latest.
    pub(super) fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }

    pub(super) fn is(&self, id: u64) -> bool {
        self.0 == id
    }
}

/// The mode a search runs in: meaning search needs the engine, so without it
/// the search is by keyword whatever the user chose.
fn effective_mode(chosen: SearchMode, semantic: bool) -> SearchMode {
    if semantic {
        chosen
    } else {
        SearchMode::Fts
    }
}

fn mode_label(mode: SearchMode) -> &'static str {
    match mode {
        SearchMode::Hybrid => "Hybrid",
        SearchMode::Semantic => "Semantic",
        SearchMode::Fts => "Keyword",
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The words of a query worth marking in a snippet: at least three letters,
/// and not a common word.
fn terms(query: &str) -> Vec<&str> {
    query
        .split_whitespace()
        .filter(|word| {
            word.chars().count() >= 3
                && !STOP_WORDS
                    .iter()
                    .any(|stop| stop.eq_ignore_ascii_case(word))
        })
        .collect()
}

/// The byte ranges of `text` where one of `terms` occurs as a whole word,
/// ignoring case. Where two terms could match, the first one in the list
/// wins, as the web UI's pattern does.
fn marks(text: &str, terms: &[&str]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let starts_word = !text[..at].chars().next_back().is_some_and(is_word_char);
        let end = starts_word
            .then(|| terms.iter().find_map(|term| match_at(text, at, term)))
            .flatten();
        match end {
            Some(end) => {
                found.push(at..end);
                at = end;
            }
            None => at += c.len_utf8(),
        }
    }
    found
}

/// The end of `term` where it occurs at `at` as a whole word.
fn match_at(text: &str, at: usize, term: &str) -> Option<usize> {
    let mut consumed = 0;
    let mut chars = text[at..].chars();
    for wanted in term.chars() {
        let c = chars.next()?;
        if !c.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
        consumed += c.len_utf8();
    }
    let end = at + consumed;
    let ends_word = !text[end..].chars().next().is_some_and(is_word_char);
    ends_word.then_some(end)
}

/// The heading to show under a hit: none when it repeats the hit's title.
fn distinct_heading(hit: &Hit) -> Option<&str> {
    let heading = hit.heading.trim();
    let title = hit.title.trim();
    (!heading.is_empty() && heading.to_lowercase() != title.to_lowercase()).then_some(heading)
}

/// Whether a key chooses the focused row or button, as Enter and Space do.
pub(super) fn activates(event: &KeyDownEvent) -> bool {
    matches!(event.keystroke.key.as_str(), "enter" | "space")
}

/// The body of the search: the field with the mode, the results, the keys.
struct SearchView {
    workspace: Entity<Workspace>,
    input: Entity<InputState>,
    /// The mode the user picked; the one a search runs in is `effective`.
    mode: SearchMode,
    effective: SearchMode,
    /// The hits of the last answer, and the query they answer.
    hits: Vec<Hit>,
    searched: String,
    degraded: bool,
    loading: bool,
    error: Option<SharedString>,
    /// One focus handle per hit, so that the arrow keys can move between them.
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    latest: Latest,
    /// The pending search: replacing it cancels the one waiting.
    debounce: Option<Task<()>>,
    _subs: [Subscription; 2],
}

impl SearchView {
    fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search the workspace…"));
        let typing = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _: &Entity<InputState>, event: &InputEvent, _, cx| match event {
                InputEvent::Change => this.schedule(cx),
                InputEvent::PressEnter { .. } => this.run(cx),
                _ => {}
            },
        );
        let engine = cx.subscribe(&workspace, |this: &mut Self, _, change: &Changed, cx| {
            if matches!(change, Changed::Status) {
                this.refresh_mode(cx);
            }
        });
        let mode = cx.default_global::<LastMode>().0;
        let mut view = SearchView {
            workspace,
            input,
            mode,
            effective: mode,
            hits: Vec::new(),
            searched: String::new(),
            degraded: false,
            loading: false,
            error: None,
            rows: Vec::new(),
            scroll: ScrollHandle::new(),
            latest: Latest::default(),
            debounce: None,
            _subs: [typing, engine],
        };
        view.effective = view.mode_in_use(cx);
        view
    }

    fn semantic(&self, cx: &App) -> bool {
        self.workspace
            .read(cx)
            .status
            .as_ref()
            .is_some_and(|status| status.adapter.semantic)
    }

    fn mode_in_use(&self, cx: &App) -> SearchMode {
        effective_mode(self.mode, self.semantic(cx))
    }

    /// The mode changed, by the user or by the engine: the search runs again
    /// when the mode a search would run in is another one.
    fn refresh_mode(&mut self, cx: &mut Context<Self>) {
        let effective = self.mode_in_use(cx);
        if effective != self.effective {
            self.effective = effective;
            self.schedule(cx);
        }
        cx.notify();
    }

    fn set_mode(&mut self, mode: SearchMode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.default_global::<LastMode>().0 = mode;
        self.refresh_mode(cx);
    }

    fn focus_input(&self, window: &mut Window, cx: &mut App) {
        let focus = self.input.read(cx).focus_handle(cx).clone();
        window.focus(&focus, cx);
        window.refresh();
    }

    /// Searches 300 ms after the last change: a change in the meantime
    /// replaces the wait.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.debounce = Some(
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                cx.background_executor().timer(DEBOUNCE).await;
                this.update(cx, |this, cx| this.run(cx)).ok();
            }),
        );
    }

    /// Asks the engine for the query now. An empty query clears the results.
    fn run(&mut self, cx: &mut Context<Self>) {
        let id = self.latest.next();
        let query = self.input.read(cx).value().trim().to_string();
        self.error = None;
        if query.is_empty() {
            self.hits.clear();
            self.searched.clear();
            self.degraded = false;
            self.loading = false;
            cx.notify();
            return;
        }
        self.loading = true;
        let workspace = self.workspace.read(cx);
        let call = workspace
            .api()
            .search(workspace.id(), &query, self.effective, LIMIT);
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| this.finish(id, query, answer, cx))
                .ok();
        })
        .detach();
    }

    /// Takes the answer to the search `id` when it is still the latest one.
    /// On a failure the hits of the search before stay on screen, as they do
    /// in the web UI.
    fn finish(
        &mut self,
        id: u64,
        query: String,
        answer: Result<SearchResponse, ApiError>,
        cx: &mut Context<Self>,
    ) {
        if !self.latest.is(id) {
            return;
        }
        self.loading = false;
        match answer {
            Ok(response) => {
                self.hits = response.hits;
                self.degraded = response.degraded;
                self.searched = query;
                while self.rows.len() < self.hits.len() {
                    self.rows.push(cx.focus_handle());
                }
            }
            Err(e) => self.error = Some(e.message.into()),
        }
        cx.notify();
    }

    fn focus_hit(&self, index: usize, window: &mut Window, cx: &mut App) {
        let Some(last) = self.hits.len().checked_sub(1) else {
            return;
        };
        let index = index.min(last);
        window.focus(&self.rows[index], cx);
        self.scroll.scroll_to_item(index);
        window.refresh();
    }

    fn on_input_key(&self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
        if event.keystroke.key == "down" && !self.hits.is_empty() {
            cx.stop_propagation();
            self.focus_hit(0, window, cx);
        }
    }

    fn on_hit_key(
        &self,
        index: usize,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "down" => self.focus_hit(index + 1, window, cx),
            "up" if index == 0 => self.focus_input(window, cx),
            "up" => self.focus_hit(index - 1, window, cx),
            _ if activates(event) => {
                if let Some(hit) = self.hits.get(index) {
                    self.choose(&hit.path.clone(), window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn choose(&self, path: &str, window: &mut Window, cx: &mut App) {
        open_file(&self.workspace, path, window, cx);
    }

    fn hit_row(
        &self,
        index: usize,
        hit: &Hit,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = p.bg_hover;
        let path = hit.path.clone();
        let mut title = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .font_weight(FontWeight::MEDIUM)
            .child(ui::icon(ui::kind_icon(hit.kind, false), px(14.), p.icon).flex_none())
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(hit.title.clone())),
            );
        if let Some(heading) = distinct_heading(hit) {
            title = title.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::NORMAL)
                    .text_color(p.text_muted)
                    .child(SharedString::from(heading.to_owned())),
            );
        }
        let mut row = div()
            .id(("hit", index))
            .track_focus(&self.rows[index])
            .tab_stop(true)
            .flex()
            .flex_col()
            .gap(px(2.))
            .w_full()
            .p(px(8.))
            .rounded(theme::RADIUS)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .focus_visible(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.choose(&path, window, cx);
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                this.on_hit_key(index, event, window, cx);
            }))
            .child(title)
            .child(
                div()
                    .pl(px(20.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(p.text_faint)
                    .truncate()
                    .child(SharedString::from(hit.path.clone())),
            );
        if !hit.snippet.is_empty() {
            row = row.child(snippet(&hit.snippet, &terms(&self.searched), p));
        }
        row
    }
}

/// The snippet of a hit, its matched words marked with the accent. Three
/// lines at most, as the web UI clamps it.
fn snippet(text: &str, words: &[&str], p: &Palette) -> Div {
    let mark = HighlightStyle {
        color: Some(p.text),
        background_color: Some(p.accent_soft),
        ..Default::default()
    };
    let highlights = marks(text, words).into_iter().map(|range| (range, mark));
    div()
        .pl(px(20.))
        .max_h(px(54.))
        .overflow_hidden()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .text_color(p.text_muted)
        .child(StyledText::new(SharedString::from(text.to_owned())).with_highlights(highlights))
}

impl Render for SearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let semantic = self.semantic(cx);
        let weak = cx.weak_entity();
        let options = [SearchMode::Hybrid, SearchMode::Semantic, SearchMode::Fts]
            .into_iter()
            .map(|mode| {
                let weak = weak.clone();
                SelectOption::new(mode_label(mode), mode == self.effective, move |_, cx| {
                    weak.update(cx, |this, cx| this.set_mode(mode, cx)).ok();
                })
            })
            .collect();

        let field = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(48.))
            .px(px(16.))
            .border_b_1()
            .border_color(p.border)
            .child(ui::icon(IconName::Search, px(18.), p.icon))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(16.))
                    .text_color(p.text)
                    .child(Input::new(&self.input).appearance(false).flex_1().min_w_0()),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .text_size(theme::TEXT_SMALL)
                    .child(div().text_color(p.text_muted).child("Mode"))
                    .child(
                        div().w(px(112.)).child(
                            ui::Select::new("search-mode", mode_label(self.effective), options)
                                .disabled(!semantic),
                        ),
                    ),
            );

        let mut form = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_input_key(event, window, cx);
            }))
            .child(field);
        if !semantic {
            form = form.child(
                div()
                    .px(px(16.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(p.text_muted)
                    .child("Search by meaning needs the knowledge engine. Keyword search is used."),
            );
        }

        let mut results = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(4.))
            .min_h_0()
            .max_h(window.viewport_size().height * RESULTS_SHARE);
        if self.degraded {
            results = results.child(ui::notice(
                "The knowledge engine is not ready. This is a plain text search.",
                Tone::Warn,
                None,
                cx,
            ));
        }
        if let Some(error) = &self.error {
            results = results.child(ui::notice(error.clone(), Tone::Danger, None, cx));
        }
        if self.loading && self.hits.is_empty() {
            results = results.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .text_color(p.text_muted)
                    .child(ui::spinner(px(12.), p.text_muted))
                    .child("Searching…"),
            );
        }
        if !self.hits.is_empty() {
            let rows: Vec<_> = self
                .hits
                .iter()
                .enumerate()
                .map(|(index, hit)| self.hit_row(index, hit, &p, cx))
                .collect();
            results = results.child(
                div()
                    .id("search-hits")
                    .track_scroll(&self.scroll)
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .min_h_0()
                    .flex_1()
                    .children(rows)
                    .vertical_scrollbar(&self.scroll),
            );
        }
        if !self.searched.is_empty()
            && !self.loading
            && self.hits.is_empty()
            && self.error.is_none()
        {
            results = results.child(
                div()
                    .px(px(8.))
                    .text_color(p.text_muted)
                    .child(format!("No matches for “{}”.", self.searched)),
            );
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(form)
            .child(results)
            .child(ui::hint_bar(&["↑↓ Select", "↵ Open", "Esc Close"], cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Kind;

    fn hit(title: &str, heading: &str) -> Hit {
        Hit {
            path: format!("{title}.md"),
            title: title.into(),
            kind: Kind::Note,
            snippet: String::new(),
            heading: heading.into(),
            score: 0.0,
        }
    }

    fn marked<'a>(text: &'a str, words: &[&str]) -> Vec<&'a str> {
        marks(text, words)
            .into_iter()
            .map(|range| &text[range])
            .collect()
    }

    #[test]
    fn a_term_is_marked_as_a_whole_word_in_any_case() {
        assert_eq!(
            marked("Data, database and DATA.", &["data"]),
            vec!["Data", "DATA"]
        );
    }

    #[test]
    fn a_term_inside_a_longer_word_or_next_to_an_underscore_is_not_marked() {
        assert!(marked("database my_data datas", &["data"]).is_empty());
    }

    #[test]
    fn the_first_of_several_terms_that_matches_is_the_one_marked() {
        assert_eq!(
            marked("sync the outbox", &["out", "outbox", "sync"]),
            vec!["sync", "outbox"]
        );
    }

    #[test]
    fn marks_keep_their_byte_ranges_in_non_ascii_text() {
        assert_eq!(marked("café notes, café", &["café"]), vec!["café", "café"]);
    }

    #[test]
    fn query_terms_drop_short_words_and_common_words() {
        assert_eq!(
            terms("the  roadmap of Q3 with launch"),
            vec!["roadmap", "launch"]
        );
    }

    #[test]
    fn the_engine_decides_whether_the_chosen_mode_is_used() {
        assert_eq!(effective_mode(SearchMode::Hybrid, false), SearchMode::Fts);
        assert_eq!(
            effective_mode(SearchMode::Semantic, true),
            SearchMode::Semantic
        );
    }

    #[test]
    fn a_heading_that_repeats_the_title_is_not_shown_again() {
        assert_eq!(distinct_heading(&hit("Plan", " plan ")), None);
        assert_eq!(distinct_heading(&hit("Plan", "Budget")), Some("Budget"));
        assert_eq!(distinct_heading(&hit("Plan", "")), None);
    }

    #[test]
    fn an_answer_to_an_old_request_is_not_the_latest() {
        let mut latest = Latest::default();
        let first = latest.next();
        let second = latest.next();
        assert!(!latest.is(first));
        assert!(latest.is(second));
    }
}
