//! The agent's conversation: the head, the runs oldest first in one centred column scrolled to
//! the newest, and the composer at the foot. It shows in the sheet over the window and on the
//! agent's own page. With no runs yet, the greeting, the composer and the suggestions stand in
//! the middle of the view.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, img, px, svg, AnyElement, App, AsyncApp, Context, Div, Entity, EventEmitter,
    Focusable as _, FontWeight, Image, ObjectFit, PathPromptOptions, ScrollHandle, SharedString,
    Subscription, WeakEntity, Window,
};

use crate::agent::{Agent, AgentChanged};
use crate::api::{Run, Shot};
use crate::assets;
use crate::assets::IconName;
use crate::dialogs;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::agent::{self as parts, Arrivals, Full, Fulls, Handlers};
use crate::ui::{self, SelectOption};
use crate::workspace::Workspace;

/// Where the conversation shows: the sheet over the window, or the agent's own page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Sheet,
    Page,
}

/// What the sheet's head asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomEvent {
    /// The close button.
    Close,
    /// "Open as a page".
    OpenPage,
}

/// The widest column of the conversation: the thread, the composer and the greeting.
const COLUMN_W: f32 = 760.;

pub struct Room {
    place: Place,
    agent: Entity<Agent>,
    workspace: Entity<Workspace>,
    input: Entity<TextareaState>,
    /// The plan ticks of each run: which items the person keeps.
    ticks: HashMap<String, Vec<bool>>,
    /// The plan items of each run that are open in full.
    fulls: HashMap<String, Fulls>,
    /// The runs whose folded steps the person opened or closed, and which of the two.
    folds: HashMap<String, bool>,
    /// What arrived while the person watches: the runs and steps that animate.
    arrivals: Arrivals,
    /// The steps each run had when it was last looked at.
    seen: HashMap<String, usize>,
    /// Whether the first answer of the agent came in.
    opened: bool,
    scroll: ScrollHandle,
    /// Whether the thread goes to its newest run at the next draw: when the room opens, and
    /// when the person sends a request.
    pin_bottom: bool,
    /// How far the thread has got when it was last drawn: its runs, steps and answers, so that
    /// it follows what arrives.
    shown: usize,
    /// The pictures the runs' browsers took, by run and file: `None` while one is on its way
    /// or when it is no picture.
    shots: HashMap<(String, String), Option<Arc<Image>>>,
    _subscriptions: Vec<Subscription>,
}

/// The pictures of a run the thread shows: the ones the agent took on purpose, or else the
/// last pages it saw.
fn shown_shots(run: &Run) -> Vec<&Shot> {
    let asked: Vec<&Shot> = run.shots.iter().filter(|shot| shot.asked).collect();
    if !asked.is_empty() {
        return asked;
    }
    let from = run.shots.len().saturating_sub(3);
    run.shots[from..].iter().collect()
}

impl EventEmitter<RoomEvent> for Room {}

