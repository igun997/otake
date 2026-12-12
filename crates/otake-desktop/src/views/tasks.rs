//! The tasks of the workspace: everything the agent does, did and is going to do, with where
//! each stands. As a board with a column per status, or as one list; what needs a person comes
//! first in both. From `web/src/lib/views/TasksView.svelte`.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, Context, Div, Entity, FontWeight, SharedString,
    Subscription, WeakEntity, Window,
};

use crate::agent::Agent;
use crate::api::Task;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::times::{format_time, now_ms, relative_time};
use crate::ui::{self, chip, Button, Segmented, Tone};
use crate::views::home::card;
use crate::workspace::Workspace;

/// The statuses in the order they are shown: the id the server gives, the words, the tone of
/// its chip, and what an empty column says.
const STATUSES: [(&str, &str, Tone, &str); 5] = [
    (
        "needs_action",
        "Needs action",
        Tone::Warn,
        "Nothing waits for you.",
    ),
    ("running", "Running", Tone::Accent, "Nothing runs now."),
    (
        "scheduled",
        "Scheduled",
        Tone::Neutral,
        "No schedule has a time to come.",
    ),
    ("done", "Done", Tone::Ok, "Nothing is done yet."),
    ("failed", "Failed", Tone::Danger, "Nothing failed."),
];
/// Cards a column shows before it is asked for the rest.
const COLUMN_FIRST: usize = 12;
/// The narrowest a column gets before the board is scrolled sideways.
const COLUMN_MIN_W: f32 = 176.;

pub struct TasksView {
    workspace: Entity<Workspace>,
    agent: Entity<Agent>,
    /// 0: the board; 1: the list.
    layout: usize,
    /// The status the list is narrowed to (an index of [`STATUSES`]), or all of them.
    only: Option<usize>,
    /// Columns shown whole.
    whole: Vec<usize>,
    _subscriptions: Vec<Subscription>,
}

impl TasksView {
    pub fn new(
        workspace: Entity<Workspace>,
        agent: Entity<Agent>,
        cx: &mut Context<Self>,
    ) -> TasksView {
        let watching = cx.observe(&agent, |_, _, cx| cx.notify());
        TasksView {
            workspace,
            agent,
            layout: 0,
            only: None,
            whole: Vec::new(),
            _subscriptions: vec![watching],
        }
    }

    /// Opens what a task is: the agent's page for a run, the schedules for a time to come.
    fn open(&self, task: &Task, cx: &mut Context<Self>) {
        let schedule = task.is_schedule();
        self.workspace.update(cx, |workspace, cx| {
            if schedule {
                workspace.open_schedules(cx);
            } else {
                workspace.open_agent(cx);
            }
        });
    }

