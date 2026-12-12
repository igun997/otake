//! The schedules of the workspace: requests the agent runs by itself. As a calendar of a
//! month, with what runs on each day and what ran, or as a list of the schedules themselves;
//! and the form that makes or changes one, with what its runs may do with no person there.
//! From `web/src/lib/views/SchedulesView.svelte` and `ScheduleDialog.svelte`.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Days, Local, Months, NaiveDate, NaiveTime, TimeZone};
use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AnyElement, App, AsyncApp, ClickEvent, Context, Div, Entity, FontWeight, SharedString,
    Subscription, WeakEntity, Window,
};
use serde_json::{json, Value};

use crate::agent::Agent;
use crate::api::{Grants, Schedule, SchedulePage};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::times::{now_ms, relative_time};
use crate::ui::{
    self, ask_confirm, chip, field, field_hint, icon_button, notice, show_toast, stack, Button,
    Checkbox, ConfirmPrompt, Segmented, Switch, TextField, ToastKind, Tone,
};
use crate::views::home::card;
use crate::workspace::{Changed, Workspace};

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/// How often a schedule runs: the kinds the API knows, and their words.
const KINDS: [(&str, &str); 5] = [
    ("once", "Once"),
    ("daily", "Every day"),
    ("weekly", "Every week"),
    ("monthly", "Every month"),
    ("every", "Every few hours"),
];
const UNITS: [(&str, u32); 3] = [("minutes", 1), ("hours", 60), ("days", 1440)];

/// Something on a day of the calendar: a time a schedule runs, or a run a schedule started.
#[derive(Clone)]
struct Entry {
    at: i64,
    title: String,
    schedule: String,
    /// The run, when it ran already.
    ran: bool,
    status: &'static str,
    tone: Tone,
}

/// The form of a schedule: a new one, or one being changed.
struct Form {
    id: Option<String>,
    ask: Entity<TextareaState>,
    title: Entity<InputState>,
    scope: Entity<InputState>,
    /// An index of [`KINDS`].
    kind: usize,
    date: Entity<InputState>,
    time: Entity<InputState>,
    /// Days of the week, 1 Monday to 7 Sunday.
    days: Vec<u8>,
    day: Entity<InputState>,
    count: Entity<InputState>,
    /// An index of [`UNITS`].
    unit: usize,
    grants: Grants,
    error: Option<SharedString>,
    saving: bool,
}