impl Room {
    pub fn new(
        agent: Entity<Agent>,
        workspace: Entity<Workspace>,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Room {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ask, or tell Otake what to do")
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
        let submitted = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.run(window, cx);
                }
            },
        );
        let following = cx.subscribe(&agent, |this: &mut Self, _, _: &AgentChanged, cx| {
            // The first answer is what the room opened with: it does not animate.
            let initial = !this.opened;
            this.opened = true;
            this.note_arrivals(initial, cx);
            this.load_shots(cx);
            cx.notify();
        });
        let agent_loaded = agent.read(cx).state.is_some();
        let mut room = Room {
            place,
            agent,
            workspace,
            input,
            ticks: HashMap::new(),
            fulls: HashMap::new(),
            folds: HashMap::new(),
            arrivals: Arrivals::default(),
            seen: HashMap::new(),
            opened: agent_loaded,
            scroll: ScrollHandle::new(),
            pin_bottom: true,
            shown: 0,
            shots: HashMap::new(),
            _subscriptions: vec![submitted, following],
        };
        room.note_arrivals(true, cx);
        room.load_shots(cx);
        room
    }

    /// Fetches the pictures of the runs that are done and not fetched yet.
    fn load_shots(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(String, String)> = self
            .agent
            .read(cx)
            .runs()
            .iter()
            .filter(|run| run.state == "done")
            .flat_map(|run| {
                shown_shots(run)
                    .into_iter()
                    .map(|shot| (run.id.clone(), shot.file.clone()))
            })
            .filter(|key| !self.shots.contains_key(key))
            .collect();
        for key in wanted {
            let call = {
                let workspace = self.workspace.read(cx);
                workspace.api().run_shot(workspace.id(), &key.0, &key.1)
            };
            self.shots.insert(key.clone(), None);
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let image = call.await.ok().and_then(crate::plugins::picture);
                this.update(cx, |this, cx| {
                    this.shots.insert(key, image);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// The pictures of a run, side by side, each with the page it shows under it.
    fn shot_strip(&self, run: &Run, palette: &Palette) -> Option<Div> {
        let mut strip = div().flex().flex_wrap().gap(px(8.));
        let mut any = false;
        for shot in shown_shots(run) {
            let key = (run.id.clone(), shot.file.clone());
            let Some(Some(image)) = self.shots.get(&key) else {
                continue;
            };
            any = true;
            let name = if shot.title.is_empty() {
                &shot.url
            } else {
                &shot.title
            };
            strip = strip.child(
                div()
                    .w(px(220.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .w_full()
                            .h(px(138.))
                            .rounded(theme::RADIUS)
                            .border_1()
                            .border_color(palette.border)
                            .bg(palette.bg_callout)
                            .overflow_hidden()
                            .child(
                                img(image.clone())
                                    .size_full()
                                    .object_fit(ObjectFit::Contain),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::TEXT_CAPTION)
                            .text_color(palette.text_muted)
                            .child(SharedString::from(name.clone())),
                    ),
            );
        }
        any.then_some(strip)
    }

    /// Shows the conversation as the sheet shows it when it opens: at its newest run, with the
    /// cursor in the composer.
    pub fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pin_bottom = true;
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Puts the cursor in the composer.
    pub fn focus_composer(&self, window: &mut Window, cx: &mut App) {
        let handle = self.input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Finds the runs and steps that are new since the room last looked. What is there
    /// `initial` says is the room's baseline: it does not animate.
    fn note_arrivals(&mut self, initial: bool, cx: &App) {
        let runs: Vec<(String, usize)> = self
            .agent
            .read(cx)
            .runs()
            .iter()
            .map(|run| (run.id.clone(), run.steps.len()))
            .collect();
        for (id, steps) in runs {
            match self.seen.get(&id).copied() {
                None => {
                    if !initial {
                        self.arrivals.runs.insert(id.clone());
                    }
                }
                Some(before) if steps > before => {
                    self.arrivals.steps.entry(id.clone()).or_insert(before);
                }
                Some(_) => {}
            }
            self.seen.insert(id, steps);
        }
    }

    /// Starts a run with what is written, when there is something and the agent is free.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let text = text.trim().to_owned();
        let agent = self.agent.read(cx);
        if text.is_empty() || agent.busy() || !agent.ready() || agent.sending > 0 {
            return;
        }
        self.agent.update(cx, |agent, cx| {
            let scope = agent.scope.clone();
            agent.ask(&text, &scope, cx);
        });
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.pin_bottom = true;
        cx.notify();
    }

    /// Ticks or unticks one plan item of a run.
    fn tick(&mut self, run: &str, index: usize, value: bool, cx: &mut Context<Self>) {
        let ticks = self.ticks.entry(run.to_owned()).or_default();
        if ticks.len() <= index {
            ticks.resize(index + 1, true);
        }
        ticks[index] = value;
        cx.notify();
    }

    /// Opens one plan item of a run in full, reading it from the server, or folds it again.
    fn full(&mut self, run: &str, index: usize, cx: &mut Context<Self>) {
        let open = self.fulls.entry(run.to_owned()).or_default();
        if open.remove(&index).is_some() {
            cx.notify();
            return;
        }
        open.insert(index, Full::Reading);
        cx.notify();
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().plan_item(workspace.id(), run, index)
        };
        let run = run.to_owned();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                // Folded again while it was read: nothing is shown.
                let Some(slot) = this
                    .fulls
                    .get_mut(&run)
                    .and_then(|open| open.get_mut(&index))
                else {
                    return;
                };
                *slot = match answer {
                    Ok(parts) => Full::Read(parts),
                    Err(error) => Full::Failed(error.to_string().into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens or folds the steps of a run that has ended.
    fn fold(&mut self, run: &str, open: bool, cx: &mut Context<Self>) {
        self.folds.insert(run.to_owned(), open);
        cx.notify();
    }

    /// The handlers the parts of the thread call: the room keeps the plan ticks.
    fn handlers(&self, cx: &mut Context<Self>) -> Handlers {
        let room = cx.entity().downgrade();
        let tick = {
            let room = room.clone();
            Rc::new(
                move |run: &str, index: usize, value: bool, _: &mut Window, cx: &mut App| {
                    let run = run.to_owned();
                    room.update(cx, |room, cx| room.tick(&run, index, value, cx))
                        .ok();
                },
            )
        };
        let full = Rc::new(
            move |run: &str, index: usize, _: &mut Window, cx: &mut App| {
                let run = run.to_owned();
                room.update(cx, |room, cx| room.full(&run, index, cx)).ok();
            },
        );
        parts::handlers(&self.workspace, &self.agent, tick, full)
    }

    /// The scope select: the whole workspace, then its top-level folders.
    fn scope(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.agent.read(cx).scope.clone();
        let mut folders: Vec<(String, String)> =
            vec![(String::new(), "Whole workspace".to_owned())];
        for entry in &self.workspace.read(cx).entries {
            if entry.kind == crate::api::Kind::Folder && !entry.path.contains('/') {
                folders.push((entry.path.clone(), entry.name.clone()));
            }
        }
        let label = folders
            .iter()
            .find(|(path, _)| *path == current)
            .map_or_else(|| "Whole workspace".to_owned(), |(_, name)| name.clone());
        let options = folders
            .into_iter()
            .map(|(path, name)| {
                let selected = path == current;
                let agent = self.agent.clone();
                SelectOption::new(name, selected, move |_, cx| {
                    let path = path.clone();
                    agent.update(cx, |agent, cx| {
                        agent.scope = path;
                        cx.notify();
                    });
                })
            })
            .collect();
        ui::Select::new("room-scope", label, options).into_any_element()
    }

    /// The agent select, when a plugin brings one: the workspace's own, then the plugins'.
    fn who(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (current, guests) = {
            let agent = self.agent.read(cx);
            (agent.who.clone(), agent.agents().to_vec())
        };
        if guests.is_empty() {
            return None;
        }
        let mut agents: Vec<(String, String)> = vec![(String::new(), "Otake".to_owned())];
        agents.extend(guests.into_iter().map(|guest| (guest.id, guest.name)));
        let label = agents
            .iter()
            .find(|(id, _)| *id == current)
            .map_or_else(|| "Otake".to_owned(), |(_, name)| name.clone());
        let options = agents
            .into_iter()
            .map(|(id, name)| {
                let selected = id == current;
                let agent = self.agent.clone();
                SelectOption::new(name, selected, move |_, cx| {
                    let id = id.clone();
                    agent.update(cx, |agent, cx| {
                        agent.who = id;
                        cx.emit(crate::agent::AgentChanged::Runs);
                        cx.notify();
                    });
                })
            })
            .collect();
        Some(ui::Select::new("room-agent", label, options).into_any_element())
    }

    /// The head: the mark, "Agent", and at the end the buttons. The sheet's head has the
    /// buttons to open the page and to close; the page's head has none of them.
    fn head(&self, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette().clone();
        let workspace = self.workspace.clone();
        let mut head = div()
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(mark_tile(px(32.), px(10.), &palette))
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(theme::TEXT_UI)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child(SharedString::from(self.agent.read(cx).guest().map_or_else(
                        || "Agent".to_owned(),
                        |guest| guest.name.clone(),
                    ))),
            )
            .child(div().flex_1().min_w_0())
            .child(
                ui::icon_button(
                    "room-memory",
                    IconName::Brain,
                    "What the agent remembers",
                    px(32.),
                    cx,
                )
                .on_click(move |_, window, cx| dialogs::memory::open(&workspace, window, cx)),
            );
        match self.place {
            Place::Page => head = head.h(theme::TOPBAR_H),
            Place::Sheet => {
                head = head
                    .h(px(56.))
                    .child(
                        ui::icon_button(
                            "room-page",
                            IconName::Maximize2,
                            "Open as a page",
                            px(32.),
                            cx,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(RoomEvent::OpenPage))),
                    )
                    .child(
                        ui::icon_button("room-close", IconName::X, "Close", px(32.), cx)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(RoomEvent::Close))),
                    );
            }
        }
        head
    }

    /// Picks files on this computer to go with the next request.
    fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        let agent = self.agent.clone();
        window
            .spawn(cx, async move |cx| {
                if let Ok(Ok(Some(files))) = picked.await {
                    agent.update(cx, |agent, cx| agent.attach(files, cx));
                }
            })
            .detach();
    }

    /// The files picked for the next request, each with a button that takes it off.
    fn attached(&self, cx: &mut Context<Self>) -> Option<Div> {
        let palette = cx.palette().clone();
        let (attached, sending) = {
            let agent = self.agent.read(cx);
            (agent.attached.clone(), agent.sending)
        };
        if attached.is_empty() && sending == 0 {
            return None;
        }
        let mut row = div().pl(px(10.)).flex().flex_wrap().gap(px(6.));
        for (index, path) in attached.into_iter().enumerate() {
            let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
            let agent = self.agent.clone();
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(10.))
                    .pr(px(2.))
                    .rounded(px(999.))
                    .bg(palette.bg_tag)
                    .text_size(theme::TEXT_SMALL)
                    .text_color(palette.text_muted)
                    .child(
                        div()
                            .max_w(px(220.))
                            .truncate()
                            .child(SharedString::from(name.clone())),
                    )
                    .child(
                        ui::icon_button(
                            ("room-detach", index),
                            IconName::X,
                            format!("Remove {name}"),
                            px(24.),
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            agent.update(cx, |agent, cx| agent.detach(&path, cx));
                        }),
                    ),
            );
        }
        if sending > 0 {
            row = row.child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(palette.text_muted)
                    .child(SharedString::from(match sending {
                        1 => "Sending 1 file…".to_owned(),
                        n => format!("Sending {n} files…"),
                    })),
            );
        }
        Some(row)
    }

    /// The composer: a card with the text field on top; under it the scope the agent looks at,
    /// "Working…" while it works, and the round send button.
    fn composer(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette().clone();
        let (ready, busy, sending) = {
            let agent = self.agent.read(cx);
            (agent.ready(), agent.busy(), agent.sending > 0)
        };
        let empty = self.input.read(cx).value().is_empty();
        let sendable = ready && !busy && !empty && !sending;
        let view = cx.entity().downgrade();
        let attach = ui::icon_button(
            "room-attach",
            IconName::Paperclip,
            "Attach files: documents, pictures, recordings",
            px(32.),
            cx,
        )
        .on_click(cx.listener(|this, _, window, cx| this.attach(window, cx)));
        let send = parts::send_button("room-send", busy, sendable, &palette, move |window, cx| {
            view.update(cx, |this, cx| this.run(window, cx)).ok();
        });
        let field = div().w_full().min_w_0().text_size(theme::TEXT_UI).child(
            gpui_kit::component::input::Textarea::new(&self.input)
                .appearance(false)
                .disabled(!ready)
                .w_full()
                .min_w_0(),
        );
        let chip = |icon: IconName, select: AnyElement| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child(ui::icon(icon, px(14.), palette.text_muted))
                .child(select)
        };
        // An agent of a plugin works with what its plugin was handed, not with one folder.
        let who = self.who(cx).map(|select| chip(IconName::Puzzle, select));
        let scope = self
            .agent
            .read(cx)
            .guest()
            .is_none()
            .then(|| chip(IconName::Folder, self.scope(cx)));
        // The field keeps 11 px of its own before the text: the row under it lines up with that.
        let tools = div()
            .pl(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .child(attach)
            .children(who)
            .children(scope)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(palette.text_muted)
                    .child(if busy { "Working…" } else { "" }),
            )
            .child(send);
        let card = div()
            .w_full()
            .pl(px(6.))
            .pr(px(10.))
            .pt(px(12.))
            .pb(px(10.))
            .rounded(px(22.))
            .bg(palette.bg)
            .border_1()
            .border_color(palette.border)
            .shadow(palette.shadow())
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(field)
            .children(self.attached(cx))
            .child(tools);
        parts::busy_ring(
            "room-ring",
            div().w_full(),
            card,
            px(22.),
            busy,
            cx.reduce_motion(),
        )
    }

    /// The suggestions the server offers, as pills in a row that wraps.
    fn suggestions(&self, handlers: &Handlers, cx: &mut Context<Self>) -> Option<Div> {
        let palette = cx.palette().clone();
        let suggestions: Vec<String> = self.agent.read(cx).picks();
        if suggestions.is_empty() {
            return None;
        }
        let busy = self.agent.read(cx).busy();
        let mut row = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap(px(8.))
            .mt(px(14.));
        for (index, text) in suggestions.iter().take(4).enumerate() {
            let (ask, scope) = (text.clone(), self.agent.read(cx).scope.clone());
            let run = handlers.ask.clone();
            let hover = palette.bg_hover;
            row = row.child(
                div()
                    .id(("suggest", index))
                    .min_h(px(36.))
                    .px(px(14.))
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .rounded(theme::RADIUS_PILL)
                    .border_1()
                    .border_color(palette.border)
                    .bg(palette.bg)
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.text)
                    .when(!busy, |pill| {
                        pill.cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .on_click(move |_, window, cx| run(&ask, &scope, window, cx))
                    })
                    .child(SharedString::from(text.clone())),
            );
        }
        Some(row)
    }

    /// With no runs yet: the mark, the greeting, the composer and the suggestions, in the middle.
    fn greeting(&self, handlers: &Handlers, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette().clone();
        let name = self.workspace.read(cx).info.name.clone();
        let name = if name.is_empty() {
            "this workspace".to_owned()
        } else {
            name
        };
        // An agent of a plugin greets with its own name and what it is for.
        let (title, line) = match self.agent.read(cx).guest() {
            Some(guest) if guest.description.is_empty() => {
                (guest.name.clone(), format!("An agent of {}.", guest.plugin))
            }
            Some(guest) => (guest.name.clone(), guest.description.clone()),
            None => (
                format!("What should we look at in {name}?"),
                "Ask about the files, or hand over a job. Every change comes as a plan you apply."
                    .to_owned(),
            ),
        };
        let hello = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .text_center()
            .child(mark_tile(px(56.), px(18.), &palette))
            .child(
                div()
                    .mt(px(6.))
                    .text_size(theme::TEXT_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.text_muted)
                    .child(SharedString::from(line)),
            );
        let mut column = div()
            .w_full()
            .max_w(px(COLUMN_W))
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(hello)
            .child(self.composer(cx));
        if let Some(row) = self.suggestions(handlers, cx) {
            column = column.child(row);
        }
        div()
            .flex_1()
            .min_h_0()
            .px(px(24.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(column)
            .into_any_element()
    }

    /// The thread: each run as its request, its steps and its card, then a failed run's retry.
    fn thread(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette().clone();
        let handlers = self.handlers(cx);
        let agent = self.agent.read(cx);
        let runs: Vec<Run> = agent.thread();
        let ready = agent.ready();
        let error = agent.error.clone();

        let mut column = div().w_full().flex().flex_col().gap(px(20.));
        if !ready {
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(theme::TEXT_UI)
                            .text_color(palette.text)
                            .child("No chat model is set up."),
                    )
                    .child(
                        ui::Button::new("room-model")
                            .label("Open chat model settings")
                            .on_click({
                                let workspace = self.workspace.clone();
                                move |window, cx| {
                                    dialogs::settings::open(
                                        &workspace,
                                        Some("sec-chat"),
                                        window,
                                        cx,
                                    )
                                }
                            }),
                    ),
            );
            return column.into_any_element();
        }
        if let Some(error) = error.filter(|_| runs.is_empty()) {
            column = column.child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(palette.danger)
                    .child(error),
            );
        }

        for run in &runs {
            let ticks = self.ticks.get(&run.id).cloned().unwrap_or_default();
            let fulls = self.fulls.get(&run.id).cloned().unwrap_or_default();
            let mut part = div().flex().flex_col().gap(px(12.));
            if let Some(origin) = &run.origin {
                part = part.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .text_size(theme::TEXT_CAPTION)
                        .text_color(palette.text_muted)
                        .child(ui::icon(
                            IconName::CalendarClock,
                            px(14.),
                            palette.text_muted,
                        ))
                        .child(SharedString::from(format!(
                            "Started by the schedule {}",
                            origin.title
                        ))),
                );
            }
            part = part.child(parts::ask_bubble(
                &run.ask,
                &run.scope,
                &run.attached,
                &palette,
            ));
            if run.state == "running" && !run.steps.is_empty() {
                part = part.child(parts::steps(run, &self.arrivals, &palette));
            } else if !run.steps.is_empty() {
                // A failed run shows what it did before it stopped.
                let open = self
                    .folds
                    .get(&run.id)
                    .copied()
                    .unwrap_or(run.state == "failed");
                let (room, id) = (cx.entity().downgrade(), run.id.clone());
                part = part.child(parts::steps_fold(
                    run,
                    open,
                    &self.arrivals,
                    &palette,
                    move |_, cx| {
                        room.update(cx, |room, cx| room.fold(&id, !open, cx)).ok();
                    },
                ));
            } else if run.state == "running" {
                part = part.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.text_muted)
                        .child(ui::spinner(px(12.), palette.accent))
                        .child("Starting"),
                );
            }
            if let Some(question) = &run.waiting {
                // What the run stopped to ask, and the two answers.
                let mut answers = div().flex().gap(px(8.));
                for (label, allow) in [("Allow", true), ("Do not allow", false)] {
                    let (agent, id) = (self.agent.clone(), run.id.clone());
                    let mut button =
                        ui::Button::new(SharedString::from(format!("answer:{allow}:{id}")))
                            .label(label)
                            .small()
                            .on_click(move |_, cx| {
                                agent.update(cx, |agent, cx| {
                                    agent.answer_question(&id, allow, cx);
                                });
                            });
                    if allow {
                        button = button.primary();
                    }
                    answers = answers.child(button);
                }
                part = part.child(
                    div()
                        .w_full()
                        .p(px(12.))
                        .rounded(theme::RADIUS)
                        .bg(palette.warn_soft)
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .text_size(theme::TEXT_UI)
                                .text_color(palette.text)
                                .child(SharedString::from(question.text.clone())),
                        )
                        .child(answers),
                );
            }
            if run.state == "failed" {
                // What went wrong on a tint of the danger colour, and the two ways on.
                let (ask, scope) = (run.ask.clone(), run.scope.clone());
                let (id, retry, remove) = (
                    run.id.clone(),
                    handlers.ask.clone(),
                    handlers.remove.clone(),
                );
                part = part.child(
                    div()
                        .w_full()
                        .p(px(16.))
                        .rounded(theme::RADIUS_LG)
                        .bg(palette.danger_soft)
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(
                            div()
                                .text_size(theme::TEXT_UI)
                                .text_color(palette.text)
                                .child(SharedString::from(
                                    run.error
                                        .clone()
                                        .unwrap_or_else(|| "The agent could not finish.".into()),
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(
                                    ui::Button::new(SharedString::from(format!("retry:{id}")))
                                        .label("Try again")
                                        .on_click(move |window, cx| {
                                            retry(&ask, &scope, window, cx)
                                        }),
                                )
                                .child(
                                    ui::Button::new(SharedString::from(format!("forget:{id}")))
                                        .label("Remove")
                                        .ghost()
                                        .on_click(move |window, cx| remove(&id, window, cx)),
                                ),
                        ),
                );
            } else if run.state != "running" {
                // The pages it saw come before what it made of them.
                if let Some(strip) = self.shot_strip(run, &palette) {
                    part = part.child(strip);
                }
                part = part.child(parts::card(
                    run,
                    &ticks,
                    &fulls,
                    true,
                    &handlers,
                    &self.arrivals,
                    cx,
                ));
                // What the plan still proposes can be left as it is: it then asks no more.
                let open = !run.applying && run.plan.iter().any(|item| item.state == "proposed");
                if open && !run.dismissed {
                    let (agent, id) = (self.agent.clone(), run.id.clone());
                    part = part.child(
                        div().flex().child(
                            ui::Button::new(SharedString::from(format!("leave:{id}")))
                                .label("Leave the changes")
                                .ghost()
                                .small()
                                .on_click(move |_, cx| {
                                    agent.update(cx, |agent, cx| agent.dismiss(&id, cx));
                                }),
                        ),
                    );
                }
            }
            column = column.child(part);
        }
        column.into_any_element()
    }
}