    /// One task: its name, when and who, the schedule behind it, what it needs, and the
    /// buttons that give it. `status`: the chip of its status, for the list.
    fn task(
        &self,
        key: (usize, usize),
        task: &Task,
        status: Option<(&'static str, Tone)>,
        can_write: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let id = SharedString::from(format!("task-{}-{}", key.0, key.1));
        let when = if task.is_schedule() {
            format!("Due {}", relative_time(task.at, now_ms()))
        } else {
            relative_time(task.at, now_ms())
        };
        let about = match (&task.schedule, &task.by) {
            (None, Some(by)) => format!("{when} · {}", by.name),
            _ => when,
        };
        let open = {
            let (this, task) = (this.clone(), task.clone());
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| this.open(&task, cx)).ok();
            }
        };
        let title = div()
            .id(id.clone())
            .flex_1()
            .min_w_0()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.text)
            .cursor_pointer()
            .hover(|title| title.underline())
            .child(SharedString::from(task.name().to_owned()))
            .on_click(open);
        let mut head = div().flex().items_start().gap(px(8.)).child(title);
        if let Some((label, tone)) = status {
            head = head.child(chip(label, tone, cx));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .min_w_0()
            .text_size(theme::TEXT_UI)
            .child(head)
            .child(
                div()
                    .id(SharedString::from(format!("{id}-when")))
                    .text_size(theme::TEXT_CAPTION)
                    .text_color(palette.text_muted)
                    .tooltip({
                        let exact = format_time(task.at);
                        move |window, cx| Tooltip::new(exact.clone()).build(window, cx)
                    })
                    .child(SharedString::from(about)),
            );
        if let Some(schedule) = &task.schedule {
            let line = match (&task.when, task.is_schedule()) {
                (Some(when), true) => when.clone(),
                _ => schedule.title.clone(),
            };
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .min_w_0()
                    .text_size(theme::TEXT_CAPTION)
                    .text_color(palette.text_muted)
                    .child(ui::icon(
                        IconName::CalendarClock,
                        px(13.),
                        palette.text_muted,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(line)),
                    ),
            );
        }
        let says = task
            .question
            .as_ref()
            .map(|question| (question.text.clone(), palette.text))
            .or_else(|| task.error.clone().map(|error| (error, palette.danger)))
            .or_else(|| task.needs.clone().map(|needs| (needs, palette.text)));
        if let Some((text, color)) = says {
            body = body.child(
                div()
                    .mt(px(2.))
                    .text_size(theme::TEXT_SMALL)
                    .text_color(color)
                    .child(SharedString::from(text)),
            );
        }
        if task.status != "needs_action" || !can_write {
            return body;
        }

        let agent = self.agent.clone();
        let mut actions = div().mt(px(6.)).flex().flex_wrap().gap(px(6.));
        if task.question.is_some() {
            for (index, (label, allow)) in [("Allow", true), ("Do not allow", false)]
                .into_iter()
                .enumerate()
            {
                let (agent, run) = (agent.clone(), task.id.clone());
                let mut button = Button::new(SharedString::from(format!("{id}-answer-{index}")))
                    .label(label)
                    .small()
                    .on_click(move |_, cx| {
                        agent.update(cx, |agent, cx| agent.answer_question(&run, allow, cx));
                    });
                if allow {
                    button = button.primary();
                }
                actions = actions.child(button);
            }
        } else {
            if task.changes > 0 {
                let (this, shown) = (this.clone(), task.clone());
                let word = if task.changes == 1 {
                    "change"
                } else {
                    "changes"
                };
                actions = actions.child(
                    Button::new(SharedString::from(format!("{id}-review")))
                        .label(format!("Review {} {word}", task.changes))
                        .primary()
                        .small()
                        .on_click(move |_, cx| {
                            this.update(cx, |this, cx| this.open(&shown, cx)).ok();
                        }),
                );
            }
            let run = task.id.clone();
            actions = actions.child(
                Button::new(SharedString::from(format!("{id}-dismiss")))
                    .label(if task.changes > 0 {
                        "Leave them"
                    } else {
                        "I have seen it"
                    })
                    .ghost()
                    .small()
                    .on_click(move |_, cx| {
                        agent.update(cx, |agent, cx| agent.dismiss(&run, cx));
                    }),
            );
        }
        body.child(actions)
    }

    /// The board: a column per status, side by side.
    fn board(
        &self,
        tasks: &[Task],
        can_write: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let mut board = div().w_full().flex().items_start().gap(px(12.)).pb(px(8.));
        for (at, (status, label, _, empty)) in STATUSES.into_iter().enumerate() {
            let of: Vec<&Task> = tasks.iter().filter(|task| task.status == status).collect();
            let mut column = div()
                .flex_1()
                .min_w(px(COLUMN_MIN_W))
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(10.))
                .rounded(theme::RADIUS_LG)
                .bg(palette.bg_hover)
                .child(
                    div()
                        .px(px(4.))
                        .flex()
                        .justify_between()
                        .text_size(theme::TEXT_SMALL)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text)
                        .child(label)
                        .child(
                            div()
                                .font_weight(FontWeight::NORMAL)
                                .text_color(palette.text_muted)
                                .child(SharedString::from(of.len().to_string())),
                        ),
                );
            if of.is_empty() {
                column = column.child(
                    div()
                        .px(px(4.))
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.text_muted)
                        .child(empty),
                );
            }
            let shown = if self.whole.contains(&at) {
                of.len()
            } else {
                of.len().min(COLUMN_FIRST)
            };
            for (index, task) in of.iter().take(shown).enumerate() {
                column = column.child(
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .rounded(theme::RADIUS)
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.bg_elev)
                        .child(self.task((at, index), task, None, can_write, palette, cx)),
                );
            }
            if shown < of.len() {
                let this = this.clone();
                column = column.child(
                    Button::new(("tasks-whole", at))
                        .label(format!("Show all {}", of.len()))
                        .ghost()
                        .small()
                        .on_click(move |_, cx| {
                            this.update(cx, |this, cx| {
                                this.whole.push(at);
                                cx.notify();
                            })
                            .ok();
                        }),
                );
            }
            board = board.child(column);
        }
        div()
            .id("tasks-board")
            .w_full()
            .overflow_x_scroll()
            .child(board)
            .into_any_element()
    }

    /// The list: every task under each other, with the status as a chip, and the statuses
    /// above it to narrow it to one.
    fn list(
        &self,
        tasks: &[Task],
        can_write: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let filter = |key: usize, label: String, on: bool, pick: Option<usize>| {
            let this = this.clone();
            div()
                .id(("tasks-filter", key))
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(theme::RADIUS_PILL)
                .border_1()
                .border_color(if on {
                    palette.accent_soft
                } else {
                    palette.border
                })
                .when(on, |filter| filter.bg(palette.accent_soft))
                .text_size(theme::TEXT_SMALL)
                .text_color(if on { palette.text } else { palette.text_muted })
                .cursor_pointer()
                .hover(|filter| filter.bg(palette.bg_hover))
                .child(SharedString::from(label))
                .on_click(move |_: &ClickEvent, _, cx| {
                    this.update(cx, |this, cx| {
                        this.only = pick;
                        cx.notify();
                    })
                    .ok();
                })
        };
        let mut filters = div().flex().flex_wrap().gap(px(6.)).child(filter(
            STATUSES.len(),
            format!("All {}", tasks.len()),
            self.only.is_none(),
            None,
        ));
        for (at, (status, label, _, _)) in STATUSES.into_iter().enumerate() {
            let count = tasks.iter().filter(|task| task.status == status).count();
            filters = filters.child(filter(
                at,
                format!("{label} {count}"),
                self.only == Some(at),
                Some(at),
            ));
        }

        let mut rows = div().flex().flex_col();
        let mut shown = 0;
        for (at, (status, label, tone, _)) in STATUSES.into_iter().enumerate() {
            if self.only.is_some_and(|only| only != at) {
                continue;
            }
            for (index, task) in tasks
                .iter()
                .filter(|task| task.status == status)
                .enumerate()
            {
                let row = self.task(
                    (STATUSES.len() + at, index),
                    task,
                    Some((label, tone)),
                    can_write,
                    palette,
                    cx,
                );
                rows = rows.child(
                    div()
                        .py(px(12.))
                        .when(shown > 0, |row| {
                            row.border_t_1().border_color(palette.border_table)
                        })
                        .child(row),
                );
                shown += 1;
            }
        }
        let body = if shown == 0 {
            let empty = self.only.map_or("Nothing here.", |only| STATUSES[only].3);
            div()
                .text_color(palette.text_muted)
                .child(empty)
                .into_any_element()
        } else {
            card(palette).py(px(8.)).child(rows).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(filters)
            .child(body)
            .into_any_element()
    }
}