pub struct SchedulesView {
    workspace: Entity<Workspace>,
    agent: Entity<Agent>,
    /// `None` until the schedules come in.
    page: Option<SchedulePage>,
    error: Option<SharedString>,
    asked: u64,
    /// 0: the calendar; 1: the list.
    layout: usize,
    /// The first day of the month on screen, and the day picked in it.
    month: NaiveDate,
    picked: NaiveDate,
    form: Option<Form>,
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

/// The start of a day of this computer's calendar, in unix milliseconds.
fn day_start(date: NaiveDate) -> i64 {
    Local
        .from_local_datetime(&date.and_time(NaiveTime::MIN))
        .earliest()
        .map_or(0, |at| at.timestamp_millis())
}

fn local(ms: i64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp_millis(ms).map(|at| at.with_timezone(&Local))
}

/// The days a month's grid shows: whole weeks from Monday, around the month.
fn cells(month: NaiveDate) -> Vec<NaiveDate> {
    let lead = u64::from(month.weekday().num_days_from_monday());
    let next = month.checked_add_months(Months::new(1)).unwrap_or(month);
    let in_month = next.signed_duration_since(month).num_days().max(28) as u64;
    let count = (lead + in_month).div_ceil(7) * 7;
    let first = month.checked_sub_days(Days::new(lead)).unwrap_or(month);
    (0..count)
        .filter_map(|index| first.checked_add_days(Days::new(index)))
        .collect()
}

/// What a schedule's runs may do by themselves, in a few words each.
fn allowed(grants: &Grants) -> Vec<String> {
    let mut out = Vec::new();
    if grants.changes {
        out.push("Changes files".to_owned());
    }
    if grants.browser {
        out.push("Uses the browser".to_owned());
    }
    out.extend(
        grants
            .secrets
            .iter()
            .map(|name| format!("Signs in with {name}")),
    );
    out.extend(grants.plugins.iter().map(|id| format!("Plugin {id}")));
    out
}

fn toggled(list: &mut Vec<String>, name: &str, on: bool) {
    list.retain(|known| known != name);
    if on {
        list.push(name.to_owned());
    }
}

impl SchedulesView {
    pub fn new(
        workspace: Entity<Workspace>,
        agent: Entity<Agent>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> SchedulesView {
        let following = cx.subscribe(&workspace, |this: &mut Self, _, change: &Changed, cx| {
            if matches!(change, Changed::Agent { .. } | Changed::Settings) {
                this.load(cx);
            }
        });
        let watching = cx.observe(&agent, |_, _, cx| cx.notify());
        let today = Local::now().date_naive();
        let mut view = SchedulesView {
            workspace,
            agent,
            page: None,
            error: None,
            asked: 0,
            layout: 0,
            month: today.with_day(1).unwrap_or(today),
            picked: today,
            form: None,
            busy: false,
            _subscriptions: vec![following, watching],
        };
        view.load(cx);
        view
    }

    /// Reads the schedules, and the times they run in the weeks the calendar shows.
    fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let shown = cells(self.month);
        let from = shown.first().copied().unwrap_or(self.month);
        let to = shown
            .last()
            .and_then(|last| last.checked_add_days(Days::new(1)))
            .unwrap_or(self.month);
        let call = {
            let workspace = self.workspace.read(cx);
            workspace
                .api()
                .schedules(workspace.id(), day_start(from), day_start(to))
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                match answer {
                    Ok(page) => {
                        this.page = Some(page);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn move_month(&mut self, by: i32, cx: &mut Context<Self>) {
        let moved = if by < 0 {
            self.month.checked_sub_months(Months::new(1))
        } else {
            self.month.checked_add_months(Months::new(1))
        };
        self.month = moved.unwrap_or(self.month);
        self.load(cx);
        cx.notify();
    }

    fn show_today(&mut self, cx: &mut Context<Self>) {
        let today = Local::now().date_naive();
        self.month = today.with_day(1).unwrap_or(today);
        self.picked = today;
        self.load(cx);
        cx.notify();
    }

    /// What runs and what ran, by day.
    fn entries(&self, cx: &App) -> BTreeMap<NaiveDate, Vec<Entry>> {
        let mut all: Vec<Entry> = Vec::new();
        if let Some(page) = &self.page {
            for due in &page.occurrences {
                let title = page
                    .schedules
                    .iter()
                    .find(|schedule| schedule.id == due.schedule)
                    .map_or("Schedule", |schedule| schedule.title.as_str());
                all.push(Entry {
                    at: due.at,
                    title: title.to_owned(),
                    schedule: due.schedule.clone(),
                    ran: false,
                    status: "Scheduled",
                    tone: Tone::Neutral,
                });
            }
        }
        for task in self.agent.read(cx).tasks.iter().flatten() {
            let (Some(origin), false) = (&task.schedule, task.is_schedule()) else {
                continue;
            };
            let (status, tone) = match task.status.as_str() {
                "running" => ("Running", Tone::Accent),
                "needs_action" => ("Needs action", Tone::Warn),
                "failed" => ("Failed", Tone::Danger),
                _ => ("Done", Tone::Ok),
            };
            all.push(Entry {
                at: task.at,
                title: origin.title.clone(),
                schedule: origin.schedule.clone(),
                ran: true,
                status,
                tone,
            });
        }
        all.sort_by_key(|entry| entry.at);
        let mut days: BTreeMap<NaiveDate, Vec<Entry>> = BTreeMap::new();
        for entry in all {
            if let Some(at) = local(entry.at) {
                days.entry(at.date_naive()).or_default().push(entry);
            }
        }
        days
    }

    /// Opens the form: empty for a new schedule, or filled from the one being changed.
    fn edit(&mut self, schedule: Option<&Schedule>, window: &mut Window, cx: &mut Context<Self>) {
        let when = schedule.map(|schedule| schedule.when.clone());
        let text = |key: &str| {
            when.as_ref()
                .and_then(|when| when.get(key))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let number = |key: &str| {
            when.as_ref()
                .and_then(|when| when.get(key))
                .and_then(Value::as_u64)
        };
        let kind = text("kind")
            .and_then(|kind| KINDS.iter().position(|(id, _)| *id == kind))
            .unwrap_or(1);
        let once = number("at")
            .and_then(|at| local(at as i64))
            .unwrap_or_else(|| Local::now() + chrono::Duration::hours(1));
        let minutes = number("minutes").unwrap_or(120) as u32;
        let unit = if minutes.is_multiple_of(1440) {
            2
        } else if minutes.is_multiple_of(60) {
            1
        } else {
            0
        };
        let days = when
            .as_ref()
            .and_then(|when| when.get("days"))
            .and_then(Value::as_array)
            .map(|days| {
                days.iter()
                    .filter_map(Value::as_u64)
                    .map(|day| day as u8)
                    .collect()
            })
            .unwrap_or_else(|| vec![1]);
        let ask = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(schedule.map(|schedule| schedule.ask.clone()).unwrap_or_default())
                .placeholder("Open the sales dashboard, take a picture of it and write this week's figures into Reports.")
                .auto_grow(3, 8)
        });
        let mut input = |value: String, placeholder: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder)
            })
        };
        self.form = Some(Form {
            id: schedule.map(|schedule| schedule.id.clone()),
            ask,
            title: input(
                schedule
                    .map(|schedule| schedule.title.clone())
                    .unwrap_or_default(),
                "Weekly sales report",
            ),
            scope: input(
                schedule
                    .map(|schedule| schedule.scope.clone())
                    .unwrap_or_default(),
                "The whole workspace",
            ),
            kind,
            date: input(once.format("%Y-%m-%d").to_string(), "2026-12-31"),
            time: input(
                text("time").unwrap_or_else(|| {
                    if kind == 0 {
                        once.format("%H:%M").to_string()
                    } else {
                        "08:00".to_owned()
                    }
                }),
                "08:00",
            ),
            days,
            day: input(number("day").unwrap_or(1).to_string(), "1"),
            count: input((minutes / UNITS[unit].1).to_string(), "2"),
            unit,
            grants: schedule
                .map(|schedule| schedule.grants.clone())
                .unwrap_or_default(),
            error: None,
            saving: false,
        });
        cx.notify();
    }

