//! The AI panel of a media file: its state, the description or summary the
//! model wrote, the transcript with the paragraph that plays marked, the
//! speakers, and the meeting minutes. Measures and strings follow
//! `web/src/lib/panels/AiPanel.svelte`. The panel takes the file's meta from
//! the server and looks again when the workspace says it changed.

use std::collections::BTreeMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, relative, App, AsyncWindowContext, ClickEvent, Context, Div, Entity, FontWeight,
    KeyDownEvent, ScrollHandle, Stateful, Subscription, WeakEntity, Window,
};

use super::model::{
    active_line, format_processed, is_busy, minutes_label, mode_label, process_label, progress_for,
    share_of, speaker_label, split, stamp_label, status_label, status_tone, Generated, Line,
};
use super::spelling::Spelling;
use super::text;
use crate::api::{FileMeta, Kind, MediaState, MinutesState, Speaker};
use crate::markdown::{self, Block};
use crate::media::format::format_clock;
use crate::media::player::{Load, Player};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, Button, TextField, ToastKind, Tone};
use crate::workspace::{Changed, Workspace};

/// The generated text is read at the note size, one step under the page.
const GENERATED_TEXT: gpui_kit::Pixels = px(15.);
/// The transcript scrolls inside the panel: this is as tall as it gets.
const TRANSCRIPT_MAX_H: gpui_kit::Pixels = px(360.);

/// A speaker whose name is being typed.
struct Rename {
    id: String,
    input: Entity<InputState>,
    _events: Subscription,
}

pub struct AiPanel {
    pub(super) workspace: Entity<Workspace>,
    pub(super) path: String,
    player: Option<Entity<Player>>,
    /// The file's meta as the server last sent it; `None` until it came.
    meta: Option<FileMeta>,
    /// The generated text, cut at its transcript.
    generated: Generated,
    /// The summary, or the whole text when there is no transcript.
    head: Vec<Block>,
    /// What follows the transcript.
    tail: Vec<Block>,
    /// Loads answer in the order they were asked; only the last one counts.
    load_seq: u64,
    started: bool,
    processing: bool,
    minutes_busy: bool,
    /// A name or spelling was saved in this session: the minutes need writing again.
    pub(super) changed: bool,
    /// The suggestions to check, and the form for a word of the reviewer's own.
    pub(super) spelling: Option<Spelling>,
    rename: Option<Rename>,
    transcript: ScrollHandle,
    /// The transcript paragraph marked as playing, and last kept in view.
    marked: Option<usize>,
    _following: Option<Subscription>,
    _changes: Vec<Subscription>,
}

impl AiPanel {
    /// The panel of the file at `path`, next to its `player` when it has one.
    pub fn new(
        workspace: Entity<Workspace>,
        path: String,
        player: Option<Entity<Player>>,
        cx: &mut Context<Self>,
    ) -> AiPanel {
        let following = player
            .as_ref()
            .map(|player| cx.observe(player, |_, _, cx| cx.notify()));
        AiPanel {
            workspace,
            path,
            player,
            meta: None,
            generated: Generated::default(),
            head: Vec::new(),
            tail: Vec::new(),
            load_seq: 0,
            started: false,
            processing: false,
            minutes_busy: false,
            changed: false,
            spelling: None,
            rename: None,
            transcript: ScrollHandle::new(),
            marked: None,
            _following: following,
            _changes: Vec::new(),
        }
    }