impl Render for TasksView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let can_write = self.workspace.read(cx).info.can_write();
        let (tasks, error) = {
            let agent = self.agent.read(cx);
            (agent.tasks.clone(), agent.error.clone())
        };
        let this: WeakEntity<Self> = cx.entity().downgrade();

        let head = div()
            .flex()
            .items_end()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(theme::TEXT_TITLE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text)
                            .child("Tasks"),
                    )
                    .child(div().text_color(palette.text_muted).child(
                        "What the agent was asked to do, by a person or by a schedule, and where each stands.",
                    )),
            )
            .child(
                Segmented::new(
                    "tasks-layout",
                    vec!["Board".into(), "List".into()],
                    self.layout,
                )
                .on_change(move |index, _, cx| {
                    this.update(cx, |this, cx| {
                        this.layout = index;
                        cx.notify();
                    })
                    .ok();
                }),
            );

        let body = match (tasks, error) {
            (None, Some(error)) => ui::notice(error, Tone::Danger, None, cx).into_any_element(),
            (None, None) => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(palette.text_muted)
                .child(ui::spinner(px(12.), palette.accent))
                .child("Loading…")
                .into_any_element(),
            (Some(tasks), _) if tasks.is_empty() => {
                let (agent_page, schedules) = (self.workspace.clone(), self.workspace.clone());
                card(&palette)
                    .max_w(px(520.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_color(palette.text).child("No tasks yet."))
                    .child(div().text_color(palette.text_muted).child(
                        "Ask the agent for something, or make a schedule, and it shows here.",
                    ))
                    .child(
                        div()
                            .mt(px(12.))
                            .flex()
                            .gap(px(8.))
                            .child(Button::new("tasks-agent").label("Open the agent").on_click(
                                move |_, cx| {
                                    agent_page.update(cx, |workspace, cx| workspace.open_agent(cx));
                                },
                            ))
                            .child(
                                Button::new("tasks-schedules")
                                    .label("Schedules")
                                    .ghost()
                                    .on_click(move |_, cx| {
                                        schedules.update(cx, |workspace, cx| {
                                            workspace.open_schedules(cx);
                                        });
                                    }),
                            ),
                    )
                    .into_any_element()
            }
            (Some(tasks), _) if self.layout == 0 => self.board(&tasks, can_write, &palette, cx),
            (Some(tasks), _) => self.list(&tasks, can_write, &palette, cx),
        };

        div().id("tasks").size_full().overflow_y_scroll().child(
            div()
                .w_full()
                .p(px(24.))
                .flex()
                .flex_col()
                .gap(px(16.))
                .text_size(theme::TEXT_UI)
                .child(head)
                .child(body),
        )
    }
}