    /// The form as the API takes it, or what is wrong with it.
    fn draft(form: &Form, cx: &App) -> Result<Value, String> {
        let read = |input: &Entity<InputState>| input.read(cx).value().trim().to_owned();
        let ask = form.ask.read(cx).value().trim().to_owned();
        if ask.is_empty() {
            return Err("Say what the agent should do.".to_owned());
        }
        let time = read(&form.time);
        let clock = NaiveTime::parse_from_str(&time, "%H:%M")
            .map_err(|_| "Write the time as 08:30 or 17:00.".to_owned());
        let when = match KINDS[form.kind].0 {
            "once" => {
                let date = NaiveDate::parse_from_str(&read(&form.date), "%Y-%m-%d")
                    .map_err(|_| "Write the date as 2026-12-31.".to_owned())?;
                let at = Local
                    .from_local_datetime(&date.and_time(clock?))
                    .earliest()
                    .ok_or("That time does not exist on that day.")?;
                json!({"kind": "once", "at": at.timestamp_millis()})
            }
            "daily" => {
                clock?;
                json!({"kind": "daily", "time": time})
            }
            "weekly" => {
                clock?;
                if form.days.is_empty() {
                    return Err("Pick at least one day of the week.".to_owned());
                }
                let mut days = form.days.clone();
                days.sort_unstable();
                json!({"kind": "weekly", "days": days, "time": time})
            }
            "monthly" => {
                clock?;
                let day: u8 = read(&form.day)
                    .parse()
                    .ok()
                    .filter(|day| (1..=31).contains(day))
                    .ok_or("The day of the month is a number from 1 to 31.")?;
                json!({"kind": "monthly", "day": day, "time": time})
            }
            _ => {
                let count: u32 = read(&form.count)
                    .parse()
                    .ok()
                    .filter(|count| *count > 0)
                    .ok_or("Write how often as a whole number.")?;
                json!({"kind": "every", "minutes": count.saturating_mul(UNITS[form.unit].1)})
            }
        };
        Ok(json!({
            "title": read(&form.title),
            "ask": ask,
            "scope": read(&form.scope),
            "when": when,
            "grants": form.grants,
        }))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        if form.saving {
            return;
        }
        let draft = match Self::draft(form, cx) {
            Ok(draft) => draft,
            Err(why) => {
                form.error = Some(why.into());
                cx.notify();
                return;
            }
        };
        form.error = None;
        form.saving = true;
        let call = {
            let workspace = self.workspace.read(cx);
            workspace
                .api()
                .save_schedule(workspace.id(), form.id.as_deref(), draft)
        };
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, _, cx| {
                match answer {
                    Ok(_) => {
                        this.form = None;
                        this.load(cx);
                    }
                    Err(error) => {
                        if let Some(form) = this.form.as_mut() {
                            form.saving = false;
                            form.error = Some(error.message.into());
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove(&mut self, id: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_confirm(
            window,
            cx,
            ConfirmPrompt::new(
                "Remove this schedule?",
                format!("\"{title}\" runs no more. What its runs did stays."),
            )
            .ok("Remove")
            .danger(),
        );
        let (api, workspace) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let outcome = api.delete_schedule(&workspace, &id).await;
            this.update_in(cx, |this, window, cx| match outcome {
                Ok(()) => {
                    this.form = None;
                    this.load(cx);
                }
                Err(error) => show_toast(window, cx, ToastKind::Error, error.message),
            })
            .ok();
        })
        .detach();
    }

    /// Switches a schedule on or off.
    fn switch(&mut self, id: &str, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace
                .api()
                .save_schedule(workspace.id(), Some(id), json!({"enabled": enabled}))
        };
        self.busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => this.load(cx),
                    Err(error) => show_toast(window, cx, ToastKind::Error, error.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs a schedule now and shows the run on the agent's page.
    fn run_now(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().run_schedule(workspace.id(), id)
        };
        self.busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match answer {
                    Ok(_) => {
                        this.agent.update(cx, |agent, cx| agent.load(cx));
                        this.workspace
                            .update(cx, |workspace, cx| workspace.open_agent(cx));
                    }
                    Err(error) => show_toast(window, cx, ToastKind::Error, error.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The month as a grid of days, each with what runs on it, and the picked day beside it.
    fn calendar(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let days = self.entries(cx);
        let today = Local::now().date_naive();

        let step = |id: &'static str, icon: IconName, label: &'static str, by: i32| {
            let this = this.clone();
            icon_button(id, icon, label, px(28.), cx).on_click(move |_: &ClickEvent, _, cx| {
                this.update(cx, |this, cx| this.move_month(by, cx)).ok();
            })
        };
        let to_today = this.clone();
        let bar = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child(SharedString::from(self.month.format("%B %Y").to_string())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(Button::new("month-today").label("Today").small().on_click(
                        move |_, cx| {
                            to_today.update(cx, |this, cx| this.show_today(cx)).ok();
                        },
                    ))
                    .child(step(
                        "month-before",
                        IconName::ChevronLeft,
                        "Month before",
                        -1,
                    ))
                    .child(step(
                        "month-after",
                        IconName::ChevronRight,
                        "Month after",
                        1,
                    )),
            );

        let mut grid = div()
            .flex()
            .flex_col()
            .rounded(theme::RADIUS_LG)
            .border_1()
            .border_color(palette.border)
            .overflow_hidden()
            .child(div().flex().children(WEEKDAYS.into_iter().map(|name| {
                div()
                    .flex_1()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(theme::TEXT_CAPTION)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.text_muted)
                    .child(name)
            })));
        let shown = cells(self.month);
        for (row, week) in shown.chunks(7).enumerate() {
            let mut line = div().flex().border_t_1().border_color(palette.border);
            for (column, date) in week.iter().copied().enumerate() {
                let entries = days.get(&date).map_or(&[][..], Vec::as_slice);
                let outside = date.month() != self.month.month();
                let number = div()
                    .min_w(px(24.))
                    .h(px(24.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme::RADIUS_PILL)
                    .text_size(theme::TEXT_SMALL)
                    .text_color(if outside {
                        palette.text_faint
                    } else {
                        palette.text
                    })
                    .when(date == today, |number| {
                        number
                            .bg(palette.accent)
                            .text_color(palette.accent_contrast)
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(SharedString::from(date.day().to_string()));
                let mut cell = div()
                    .id(("day", row * 7 + column))
                    .flex_1()
                    .min_w_0()
                    .min_h(px(86.))
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .cursor_pointer()
                    .when(column > 0, |cell| {
                        cell.border_l_1().border_color(palette.border)
                    })
                    .when(date == self.picked, |cell| cell.bg(palette.accent_soft))
                    .hover(|cell| cell.bg(palette.bg_hover))
                    .child(div().flex().child(number));
                for entry in entries.iter().take(2) {
                    let dot = match entry.tone {
                        Tone::Ok => palette.ok,
                        Tone::Danger => palette.danger,
                        Tone::Warn => palette.warn,
                        _ => palette.accent,
                    };
                    let time = local(entry.at)
                        .map(|at| at.format("%H:%M").to_string())
                        .unwrap_or_default();
                    cell = cell.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .min_w_0()
                            .text_size(theme::TEXT_CAPTION)
                            .text_color(palette.text)
                            .child(div().size(px(7.)).flex_none().rounded_full().bg(dot))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(format!("{time} {}", entry.title))),
                            ),
                    );
                }
                if entries.len() > 2 {
                    cell = cell.child(
                        div()
                            .text_size(theme::TEXT_CAPTION)
                            .text_color(palette.text_muted)
                            .child(SharedString::from(format!("{} more", entries.len() - 2))),
                    );
                }
                let pick = this.clone();
                line = line.child(cell.on_click(move |_: &ClickEvent, _, cx| {
                    pick.update(cx, |this, cx| {
                        this.picked = date;
                        cx.notify();
                    })
                    .ok();
                }));
            }
            grid = grid.child(line);
        }

        let mut day = card(palette)
            .w(px(280.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child(SharedString::from(
                        self.picked.format("%A, %B %-d").to_string(),
                    )),
            );
        let of_day = days.get(&self.picked).cloned().unwrap_or_default();
        if of_day.is_empty() {
            day = day.child(
                div()
                    .text_color(palette.text_muted)
                    .child("Nothing runs on this day."),
            );
        }
        for (index, entry) in of_day.into_iter().enumerate() {
            let time = local(entry.at)
                .map(|at| at.format("%H:%M").to_string())
                .unwrap_or_default();
            let open = this.clone();
            let (ran, schedule) = (entry.ran, entry.schedule.clone());
            day = day.child(
                div()
                    .id(("day-entry", index))
                    .min_h(px(36.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(theme::RADIUS)
                    .cursor_pointer()
                    .hover(|row| row.bg(palette.bg_hover))
                    .child(
                        div()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(palette.text_muted)
                            .child(SharedString::from(time)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(palette.text)
                            .child(SharedString::from(entry.title.clone())),
                    )
                    .child(chip(entry.status, entry.tone, cx))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        open.update(cx, |this, cx| {
                            if ran {
                                this.workspace
                                    .update(cx, |workspace, cx| workspace.open_agent(cx));
                                return;
                            }
                            let found = this.page.as_ref().and_then(|page| {
                                page.schedules
                                    .iter()
                                    .find(|known| known.id == schedule)
                                    .cloned()
                            });
                            if let Some(found) = found {
                                this.edit(Some(&found), window, cx);
                            }
                        })
                        .ok();
                    }),
            );
        }

        div()
            .flex()
            .items_start()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(bar)
                    .child(grid),
            )
            .child(day)
            .into_any_element()
    }

    /// The schedules themselves: when each runs, what it may do, and its switch.
    fn list(
        &self,
        page: &SchedulePage,
        can_write: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this: WeakEntity<Self> = cx.entity().downgrade();
        if page.schedules.is_empty() {
            return card(palette)
                .max_w(px(520.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_color(palette.text).child("No schedule yet."))
                .child(div().text_color(palette.text_muted).child(
                    "Make one here, or ask the agent in plain words: \"Every Monday at 8, write a summary of last week.\"",
                ))
                .into_any_element();
        }
        let now = now_ms();
        let mut rows = div().flex().flex_col();
        for (index, schedule) in page.schedules.iter().enumerate() {
            let mut meta = if !schedule.enabled {
                "Switched off".to_owned()
            } else {
                match schedule.next {
                    Some(next) => format!("Next {}", relative_time(next, now)),
                    None => "Runs no more".to_owned(),
                }
            };
            if let Some(last) = schedule.last {
                meta.push_str(&format!(" · last ran {}", relative_time(last, now)));
            }
            match (&schedule.by, schedule.by_agent) {
                (Some(by), true) => meta.push_str(&format!(" · made by the agent for {}", by.name)),
                (None, true) => meta.push_str(" · made by the agent"),
                (Some(by), false) => meta.push_str(&format!(" · by {}", by.name)),
                (None, false) => {}
            }
            let may = allowed(&schedule.grants);
            let mut chips = div().mt(px(2.)).flex().flex_wrap().gap(px(4.));
            if may.is_empty() {
                chips = chips.child(chip("Reads and answers only", Tone::Neutral, cx));
            }
            for text in may {
                chips = chips.child(chip(text, Tone::Accent, cx));
            }
            let edit = {
                let (this, schedule) = (this.clone(), schedule.clone());
                move |window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| this.edit(Some(&schedule), window, cx))
                        .ok();
                }
            };
            let title_edit = edit.clone();
            let mut main = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .id(("schedule-title", index))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if schedule.enabled {
                            palette.text
                        } else {
                            palette.text_muted
                        })
                        .cursor_pointer()
                        .hover(|title| title.underline())
                        .child(SharedString::from(schedule.title.clone()))
                        .on_click(move |_: &ClickEvent, window, cx| title_edit(window, cx)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_color(palette.text)
                        .child(ui::icon(IconName::CalendarClock, px(14.), palette.icon))
                        .child(SharedString::from(schedule.text.clone())),
                )
                .child(
                    div()
                        .text_size(theme::TEXT_CAPTION)
                        .text_color(palette.text_muted)
                        .child(SharedString::from(meta)),
                )
                .child(chips);
            if let Some(note) = &schedule.note {
                main = main.child(notice(note.clone(), Tone::Warn, None, cx));
            }
            let mut row = div()
                .py(px(14.))
                .flex()
                .items_start()
                .gap(px(12.))
                .when(index > 0, |row| {
                    row.border_t_1().border_color(palette.border_table)
                })
                .child(main);
            if can_write {
                let (switch, run) = (this.clone(), this.clone());
                let (switch_id, run_id) = (schedule.id.clone(), schedule.id.clone());
                row = row.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Switch::new(("schedule-on", index), schedule.enabled)
                                .disabled(self.busy)
                                .on_change(move |on, window, cx| {
                                    switch
                                        .update(cx, |this, cx| {
                                            this.switch(&switch_id, on, window, cx);
                                        })
                                        .ok();
                                }),
                        )
                        .child(
                            Button::new(("schedule-run", index))
                                .label("Run now")
                                .icon(IconName::Play)
                                .small()
                                .disabled(self.busy || self.agent.read(cx).busy())
                                .on_click(move |window, cx| {
                                    run.update(cx, |this, cx| this.run_now(&run_id, window, cx))
                                        .ok();
                                }),
                        )
                        .child(
                            Button::new(("schedule-change", index))
                                .label("Change")
                                .ghost()
                                .small()
                                .on_click(edit),
                        ),
                );
            }
            rows = rows.child(row);
        }
        card(palette).py(px(6.)).child(rows).into_any_element()
    }

    /// The form that makes or changes a schedule.
    fn form(
        &self,
        form: &Form,
        page: &SchedulePage,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let change = |apply: fn(&mut Form, usize)| {
            let this = this.clone();
            move |index: usize, _: &mut Window, cx: &mut App| {
                this.update(cx, |this, cx| {
                    if let Some(form) = this.form.as_mut() {
                        apply(form, index);
                    }
                    cx.notify();
                })
                .ok();
            }
        };
        let kind = KINDS[form.kind].0;

        let mut when = stack().child(field(
            "How often",
            Segmented::new(
                "schedule-kind",
                KINDS.iter().map(|(_, label)| (*label).into()).collect(),
                form.kind,
            )
            .on_change(change(|form, index| form.kind = index)),
            cx,
        ));
        match kind {
            "once" => {
                when = when.child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(div().flex_1().child(field(
                            "Date (year-month-day)",
                            TextField::new(&form.date),
                            cx,
                        )))
                        .child(
                            div()
                                .flex_1()
                                .child(field("Time", TextField::new(&form.time), cx)),
                        ),
                );
            }
            "every" => {
                when = when
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(10.))
                            .child(div().w(px(120.)).child(field(
                                "Every",
                                TextField::new(&form.count),
                                cx,
                            )))
                            .child(
                                Segmented::new(
                                    "schedule-unit",
                                    UNITS.iter().map(|(label, _)| (*label).into()).collect(),
                                    form.unit,
                                )
                                .on_change(change(|form, index| form.unit = index)),
                            ),
                    )
                    .child(field_hint("Every 15 minutes at the least.", cx));
            }
            _ => {
                let mut line = div().flex().gap(px(10.));
                if kind == "monthly" {
                    line = line.child(div().w(px(160.)).child(field(
                        "Day of the month",
                        TextField::new(&form.day),
                        cx,
                    )));
                }
                when = when.child(line.child(div().w(px(160.)).child(field(
                    "Time (24 hours)",
                    TextField::new(&form.time),
                    cx,
                ))));
                if kind == "weekly" {
                    let mut days = div().flex().flex_wrap().gap_x(px(14.)).gap_y(px(4.));
                    for (index, name) in WEEKDAYS.into_iter().enumerate() {
                        let day = index as u8 + 1;
                        let this = this.clone();
                        days = days.child(
                            Checkbox::new(format!("schedule-day-{day}"), form.days.contains(&day))
                                .label(name)
                                .on_change(move |on, _, cx| {
                                    this.update(cx, |this, cx| {
                                        if let Some(form) = this.form.as_mut() {
                                            form.days.retain(|known| *known != day);
                                            if on {
                                                form.days.push(day);
                                            }
                                        }
                                        cx.notify();
                                    })
                                    .ok();
                                }),
                        );
                    }
                    when = when.child(days);
                }
                if kind == "monthly" {
                    when = when.child(field_hint(
                        "A month without that day runs on its last day.",
                        cx,
                    ));
                }
            }
        }