    /// Listens to the workspace and asks for the meta. Needs a window, so it
    /// runs on the first frame rather than in `new`.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.started = true;
        let changes = cx.subscribe_in(
            &self.workspace,
            window,
            |this: &mut Self, _, change: &Changed, window, cx| match change {
                Changed::Meta { path } | Changed::File { path, .. } if *path == this.path => {
                    this.load(window, cx)
                }
                Changed::Tree => this.load(window, cx),
                Changed::Status => cx.notify(),
                _ => {}
            },
        );
        self._changes.push(changes);
        self.load(window, cx);
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_seq += 1;
        let seq = self.load_seq;
        let (api, workspace) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let call = api.meta(&workspace, &self.path);
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if seq != this.load_seq {
                        return;
                    }
                    match answer {
                        Ok(meta) => this.apply(meta, window, cx),
                        // The file is gone: its tab says so.
                        Err(err) if err.status == 404 => {}
                        Err(err) => ui::show_toast(window, cx, ToastKind::Error, err.message),
                    }
                });
            },
        )
        .detach();
    }

    /// Takes meta from the server: the generated text is cut and shown.
    pub(super) fn apply(&mut self, meta: FileMeta, window: &mut Window, cx: &mut Context<Self>) {
        let labels: Vec<String> = meta
            .media
            .as_ref()
            .and_then(|media| media.speakers.as_deref())
            .unwrap_or_default()
            .iter()
            .map(speaker_label)
            .collect();
        let text = meta
            .media
            .as_ref()
            .and_then(|media| media.text.as_deref())
            .unwrap_or_default();
        self.generated = split(text, &labels);
        self.head = markdown::parse(&self.generated.head).blocks;
        self.tail = markdown::parse(&self.generated.tail).blocks;
        let suggestions = meta
            .media
            .as_ref()
            .map_or(&[][..], |media| media.suggestions.as_slice());
        self.sync_spelling(suggestions, window, cx);
        self.meta = Some(meta);
        cx.notify();
    }

    /// The paragraph that plays is marked, and kept in view when it changes.
    fn follow(&mut self, cx: &App) {
        let Some(player) = &self.player else { return };
        let player = player.read(cx);
        if !matches!(player.load(), Load::Ready) {
            return;
        }
        let Some(lines) = &self.generated.transcript else {
            return;
        };
        let active = active_line(lines, player.position());
        if active != self.marked {
            self.marked = active;
            if let Some(index) = active {
                self.transcript.scroll_to_item(index);
            }
        }
    }

    fn process(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.processing {
            return;
        }
        self.processing = true;
        cx.notify();
        let (api, workspace) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let call = api.process_media(&workspace, &self.path);
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.processing = false;
                    match answer {
                        Ok(()) => {
                            ui::show_toast(window, cx, ToastKind::Ok, "Queued for AI processing.");
                            this.load(window, cx);
                        }
                        Err(err) => ui::show_toast(window, cx, ToastKind::Error, err.message),
                    }
                    cx.notify();
                });
            },
        )
        .detach();
    }

    fn create_minutes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.minutes_busy {
            return;
        }
        self.minutes_busy = true;
        cx.notify();
        let (api, workspace) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let call = api.minutes(&workspace, &self.path);
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.minutes_busy = false;
                    match answer {
                        Ok(()) => {}
                        // 409: the minutes are already being written; the reload shows that.
                        Err(err) if err.status == 409 => ui::show_toast(
                            window,
                            cx,
                            ToastKind::Error,
                            "Meeting minutes are already being written.",
                        ),
                        Err(err) => ui::show_toast(window, cx, ToastKind::Error, err.message),
                    }
                    this.load(window, cx);
                    cx.notify();
                });
            },
        )
        .detach();
    }

    fn open_minutes(&self, note: &str, window: &Window, cx: &mut Context<Self>) {
        self.workspace.update(cx, |workspace, cx| {
            if workspace.kind_of(note).is_some() {
                workspace.open_path(note, cx);
            } else {
                ui::show_toast(window, cx, ToastKind::Error, "That file no longer exists.");
            }
        });
    }

    fn start_rename(&mut self, id: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name.to_owned()));
        input.update(cx, |input, cx| input.focus(window, cx));
        let events = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } | InputEvent::Blur => this.commit_rename(window, cx),
                _ => {}
            },
        );
        self.rename = Some(Rename {
            id: id.to_owned(),
            input,
            _events: events,
        });
        cx.notify();
    }

    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.rename = None;
        cx.notify();
    }

    /// Saves the names of all the speakers: the server replaces every name
    /// with the one sent, so the others are sent back as they are.
    fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let name = rename.input.read(cx).value().trim().to_owned();
        let Some(speakers) = self.speakers() else {
            return;
        };
        let Some(current) = speakers.iter().find(|s| s.id == rename.id) else {
            return;
        };
        if name == current.name {
            cx.notify();
            return;
        }
        let names: BTreeMap<String, String> = speakers
            .iter()
            .map(|s| {
                let name = if s.id == rename.id {
                    name.clone()
                } else {
                    s.name.clone()
                };
                (s.id.clone(), name)
            })
            .collect();
        let (api, workspace) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let call = api.set_speakers(&workspace, &self.path, &names);
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    match answer {
                        Ok(meta) => {
                            this.apply(meta, window, cx);
                            this.changed = true;
                        }
                        Err(err) => ui::show_toast(window, cx, ToastKind::Error, err.message),
                    }
                    cx.notify();
                });
            },
        )
        .detach();
        cx.notify();
    }

    fn media(&self) -> Option<&MediaState> {
        self.meta.as_ref()?.media.as_ref()
    }

    fn speakers(&self) -> Option<&[Speaker]> {
        self.media()?.speakers.as_deref()
    }

    /// The progress of this file's transcription, when the server reports it.
    fn progress(&self, cx: &App) -> Option<u8> {
        let workspace = self.workspace.read(cx);
        let status = workspace.status.as_ref()?;
        progress_for(
            &self.path,
            status.media.processing.as_deref(),
            status.media.progress,
        )
    }
}

