//! Plugins in the window: the part that draws a plugin's view (its blocks, fields and
//! actions), the dialog that asks a person to agree before a plugin is installed or updated,
//! and what the status lines read from a view. The settings sections, the sidebar, home and
//! the file menus put these where the plugins ask for them (`docs/api.md`: Plugins).

use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Context, Div, Entity, SharedString, WeakEntity, Window};
use serde_json::{json, Value};

use crate::api::{
    Api, Approval, Block, FieldKind, FieldValue, Kind, Runtime, View, ViewAction, ViewField,
};
use crate::shell::header::Header;
use crate::theme::{self, ActivePalette as _};
use crate::ui::agent::{self, OpenFn};
use crate::ui::{
    ask_confirm, close_prompt, dialog_actions, field, field_hint, notice, open_modal, open_prompt,
    setting, show_toast, spinner, stack, Button, ConfirmPrompt, Modal, ModalSize, Select,
    SelectOption, Switch, TextField, ToastKind, Tone,
};
use crate::views::home::{card, heading};
use crate::workspace::Workspace;

/// The text of the first text block of a view: what a status view shows on one line.
pub fn first_text(blocks: &[Block]) -> Option<String> {
    blocks.iter().find_map(|block| match block {
        Block::Text { text } if !text.is_empty() => Some(text.clone()),
        _ => None,
    })
}

/// Which view of which plugin, for which file if it is a file view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewPick {
    pub plugin: String,
    pub view: String,
    /// The view's title, shown until the view itself has come in.
    pub title: String,
    pub path: Option<String>,
}

/// How a view is drawn, which tells what is drawn around its content.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A page of a tab: the title in a header above the content.
    Page,
    /// A card on home: the title as its heading.
    Card,
    /// The content alone: in a dialog, or in a settings section that has its own title.
    Inline,
}

/// What a field holds: the text of a text or secret field, the choice of a select or a folder,
/// or the switch of a toggle.
enum Control {
    Text(Entity<InputState>),
    Choice(String),
    Flag(bool),
}

struct FieldState {
    field: ViewField,
    control: Control,
}

enum State {
    Loading,
    Failed(SharedString),
    Shown {
        title: String,
        blocks: Vec<Block>,
        actions: Vec<ViewAction>,
        fields: Vec<FieldState>,
    },
}

/// A view of a plugin, drawn with the parts of the app. Its actions post the values of its
/// fields and show the view they answer with, or the view again.
pub struct PluginView {
    api: Api,
    workspace: Entity<Workspace>,
    pick: ViewPick,
    shape: Shape,
    open: OpenFn,
    state: State,
    /// Counts the loads asked for, so that only the last answer is shown.
    loads: u64,
    /// The id of the action that runs now.
    running: Option<String>,
}