        // What can be ticked: what this person may give, and what the schedule already holds.
        let may = &page.may_grant;
        let grant = |name: String,
                     label: String,
                     on: bool,
                     allowed: bool,
                     apply: fn(&mut Grants, &str, bool)| {
            let this = this.clone();
            let key = name.clone();
            Checkbox::new(format!("schedule-may-{name}"), on)
                .label(label)
                .disabled(!allowed && !on)
                .on_change(move |on, _, cx| {
                    this.update(cx, |this, cx| {
                        if let Some(form) = this.form.as_mut() {
                            apply(&mut form.grants, &key, on);
                        }
                        cx.notify();
                    })
                    .ok();
                })
        };
        let mut grants = stack()
            .child(field_hint(
                "Nobody is there when a schedule runs. It always reads the workspace and answers. Anything else it does only when it is ticked here; what is not ticked stops and waits for you under Tasks.",
                cx,
            ))
            .child(grant(
                "changes".into(),
                "Change the workspace: write, move and remove files".into(),
                form.grants.changes,
                may.changes,
                |grants, _, on| grants.changes = on,
            ));
        if page.browser || form.grants.browser {
            grants = grants.child(grant(
                "browser".into(),
                "Use the browser on the sites of this workspace".into(),
                form.grants.browser,
                may.browser,
                |grants, _, on| grants.browser = on,
            ));
        }
        let mut secrets: Vec<&String> = may.secrets.iter().chain(&form.grants.secrets).collect();
        secrets.sort();
        secrets.dedup();
        for name in secrets {
            grants = grants.child(grant(
                format!("secret:{name}"),
                format!("Sign in with {name} from the vault"),
                form.grants.secrets.contains(name),
                may.secrets.contains(name),
                |grants, key, on| {
                    toggled(&mut grants.secrets, key.trim_start_matches("secret:"), on);
                },
            ));
        }
        let mut plugins: Vec<&String> = may.plugins.iter().chain(&form.grants.plugins).collect();
        plugins.sort();
        plugins.dedup();
        for id in plugins {
            grants = grants.child(grant(
                format!("plugin:{id}"),
                format!("Let the plugin {id} make its changes"),
                form.grants.plugins.contains(id),
                may.plugins.contains(id),
                |grants, key, on| {
                    toggled(&mut grants.plugins, key.trim_start_matches("plugin:"), on);
                },
            ));
        }