impl Render for AiPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.started {
            self.start(window, cx);
        }
        self.follow(cx);
        let palette = cx.palette().clone();
        let body = self.body(&palette, cx);
        div()
            .size_full()
            .text_size(theme::TEXT_UI)
            .text_color(palette.text)
            .child(body)
            .overflow_y_scrollbar()
    }
}

impl AiPanel {
    fn body(&self, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let is_pdf = self
            .meta
            .as_ref()
            .is_some_and(|meta| meta.kind == Kind::Pdf);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(16.))
            .child(heading(if is_pdf { "Text" } else { "AI" }, palette));
        let Some(meta) = &self.meta else {
            return body.child(loading(palette));
        };
        let Some(media) = &meta.media else {
            return body.child(loading(palette));
        };
        let status = media.status.as_str();
        let progress = self.progress(cx);

        let mut facts = div().flex().flex_col().gap(px(6.));
        facts = facts.child(fact(
            if is_pdf { "Extraction" } else { "Mode" },
            mode_label(meta.kind, &media.mode),
            palette,
        ));
        facts = facts.child(fact("Status", chip_element(status, progress, cx), palette));
        if let Some(model) = &media.model {
            facts = facts.child(fact(
                "Model",
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(13.))
                    .child(model.clone()),
                palette,
            ));
        }
        if let Some(at) = media.processed_at {
            facts = facts.child(fact("Processed", format_processed(at), palette));
        }
        body = body.child(facts);

        if let (Some(percent), "processing") = (progress, status) {
            body = body.child(progress_row(percent, palette));
        }
        if let Some(error) = &media.error {
            body = body.child(ui::notice(error.clone(), Tone::Danger, None, cx).w_full());
        }
        if let Some(speakers) = media.speakers.as_deref().filter(|s| !s.is_empty()) {
            body = body.child(self.speakers_block(speakers, palette, cx));
        }
        if matches!(meta.kind, Kind::Audio | Kind::Video) && status == "done" {
            body = body.children(self.spelling_block(palette, cx));
        }
        if matches!(meta.kind, Kind::Audio | Kind::Video) {
            body = body.child(self.minutes_block(meta.minutes.as_ref(), palette, cx));
        }
        if media.text.is_some() {
            body = body.child(self.generated_block(palette));
        }
        if !is_pdf {
            body = body.child(self.process_button(status, cx));
        }
        body
    }

    fn minutes_block(
        &self,
        minutes: Option<&MinutesState>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = minutes.map_or("none", |minutes| minutes.status.as_str());
        let running = self.minutes_busy || state == "running";
        let panel = cx.entity();
        let mut block = section(palette).child(heading("Meeting minutes", palette));
        if state == "failed" && !running {
            let message = minutes
                .and_then(|minutes| minutes.error.clone())
                .unwrap_or_else(|| "The minutes could not be created.".into());
            block = block.child(ui::notice(message, Tone::Danger, None, cx).w_full());
        }
        if running {
            let step = minutes
                .filter(|minutes| minutes.status == "running")
                .map_or("", |minutes| minutes.step.as_str());
            block = block.child(
                Button::new("ai-minutes-running")
                    .label(minutes_label(step))
                    .busy(true)
                    .disabled(true),
            );
        } else if let Some(note) = minutes
            .filter(|minutes| state == "done" && minutes.note.is_some())
            .and_then(|minutes| minutes.note.clone())
        {
            let open = {
                let panel = panel.clone();
                move |window: &mut Window, cx: &mut App| {
                    panel.update(cx, |this, cx| this.open_minutes(&note, window, cx))
                }
            };
            let again = {
                let panel = panel.clone();
                move |window: &mut Window, cx: &mut App| {
                    panel.update(cx, |this, cx| this.create_minutes(window, cx))
                }
            };
            block = block.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        Button::new("ai-minutes-open")
                            .label("Open minutes")
                            .primary()
                            .on_click(open),
                    )
                    .child(
                        Button::new("ai-minutes-again")
                            .label("Create again")
                            .on_click(again),
                    ),
            );
            if self.changed {
                block = block.child(hint(
                    "Create again will use the new names and spellings.",
                    palette,
                ));
            }
        } else {
            let label = if state == "failed" {
                "Try again"
            } else {
                "Create meeting minutes"
            };
            let create = {
                let panel = panel.clone();
                move |window: &mut Window, cx: &mut App| {
                    panel.update(cx, |this, cx| this.create_minutes(window, cx))
                }
            };
            block = block.child(
                Button::new("ai-minutes")
                    .label(label)
                    .primary()
                    .on_click(create),
            );
        }
        block
    }

    fn speakers_block(
        &self,
        speakers: &[Speaker],
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let total: u64 = speakers.iter().map(|s| s.seconds).sum();
        let mut list = div().flex().flex_col().gap(px(10.)).w_full();
        for (index, speaker) in speakers.iter().enumerate() {
            let share = share_of(speaker.seconds, total);
            let name = match &self.rename {
                Some(rename) if rename.id == speaker.id => div()
                    .flex_1()
                    .min_w_0()
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" {
                            this.cancel_rename(cx);
                        }
                    }))
                    .child(TextField::new(&rename.input).height(px(28.)))
                    .into_any_element(),
                _ => {
                    let id = speaker.id.clone();
                    let current = speaker.name.clone();
                    let rename = cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.start_rename(&id, &current, window, cx)
                    });
                    div()
                        .id(("ai-speaker", index))
                        .flex_1()
                        .min_w_0()
                        .px(px(4.))
                        .mx(px(-4.))
                        .rounded(theme::RADIUS_SM)
                        .cursor_text()
                        .hover({
                            let hover = palette.bg_hover;
                            move |style| style.bg(hover)
                        })
                        .child(speaker_label(speaker))
                        .on_click(rename)
                        .into_any_element()
                }
            };
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(name)
                            .child(small(&format_clock(speaker.seconds as f64), palette))
                            .child(small(&format!("{}%", share.round()), palette)),
                    )
                    .child(
                        div()
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(palette.bg_hover)
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative((share / 100.) as f32))
                                    .bg(palette.accent),
                            ),
                    ),
            );
        }
        section(palette)
            .child(heading("Speakers", palette))
            .child(list)
    }

    /// The summary, then the transcript with its paragraphs, then the rest.
    fn generated_block(&self, palette: &Palette) -> Div {
        let mut block = div()
            .flex()
            .flex_col()
            .pt(px(16.))
            .border_t_1()
            .border_color(palette.border);
        if !self.head.is_empty() {
            block = block.child(text::blocks(&self.head, palette));
        }
        if let Some(lines) = &self.generated.transcript {
            block = block.child(
                div()
                    .mt(px(16.))
                    .mb(px(4.))
                    .text_size(px(15.75))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child("Transcript"),
            );
            let mut rows = div()
                .id("ai-transcript")
                .flex()
                .flex_col()
                .max_h(TRANSCRIPT_MAX_H)
                .overflow_y_scroll()
                .track_scroll(&self.transcript);
            for (index, line) in lines.iter().enumerate() {
                rows = rows.child(self.line(index, line, self.marked == Some(index), palette));
            }
            block = block.child(rows);
        }
        if !self.tail.is_empty() {
            block = block.child(text::blocks(&self.tail, palette));
        }
        block
    }

    /// One paragraph of the transcript. A paragraph with a time stamp is a
    /// button: a click plays the recording from there.
    fn line(&self, index: usize, line: &Line, marked: bool, palette: &Palette) -> Stateful<Div> {
        let mut row = div()
            .id(("ai-line", index))
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(6.))
            .py(px(4.))
            .rounded(theme::RADIUS_SM)
            .text_size(GENERATED_TEXT)
            .line_height(relative(1.5));
        if marked {
            row = row.bg(palette.accent_soft);
        }
        if let Some(start) = line.start {
            let hover = palette.bg_hover;
            row = row
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(self.seek_to(start));
        }
        let (stamp, text_color) = match line.start {
            Some(start) => (stamp_label(start), palette.text_muted),
            None => (String::new(), palette.text_muted),
        };
        let mut words = div().flex_1().min_w_0().flex().flex_col();
        if let Some(speaker) = &line.speaker {
            words = words.child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.text_muted)
                    .child(speaker.clone()),
            );
        }
        words = words.child(
            div()
                .text_color(if line.start.is_some() {
                    palette.text
                } else {
                    text_color
                })
                .child(line.text.clone()),
        );
        row.child(
            div()
                .w(px(52.))
                .flex_none()
                .pt(px(1.))
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_faint)
                .child(stamp),
        )
        .child(words)
    }

    fn seek_to(&self, start: f64) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let panel = self.player.clone();
        move |_, _, cx| {
            if let Some(player) = &panel {
                player.update(cx, |player, cx| player.seek(start, cx));
            }
        }
    }

    fn process_button(&self, status: &str, cx: &mut Context<Self>) -> Div {
        let panel = cx.entity();
        let busy_status = is_busy(status);
        let process = Button::new("ai-process")
            .label(process_label(status))
            .busy(self.processing)
            .disabled(self.processing || busy_status)
            .on_click(move |window, cx| panel.update(cx, |this, cx| this.process(window, cx)));
        div().self_start().child(process)
    }
}