impl PluginView {
    pub fn new(
        workspace: Entity<Workspace>,
        pick: ViewPick,
        shape: Shape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PluginView {
        let api = workspace.read(cx).api().clone();
        let opening = workspace.clone();
        let open: OpenFn = Rc::new(move |path: &str, _: &mut Window, cx: &mut App| {
            let path = path.to_owned();
            opening.update(cx, |workspace, cx| workspace.open_path(&path, cx));
        });
        let mut view = PluginView {
            api,
            workspace,
            pick,
            shape,
            open,
            state: State::Loading,
            loads: 0,
            running: None,
        };
        view.load(window, cx);
        view
    }

    /// Asks the plugin for the view again.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.loads += 1;
        let seq = self.loads;
        let call = self.api.plugin_view(
            self.workspace.read(cx).id(),
            &self.pick.plugin,
            &self.pick.view,
            self.pick.path.as_deref(),
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.loads != seq {
                    return;
                }
                match answer {
                    Ok(view) => this.receive(view, window, cx),
                    Err(e) => this.state = State::Failed(e.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows a view that came in. A text field keeps what was typed in it; the other fields
    /// take the values the plugin sent.
    fn receive(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        let mut previous = match std::mem::replace(&mut self.state, State::Loading) {
            State::Shown { fields, .. } => fields,
            _ => Vec::new(),
        };
        let fields = view
            .fields
            .into_iter()
            .map(|field| {
                let kept = previous
                    .iter()
                    .position(|old| old.field.key == field.key && old.field.kind == field.kind)
                    .map(|at| previous.swap_remove(at).control);
                let control = match (field.kind, kept) {
                    (FieldKind::Text | FieldKind::Secret, Some(Control::Text(input))) => {
                        Control::Text(input)
                    }
                    (FieldKind::Text | FieldKind::Secret, _) => {
                        let text = match &field.value {
                            FieldValue::Text(text) => text.clone(),
                            FieldValue::Flag(_) => String::new(),
                        };
                        let masked = field.kind == FieldKind::Secret;
                        Control::Text(cx.new(|cx| {
                            InputState::new(window, cx)
                                .default_value(text)
                                .masked(masked)
                        }))
                    }
                    (FieldKind::Toggle, _) => {
                        Control::Flag(matches!(field.value, FieldValue::Flag(true)))
                    }
                    _ => Control::Choice(match &field.value {
                        FieldValue::Text(text) => text.clone(),
                        FieldValue::Flag(_) => String::new(),
                    }),
                };
                FieldState { field, control }
            })
            .collect();
        self.state = State::Shown {
            title: view.title,
            blocks: view.blocks,
            actions: view.actions,
            fields,
        };
    }

    /// The values of the fields, as an action takes them.
    fn values(&self, cx: &App) -> Value {
        let mut values = serde_json::Map::new();
        if let State::Shown { fields, .. } = &self.state {
            for state in fields {
                let value = match &state.control {
                    Control::Text(input) => json!(input.read(cx).value().to_string()),
                    Control::Choice(choice) => json!(choice),
                    Control::Flag(flag) => json!(flag),
                };
                values.insert(state.field.key.clone(), value);
            }
        }
        Value::Object(values)
    }

    /// Runs an action, asking first when it has a question. A view it answers with replaces
    /// this one; otherwise the view is read again.
    fn act(&mut self, action: ViewAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let question = action.confirm.clone().map(|text| {
            ask_confirm(
                window,
                cx,
                ConfirmPrompt::new(action.label.clone(), text).ok(action.label.clone()),
            )
        });
        let values = self.values(cx);
        let api = self.api.clone();
        let workspace_id = self.workspace.read(cx).id().to_owned();
        let pick = self.pick.clone();
        self.running = Some(action.id.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(question) = question {
                if !question.await.unwrap_or(false) {
                    this.update(cx, |this, cx| {
                        this.running = None;
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            }
            let answer = api
                .plugin_action(
                    &workspace_id,
                    &pick.plugin,
                    &pick.view,
                    &action.id,
                    values,
                    pick.path.as_deref(),
                )
                .await;
            this.update_in(cx, |this, window, cx| {
                this.running = None;
                match answer {
                    Ok(answer) => {
                        if let Some(message) = answer.message {
                            show_toast(window, cx, ToastKind::Ok, message);
                        }
                        match answer.view {
                            Some(view) => this.receive(view, window, cx),
                            None => this.load(window, cx),
                        }
                    }
                    Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn field_mut(&mut self, index: usize) -> Option<&mut FieldState> {
        match &mut self.state {
            State::Shown { fields, .. } => fields.get_mut(index),
            _ => None,
        }
    }

    fn choose(&mut self, index: usize, choice: String, cx: &mut Context<Self>) {
        if let Some(state) = self.field_mut(index) {
            state.control = Control::Choice(choice);
        }
        cx.notify();
    }

    fn toggle(&mut self, index: usize, on: bool, cx: &mut Context<Self>) {
        if let Some(state) = self.field_mut(index) {
            state.control = Control::Flag(on);
        }
        cx.notify();
    }

    /// The actions and fields of a view that came in.
    fn shown(&self, folders: &[String], this: &WeakEntity<Self>, cx: &App) -> Div {
        let State::Shown {
            blocks,
            actions,
            fields,
            ..
        } = &self.state
        else {
            return div();
        };
        let mut column = stack();
        if !blocks.is_empty() {
            column = column.child(agent::blocks(blocks, &self.open, false, cx.palette()));
        }
        for (index, state) in fields.iter().enumerate() {
            column = column.child(field_control(index, state, folders, this, cx));
        }
        let running = self.running.clone();
        let mut buttons = div().flex().flex_wrap().gap(px(8.)).mt(px(4.));
        for (index, action) in actions.iter().enumerate() {
            let this = this.clone();
            let press = action.clone();
            let mut button = Button::new(("plugin-action", index))
                .label(action.label.clone())
                .busy(running.as_deref() == Some(action.id.as_str()))
                .disabled(running.is_some());
            if action.primary {
                button = button.primary();
            }
            buttons = buttons.child(button.on_click(move |window, cx| {
                let press = press.clone();
                this.update(cx, |this, cx| this.act(press, window, cx)).ok();
            }));
        }
        column.child(buttons)
    }
}

/// One field of a view: its label and control, and the line under it that says what to type.
fn field_control(
    index: usize,
    state: &FieldState,
    folders: &[String],
    this: &WeakEntity<PluginView>,
    cx: &App,
) -> Div {
    let label = state.field.label.clone();
    let hint = state.field.hint.clone();
    match (&state.control, state.field.kind) {
        (Control::Flag(flag), _) => {
            let this = this.clone();
            setting(
                label,
                hint.unwrap_or_default(),
                Switch::new(("plugin-field", index), *flag).on_change(move |on, _, cx| {
                    this.update(cx, |this, cx| this.toggle(index, on, cx)).ok();
                }),
                cx,
            )
        }
        (Control::Text(input), _) => {
            let mut column = stack().child(field(label, TextField::new(input), cx));
            if let Some(hint) = hint {
                column = column.child(field_hint(hint, cx));
            }
            column
        }
        (Control::Choice(choice), kind) => {
            let options: Vec<(String, String)> = if kind == FieldKind::Folder {
                std::iter::once((String::new(), "All of the workspace".to_owned()))
                    .chain(folders.iter().map(|path| (path.clone(), path.clone())))
                    .collect()
            } else {
                state
                    .field
                    .options
                    .iter()
                    .map(|option| (option.value.clone(), option.label.clone()))
                    .collect()
            };
            let shown = options
                .iter()
                .find(|(value, _)| value == choice)
                .map_or_else(|| choice.clone(), |(_, label)| label.clone());
            let choices = options
                .into_iter()
                .map(|(value, label)| {
                    let this = this.clone();
                    let selected = &value == choice;
                    SelectOption::new(label, selected, move |_, cx| {
                        let value = value.clone();
                        this.update(cx, |this, cx| this.choose(index, value, cx))
                            .ok();
                    })
                })
                .collect();
            let mut column = stack().child(field(
                label,
                Select::new(("plugin-field", index), shown, choices),
                cx,
            ));
            if let Some(hint) = hint {
                column = column.child(field_hint(hint, cx));
            }
            column
        }
    }
}

impl Render for PluginView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let palette = cx.palette().clone();
        let folders: Vec<String> = self
            .workspace
            .read(cx)
            .entries
            .iter()
            .filter(|entry| entry.kind == Kind::Folder)
            .map(|entry| entry.path.clone())
            .collect();
        let body = match &self.state {
            State::Loading => div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(palette.text_muted)
                .child(spinner(px(12.), palette.accent))
                .child("Loading…")
                .into_any_element(),
            State::Failed(text) => notice(text.clone(), Tone::Danger, None, cx).into_any_element(),
            State::Shown { .. } => self.shown(&folders, &this, cx).into_any_element(),
        };
        let title = match &self.state {
            State::Shown { title, .. } => title.clone(),
            _ => self.pick.title.clone(),
        };
        match self.shape {
            Shape::Page => div()
                .size_full()
                .flex()
                .flex_col()
                .child(Header::titled(title))
                .child(
                    div()
                        .id("plugin-page")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .w_full()
                                .max_w(theme::CARD_PAGE_W)
                                .mx_auto()
                                .p(px(24.))
                                .child(body),
                        ),
                )
                .into_any_element(),
            Shape::Card => card(&palette)
                .child(heading(&title, &palette))
                .child(div().mt(px(12.)).child(body))
                .into_any_element(),
            Shape::Inline => div().child(body).into_any_element(),
        }
    }
}

/// Opens a file view of a plugin in a dialog, about the file at `path`.
pub fn open_file_view(
    workspace: &Entity<Workspace>,
    pick: ViewPick,
    window: &mut Window,
    cx: &mut App,
) {
    let title = pick.title.clone();
    let body = cx.new(|cx| PluginView::new(workspace.clone(), pick, Shape::Inline, window, cx));
    open_modal(
        window,
        cx,
        Modal::new(title).size(ModalSize::Large).body(body),
    );
}

/// A picture a marketplace lists, as the app draws it. What it is is read from its bytes,
/// as the server does: `None` for anything that is not a PNG, a JPEG or a WebP picture.
pub fn picture(bytes: Vec<u8>) -> Option<std::sync::Arc<gpui_kit::Image>> {
    use gpui_kit::ImageFormat;
    let format = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageFormat::Png
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        ImageFormat::Jpeg
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        ImageFormat::Webp
    } else {
        return None;
    };
    Some(std::sync::Arc::new(gpui_kit::Image::from_bytes(
        format, bytes,
    )))
}

/// The icon of a plugin at `size` px, or a plain tile when its listing has none, or it has
/// not come in yet.
pub fn plugin_icon(image: Option<&std::sync::Arc<gpui_kit::Image>>, size: f32, cx: &App) -> Div {
    let p = cx.palette();
    let radius = px((size * 0.22).round());
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(radius)
        .bg(p.bg_callout);
    match image {
        Some(image) => tile.child(
            gpui_kit::img(image.clone())
                .size(px(size))
                .rounded(radius)
                .object_fit(gpui_kit::ObjectFit::Cover),
        ),
        None => tile.child(crate::ui::icon(
            crate::assets::IconName::Puzzle,
            px((size * 0.5).round()),
            p.text_muted,
        )),
    }
}

/// What a person is asked to agree to before a plugin is installed or updated.
pub struct Agreement {
    pub name: String,
    pub version: String,
    pub description: String,
    pub approval: Approval,
    pub listed: bool,
    /// The marketplace it comes from, when that is not Otake's own.
    pub source: Option<String>,
    /// What the release says is new, if it says anything.
    pub notes: Option<String>,
    /// The word on the button that agrees: "Install" or "Update".
    pub verb: &'static str,
}

/// Shows what `agreement` asks for. `yes` runs when the person agrees; nothing else happens.
pub fn agree(
    agreement: Agreement,
    yes: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let title = format!("{} {}", agreement.verb, agreement.name);
    let body = cx.new(|_| AgreementBody {
        agreement,
        yes: Rc::new(yes),
    });
    // Over the settings, which stay open under it: the person is back where they asked from.
    open_prompt(
        window,
        cx,
        Modal::new(title).size(ModalSize::Medium).body(body),
    );
}

/// What an agreement runs when the person says yes.
type Yes = Rc<dyn Fn(&mut Window, &mut App)>;

struct AgreementBody {
    agreement: Agreement,
    yes: Yes,
}

impl Render for AgreementBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let agreement = &self.agreement;
        let approval = &agreement.approval;
        let text = cx.palette().text;
        let mut asks = vec![
            if approval.runtime == Runtime::Native {
                "It runs as a program of its own on the computer Otake runs on, with the same rights as Otake.".to_owned()
            } else {
                "It runs in a sandbox: it reaches only what is listed here.".to_owned()
            },
            if approval.network.is_empty() {
                "Internet: none.".to_owned()
            } else {
                format!(
                    "Internet: only these addresses: {}.",
                    approval.network.join(", ")
                )
            },
            if approval.files {
                "Files: only the folders a workspace hands to it.".to_owned()
            } else {
                "Files: none.".to_owned()
            },
        ];
        if approval.model {
            asks.push(
                "Chat model: it asks the chat model of a workspace it is switched on in, with that workspace's key."
                    .to_owned(),
            );
        }
        if !approval.scopes.is_empty() {
            asks.push(format!(
                "Sign-in: an account you sign in with, with access to: {}.",
                approval.scopes.join(", ")
            ));
        }

        let mut column = stack().child(
            div()
                .text_size(theme::TEXT_UI)
                .line_height(px(21.))
                .text_color(text)
                .child(format!(
                    "{} {} · {}",
                    agreement.name, agreement.version, agreement.description
                )),
        );
        column = column.child(match (&agreement.source, agreement.listed) {
            (_, true) => notice(
                "This plugin was reviewed for Otake's marketplace.",
                Tone::Ok,
                None,
                cx,
            ),
            (Some(source), false) => notice(
                format!(
                    "This plugin comes from {source}, a marketplace added to this Otake. It was not reviewed by Otake."
                ),
                Tone::Neutral,
                None,
                cx,
            ),
            (None, false) => notice(
                "Nobody reviewed this plugin. Install it only if you trust who made it.",
                Tone::Warn,
                None,
                cx,
            ),
        });
        let mut list = stack().child(field_hint("What it is allowed to do", cx));
        for line in asks {
            list = list.child(div().text_size(theme::TEXT_UI).text_color(text).child(line));
        }
        column = column.child(list);
        if let Some(notes) = agreement.notes.clone() {
            column = column.child(field_hint(notes, cx));
        }

        let yes = self.yes.clone();
        column.child(
            dialog_actions()
                .child(
                    Button::new("approval-cancel")
                        .label("Cancel")
                        .on_click(close_prompt),
                )
                .child(
                    Button::new("approval-yes")
                        .label(self.agreement.verb)
                        .primary()
                        .on_click(move |window, cx| {
                            close_prompt(window, cx);
                            yes(window, cx);
                        }),
                ),
        )
    }
}