        let group = |title: &'static str, body: Div| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .rounded(theme::RADIUS)
                .border_1()
                .border_color(palette.border)
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.text)
                        .child(title),
                )
                .child(body)
        };

        let (cancel, save) = (this.clone(), this.clone());
        let mut actions = div().flex().items_center().gap(px(8.));
        if let Some(id) = form.id.clone() {
            let remove = this.clone();
            let title = form.title.read(cx).value().to_string();
            actions = actions.child(
                Button::new("schedule-remove")
                    .label("Remove")
                    .ghost()
                    .danger()
                    .on_click(move |window, cx| {
                        remove
                            .update(cx, |this, cx| {
                                this.remove(id.clone(), title.clone(), window, cx);
                            })
                            .ok();
                    }),
            );
        }
        actions = actions
            .child(div().flex_1())
            .child(
                Button::new("schedule-cancel")
                    .label("Cancel")
                    .ghost()
                    .on_click(move |_, cx| {
                        cancel
                            .update(cx, |this, cx| {
                                this.form = None;
                                cx.notify();
                            })
                            .ok();
                    }),
            )
            .child(
                Button::new("schedule-save")
                    .label(if form.id.is_some() {
                        "Save changes"
                    } else {
                        "Make the schedule"
                    })
                    .primary()
                    .busy(form.saving)
                    .disabled(form.saving)
                    .on_click(move |window, cx| {
                        save.update(cx, |this, cx| this.save(window, cx)).ok();
                    }),
            );

        let mut body = card(palette)
            .max_w(px(640.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .child(if form.id.is_some() {
                        "Change the schedule"
                    } else {
                        "New schedule"
                    }),
            )
            .child(field(
                "What should the agent do?",
                div()
                    .w_full()
                    .rounded(theme::RADIUS)
                    .border_1()
                    .border_color(palette.border_strong)
                    .bg(palette.bg_input)
                    .child(
                        Textarea::new(&form.ask)
                            .appearance(false)
                            .w_full()
                            .min_w_0(),
                    ),
                cx,
            ))
            .child(field("Name (optional)", TextField::new(&form.title), cx))
            .child(group("When", when))
            .child(group("What it may do without asking", grants))
            .child(field(
                "Only in this folder (optional)",
                TextField::new(&form.scope),
                cx,
            ));
        if let Some(error) = &form.error {
            body = body.child(notice(error.clone(), Tone::Danger, None, cx));
        }
        body.child(actions).into_any_element()
    }
}