/// The label over a block: 12 px, medium, muted.
pub(super) fn heading(text: &str, palette: &Palette) -> Div {
    div()
        .text_size(theme::TEXT_SMALL)
        .font_weight(FontWeight::MEDIUM)
        .line_height(relative(1.5))
        .text_color(palette.text_muted)
        .child(text.to_owned())
}

/// A block of the panel: a hairline above, 8 px between its parts.
pub(super) fn section(palette: &Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(8.))
        .pt(px(16.))
        .border_t_1()
        .border_color(palette.border)
}

fn loading(palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_color(palette.text_muted)
        .child(ui::spinner(px(12.), palette.text_muted))
        .child("Loading…")
}

/// A label and its value on one row of the facts: the label is 96 px wide.
fn fact(label: &str, value: impl IntoElement, palette: &Palette) -> Div {
    div()
        .flex()
        .gap(px(12.))
        .child(
            div()
                .w(px(96.))
                .flex_none()
                .text_color(palette.text_muted)
                .child(label.to_owned()),
        )
        .child(div().flex_1().min_w_0().child(value))
}

/// The state of the AI work as a chip, in the tone of the state.
fn chip_element(status: &str, progress: Option<u8>, cx: &App) -> Div {
    ui::chip(status_label(status, progress), status_tone(status), cx)
}

fn progress_row(percent: u8, palette: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(4.))
                .rounded(px(2.))
                .bg(palette.bg_hover)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(f32::from(percent) / 100.))
                        .bg(palette.accent),
                ),
        )
        .child(small(&format!("{percent}%"), palette))
}

pub(super) fn small(text: &str, palette: &Palette) -> Div {
    div()
        .flex_none()
        .text_size(theme::TEXT_SMALL)
        .text_color(palette.text_muted)
        .child(text.to_owned())
}

pub(super) fn hint(text: &str, palette: &Palette) -> Div {
    div()
        .text_size(theme::TEXT_SMALL)
        .text_color(palette.text_muted)
        .child(text.to_owned())
}
