//! The agent's room: the right panel's Agent mode. A head with the mark, the
//! word "Agent" and the scope a request goes to; the thread of runs, oldest
//! first, scrolled to the newest. With no runs, a line and the suggestions the
//! server offers; without a chat model, what to do about it.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, svg, AnyElement, App, Context, Entity, FontWeight, ScrollHandle, SharedString,
    Subscription, Window,
};

use crate::agent::{Agent, AgentChanged};
use crate::api::Run;
use crate::assets;
use crate::assets::IconName;
use crate::dialogs;
use crate::theme::{self, ActivePalette as _};
use crate::ui::agent::{self as parts, Arrivals, Handlers};
use crate::ui::{self, Button, SelectOption};
use crate::workspace::Workspace;

pub struct Room {
    agent: Entity<Agent>,
    workspace: Entity<Workspace>,
    /// The plan ticks of each run: which items the person keeps.
    ticks: HashMap<String, Vec<bool>>,
    /// What arrived while the person watches: the runs and steps that animate.
    arrivals: Arrivals,
    /// The steps each run had when it was last looked at.
    seen: HashMap<String, usize>,
    /// Whether the first answer of the agent came in.
    opened: bool,
    scroll: ScrollHandle,
    /// How far the thread has got when it was last drawn: its runs, steps and answers, so that
    /// it follows what arrives.
    shown: usize,
    _following: Subscription,
}

impl Room {
    pub fn new(agent: Entity<Agent>, workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Room {
        let following = cx.subscribe(&agent, |this: &mut Self, _, _: &AgentChanged, cx| {
            // The first answer is what the room opened with: it does not animate.
            let initial = !this.opened;
            this.opened = true;
            this.note_arrivals(initial, cx);
            cx.notify();
        });
        let agent_loaded = agent.read(cx).state.is_some();
        let mut room = Room {
            agent,
            workspace,
            ticks: HashMap::new(),
            arrivals: Arrivals::default(),
            seen: HashMap::new(),
            scroll: ScrollHandle::new(),
            shown: 0,
            opened: agent_loaded,
            _following: following,
        };
        room.note_arrivals(true, cx);
        room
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

    /// Ticks or unticks one plan item of a run.
    fn tick(&mut self, run: &str, index: usize, value: bool, cx: &mut Context<Self>) {
        let ticks = self.ticks.entry(run.to_owned()).or_default();
        if ticks.len() <= index {
            ticks.resize(index + 1, true);
        }
        ticks[index] = value;
        cx.notify();
    }

    /// The handlers the parts of the thread call: the room keeps the plan ticks.
    fn handlers(&self, cx: &mut Context<Self>) -> Handlers {
        let room = cx.entity().downgrade();
        let tick = Rc::new(
            move |run: &str, index: usize, value: bool, _: &mut Window, cx: &mut App| {
                let run = run.to_owned();
                room.update(cx, |room, cx| room.tick(&run, index, value, cx))
                    .ok();
            },
        );
        parts::handlers(&self.workspace, &self.agent, tick)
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

    /// The button that opens what the agent remembers.
    fn memory_button(&self, cx: &App) -> AnyElement {
        let workspace = self.workspace.clone();
        ui::icon_button(
            "room-memory",
            IconName::Brain,
            "What the agent remembers",
            px(32.),
            cx,
        )
        .on_click(move |_, window, cx| dialogs::memory::open(&workspace, window, cx))
        .into_any_element()
    }

    /// The thread: each run as its request, its steps and its card, then a failed run's retry.
    fn thread(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette().clone();
        let handlers = self.handlers(cx);
        let agent = self.agent.read(cx);
        let runs: Vec<Run> = agent.runs().to_vec();
        let ready = agent.ready();
        let suggestions: Vec<String> = agent
            .state
            .as_ref()
            .map(|state| state.suggestions.clone())
            .unwrap_or_default();
        let error = agent.error.clone();

        let mut column = div().flex().flex_col().gap(px(20.)).p(px(16.));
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
                        Button::new("room-model")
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
        if runs.is_empty() {
            column = column.child(
                div()
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.text_muted)
                    .child("Ask about this workspace, or hand it a job."),
            );
            let mut plain = div().flex().flex_col().items_start().gap(px(4.));
            for (index, text) in suggestions.iter().take(4).enumerate() {
                let (ask, scope) = (text.clone(), self.agent.read(cx).scope.clone());
                let run = handlers.ask.clone();
                plain = plain.child(
                    Button::new(("suggest", index))
                        .label(text.clone())
                        .ghost()
                        .on_click(move |window, cx| run(&ask, &scope, window, cx)),
                );
            }
            return column.child(plain).into_any_element();
        }

        for run in &runs {
            let ticks = self.ticks.get(&run.id).cloned().unwrap_or_default();
            let mut part = div().flex().flex_col().gap(px(12.));
            part = part.child(parts::ask_bubble(&run.ask, &run.scope, &palette));
            if !run.steps.is_empty() {
                part = part.child(parts::steps(run, &self.arrivals, &palette));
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
                                    Button::new(SharedString::from(format!("retry:{id}")))
                                        .label("Try again")
                                        .on_click(move |window, cx| {
                                            retry(&ask, &scope, window, cx)
                                        }),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("forget:{id}")))
                                        .label("Remove")
                                        .ghost()
                                        .on_click(move |window, cx| remove(&id, window, cx)),
                                ),
                        ),
                );
            } else if run.state != "running" {
                part = part.child(parts::card(
                    run,
                    &ticks,
                    true,
                    &handlers,
                    &self.arrivals,
                    cx,
                ));
            }
            column = column.child(part);
        }
        column.into_any_element()
    }
}

impl Render for Room {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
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
        let head = div()
            .h(theme::TOPBAR_H)
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(palette.accent)
                    .child(
                        svg()
                            .data(assets::MARK)
                            .size(px(18.))
                            .text_color(palette.accent_contrast),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(theme::TEXT_UI)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child("Agent"),
            )
            .child(div().flex_1().min_w_0().child(self.scope(cx)))
            .child(self.memory_button(cx));
        let thread = div()
            .id("room-thread")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(self.thread(cx));
        if grew {
            self.scroll.scroll_to_bottom();
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(head)
            .child(thread)
    }
}