impl Render for SchedulesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let can_write = self.workspace.read(cx).info.can_write();
        let this: WeakEntity<Self> = cx.entity().downgrade();

        let mut tools = div().flex().items_center().gap(px(10.));
        if self.form.is_none() {
            let layout = this.clone();
            tools = tools.child(
                Segmented::new(
                    "schedules-layout",
                    vec!["Calendar".into(), "List".into()],
                    self.layout,
                )
                .on_change(move |index, _, cx| {
                    layout
                        .update(cx, |this, cx| {
                            this.layout = index;
                            cx.notify();
                        })
                        .ok();
                }),
            );
            if can_write {
                let new = this.clone();
                tools = tools.child(
                    Button::new("schedule-new")
                        .label("New schedule")
                        .icon(IconName::Plus)
                        .primary()
                        .disabled(self.page.is_none())
                        .on_click(move |window, cx| {
                            new.update(cx, |this, cx| this.edit(None, window, cx)).ok();
                        }),
                );
            }
        }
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
                            .child("Schedules"),
                    )
                    .child(
                        div()
                            .text_color(palette.text_muted)
                            .child("Requests the agent runs by itself, at the times you set."),
                    ),
            )
            .child(tools);

        let body = match (&self.page, &self.error, &self.form) {
            (None, Some(error), _) => {
                notice(error.clone(), Tone::Danger, None, cx).into_any_element()
            }
            (None, None, _) => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(palette.text_muted)
                .child(ui::spinner(px(12.), palette.accent))
                .child("Loading…")
                .into_any_element(),
            (Some(page), _, Some(form)) => self.form(form, page, &palette, cx),
            (Some(_), _, None) if self.layout == 0 => self.calendar(&palette, cx),
            (Some(page), _, None) => self.list(page, can_write, &palette, cx),
        };

        div().id("schedules").size_full().overflow_y_scroll().child(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_is_shown_as_whole_weeks_from_monday() {
        // December 2026 starts on a Tuesday and ends on a Thursday.
        let month = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let shown = cells(month);
        assert_eq!(shown.len(), 35);
        assert_eq!(shown[0], NaiveDate::from_ymd_opt(2026, 11, 30).unwrap());
        assert_eq!(shown[34], NaiveDate::from_ymd_opt(2027, 1, 3).unwrap());
        // February 2027 starts on a Monday and has four whole weeks.
        let short = NaiveDate::from_ymd_opt(2027, 2, 1).unwrap();
        assert_eq!(cells(short).len(), 28);
        assert_eq!(cells(short)[0], short);
        // A month that touches six weeks.
        assert_eq!(
            cells(NaiveDate::from_ymd_opt(2026, 8, 1).unwrap()).len(),
            42
        );
    }

    #[test]
    fn what_a_schedule_may_do_is_said_in_words() {
        assert!(allowed(&Grants::default()).is_empty());
        let grants = Grants {
            changes: true,
            browser: true,
            secrets: vec!["Portal".into()],
            plugins: vec![],
        };
        assert_eq!(
            allowed(&grants),
            ["Changes files", "Uses the browser", "Signs in with Portal"]
        );
    }
}
