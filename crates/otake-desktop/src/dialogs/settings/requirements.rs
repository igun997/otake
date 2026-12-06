//! Requirements: the tools and models this Otake needs, what is installed,
//! and the installs that run. From `web/src/lib/settings/RequirementCard.svelte`
//! and `stores/requirements.svelte.ts`. The app-level `requirements` event
//! keeps the list fresh while the settings are open.

use std::collections::{HashMap, HashSet};

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, relative, App, AsyncApp, Context, Entity, FontWeight, Task, WeakEntity, Window,
};

use crate::api::{Api, Live, Requirement, RequirementStatus, WhisperModel};
use crate::app::OtakeContext as _;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    chip, field_hint, notice, show_toast, spinner, Button, Select, SelectOption, ToastKind, Tone,
};

/// What this instance needs installed, and the installs in progress.
pub struct Requirements {
    api: Api,
    list: Vec<Requirement>,
    loaded: bool,
    error: Option<String>,
    /// The model each card shows when the user picked one.
    picks: HashMap<String, String>,
    /// The ids whose install request has not answered yet.
    busy: HashSet<String>,
    _changes: Task<()>,
}

impl Requirements {
    pub fn new(cx: &mut Context<Self>) -> Requirements {
        let api = cx.api();
        let mut changes = api.changes(None);
        let listening = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Some(change) = changes.recv().await {
                if !matches!(change, Live::Requirements | Live::Reconnected) {
                    continue;
                }
                if this.update(cx, |this, cx| this.load(cx)).is_err() {
                    break;
                }
            }
        });
        let mut store = Requirements {
            api,
            list: Vec::new(),
            loaded: false,
            error: None,
            picks: HashMap::new(),
            busy: HashSet::new(),
            _changes: listening,
        };
        store.load(cx);
        store
    }

    pub fn get(&self, id: &str) -> Option<&Requirement> {
        self.list.iter().find(|req| req.id == id)
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let call = self.api.requirements();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.loaded = true;
                match answer {
                    Ok(list) => {
                        this.list = list;
                        this.error = None;
                    }
                    Err(e) => this.error = Some(e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Start an install. Its progress arrives through the event; the list is read again when the request answers.
    fn install(
        &mut self,
        id: &str,
        model: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy.insert(id.to_owned());
        cx.notify();
        let call = self.api.install_requirement(id, model.as_deref());
        let id = id.to_owned();
        let store = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                let answer = call.await;
                store
                    .update_in(cx, |this, window, cx| {
                        this.busy.remove(&id);
                        match answer {
                            Ok(()) => this.load(cx),
                            Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
                        }
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
    }

    fn pick(&mut self, id: &str, model: String, cx: &mut Context<Self>) {
        self.picks.insert(id.to_owned(), model);
        cx.notify();
    }
}

/// The list of requirements: the states of the tools and models, or what
/// stopped the check.
pub fn list(store: &Entity<Requirements>, editable: bool, cx: &App) -> gpui_kit::Div {
    let state = store.read(cx);
    let body = if !state.loaded {
        checking("Checking what is installed…", cx).into_any_element()
    } else if let Some(error) = &state.error {
        notice(error.clone(), Tone::Danger, None, cx).into_any_element()
    } else {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .children(state.list.iter().map(|req| card(store, req, editable, cx)))
            .into_any_element()
    };
    div().min_w_0().child(body)
}

/// One requirement: its state, what it is for, its progress and the model
/// or install action it offers.
pub fn card(
    store: &Entity<Requirements>,
    req: &Requirement,
    editable: bool,
    cx: &App,
) -> gpui_kit::Div {
    let p = cx.palette().clone();
    let state = store.read(cx);
    let busy = state.busy.contains(&req.id);
    let installing = req.status == RequirementStatus::Installing || busy;

    let chosen = state
        .picks
        .get(&req.id)
        .cloned()
        .or_else(|| {
            req.models
                .iter()
                .find(|m| m.selected)
                .map(|m| m.name.clone())
        })
        .or_else(|| req.models.first().map(|m| m.name.clone()))
        .unwrap_or_default();
    let chosen_model = req.models.iter().find(|m| m.name == chosen);
    let needs_install = if req.id == "whisper_model" {
        chosen_model.is_some_and(|m| !m.installed)
    } else {
        matches!(
            req.status,
            RequirementStatus::Missing | RequirementStatus::Outdated | RequirementStatus::Failed
        )
    };
    let can_install = editable && req.installable && needs_install && !installing;

    let (label, tone) = match req.status {
        RequirementStatus::Ok => ("Ready", Tone::Ok),
        RequirementStatus::Missing => ("Missing", Tone::Warn),
        RequirementStatus::Outdated => ("Outdated", Tone::Warn),
        RequirementStatus::Installing => ("Installing", Tone::Accent),
        RequirementStatus::Failed => ("Failed", Tone::Danger),
    };

    let mut main = div()
        .flex()
        .flex_1()
        .flex_col()
        .gap(px(4.))
        .min_w_0()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .child(
                    div()
                        .text_size(theme::TEXT_UI)
                        .font_weight(FontWeight::MEDIUM)
                        .child(req.title.clone()),
                )
                .child(chip(label, tone, cx)),
        );
    main = main.child(text_line(req.purpose.clone(), cx));
    if installing {
        let line = req.progress.clone().unwrap_or_else(|| "Installing…".into());
        main = main
            .child(text_line(line.clone(), cx))
            .child(progress_bar(&line, &p));
    } else {
        main = main.child(text_line(req.detail.clone(), cx));
    }
    if let Some(model) = chosen_model.filter(|_| req.status != RequirementStatus::Installing) {
        main = main.child(text_line(model.note.clone(), cx));
    }
    if req.status != RequirementStatus::Ok && !installing {
        if !req.installable {
            main = main.child(notice(req.hint.clone(), Tone::Neutral, None, cx));
        } else if !editable {
            main = main.child(text_line(
                format!("An administrator can install this. {}", req.hint),
                cx,
            ));
        }
    }

    let mut action = div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .max_w(relative(0.5));
    if !req.models.is_empty() {
        action = action.child(model_picker(store, req, &chosen, installing));
    }
    if can_install {
        let label = if req.models.is_empty() {
            "Install".to_owned()
        } else {
            format!("Download {chosen}")
        };
        let store = store.clone();
        let id = req.id.clone();
        let model = (req.id == "whisper_model").then(|| chosen.clone());
        action = action.child(
            Button::new(format!("req-install-{}", req.id))
                .label(label)
                .icon(IconName::Download)
                .busy(busy)
                .on_click(move |window, cx| {
                    store.update(cx, |store, cx| {
                        store.install(&id, model.clone(), window, cx);
                    });
                }),
        );
    }

    div()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(16.))
        .min_w_0()
        .py(px(12.))
        .border_b_1()
        .border_color(p.border)
        .child(main)
        .child(action)
}

fn model_picker(
    store: &Entity<Requirements>,
    req: &Requirement,
    chosen: &str,
    installing: bool,
) -> gpui_kit::Div {
    let options = req
        .models
        .iter()
        .map(|model| {
            let store = store.clone();
            let id = req.id.clone();
            let name = model.name.clone();
            SelectOption::new(model_label(model), model.name == chosen, move |_, cx| {
                store.update(cx, |store, cx| store.pick(&id, name.clone(), cx));
            })
        })
        .collect();
    div().w(px(220.)).child(
        Select::new(
            format!("req-model-{}", req.id),
            req.models
                .iter()
                .find(|model| model.name == chosen)
                .map_or_else(|| chosen.to_owned(), model_label),
            options,
        )
        .disabled(installing),
    )
}

/// The label of a model in the picker: its name, size, and its state.
fn model_label(model: &WhisperModel) -> String {
    let mut label = format!("{} · {} MB", model.name, model.size_mb);
    if model.installed {
        label.push_str(" · installed");
    }
    if model.selected {
        label.push_str(" · default");
    }
    label
}

fn text_line(text: String, cx: &App) -> gpui_kit::Div {
    div()
        .min_w_0()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .text_color(cx.palette().text_muted)
        .child(text)
}

fn checking(text: &str, cx: &App) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(spinner(px(12.), cx.palette().text_muted))
        .child(field_hint(text.to_owned(), cx))
}

/// The bar of an install: the percentage in the progress text fills it;
/// without one it shows a fixed part of the bar.
fn progress_bar(progress: &str, p: &crate::theme::Palette) -> gpui_kit::Div {
    let fill = percent(progress).map_or(0.3, |value| value / 100.0);
    div()
        .relative()
        .h(px(4.))
        .mt(px(4.))
        .rounded(px(2.))
        .overflow_hidden()
        .bg(p.bg_active)
        .child(
            div()
                .h_full()
                .rounded(px(2.))
                .bg(p.accent)
                .w(relative(fill)),
        )
}

/// The first number followed by a percent sign in `text`, such as `42.5%`.
fn percent(text: &str) -> Option<f32> {
    let at = text.find('%')?;
    let digits: String = text[..at]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits
        .parse::<f32>()
        .ok()
        .map(|value| value.clamp(0.0, 100.0))
}

#[cfg(test)]
mod tests {
    use super::percent;

    #[test]
    fn the_percentage_of_a_progress_text_is_read() {
        assert_eq!(percent("Downloading 42.5% of 1.2 GB"), Some(42.5));
        assert_eq!(percent("Downloading 100%"), Some(100.0));
        assert_eq!(percent("Installing…"), None);
    }
}