/// The Otake mark on the accent, in a tile of `size` with corners of `radius`.
fn mark_tile(size: gpui_kit::Pixels, radius: gpui_kit::Pixels, palette: &Palette) -> Div {
    let mark = size * 0.56;
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius)
        .bg(palette.accent)
        .child(
            svg()
                .data(assets::MARK)
                .size(mark)
                .text_color(palette.accent_contrast),
        )
}

impl Render for Room {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let progress: usize = self
            .agent
            .read(cx)
            .runs()
            .iter()
            .map(|run| {
                run.steps.len()
                    + usize::from(run.state != "running")
                    + run
                        .plan
                        .iter()
                        .filter(|item| item.state != "proposed")
                        .count()
            })
            .sum::<usize>()
            + self.agent.read(cx).runs().len();
        let grew = progress != self.shown;
        self.shown = progress;
        let placeholder = self.agent.read(cx).hint();
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
        let head = self.head(cx);
        let (ready, error, empty) = {
            let agent = self.agent.read(cx);
            (
                agent.ready(),
                agent.error.is_some(),
                agent.thread().is_empty(),
            )
        };
        let body = if ready && !error && empty {
            let handlers = self.handlers(cx);
            self.greeting(&handlers, cx)
        } else {
            let thread = div()
                .id("room-thread")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .px(px(24.))
                .pt(px(8.))
                .pb(px(28.))
                .child(
                    div()
                        .w_full()
                        .max_w(px(COLUMN_W))
                        .mx_auto()
                        .child(self.thread(cx)),
                );
            let foot = div()
                .flex_none()
                .px(px(24.))
                .pb(px(20.))
                .when(ready, |foot| {
                    foot.child(
                        div()
                            .w_full()
                            .max_w(px(COLUMN_W))
                            .mx_auto()
                            .child(self.composer(cx)),
                    )
                });
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(thread)
                .child(foot)
                .into_any_element()
        };
        if grew || self.pin_bottom {
            self.scroll.scroll_to_bottom();
            self.pin_bottom = false;
        }
        div().size_full().flex().flex_col().child(head).child(body)
    }
}
