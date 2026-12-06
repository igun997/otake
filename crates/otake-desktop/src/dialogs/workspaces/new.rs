//! The dialog that makes a workspace: its name, and the folder it goes in. From
//! `web/src/lib/dialogs/NewWorkspaceDialog.svelte`.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Context, Entity, Focusable as _, Subscription, Window};

use super::names::{can_create, name_problem};
use crate::app::{AppModel, OtakeContext as _};
use crate::ui::{
    self, dialog_actions, field, field_error, field_hint, Button, Modal, ModalSize, TextField,
};

/// Opens the form empty, with the home folder as its location.
pub(super) fn open(app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    let (home, root, desktop) = {
        let model = app.read(cx);
        let info = model.info.as_ref();
        (
            info.and_then(|i| i.home.clone()).unwrap_or_default(),
            info.and_then(|i| i.root.clone()),
            info.is_none_or(|i| i.mode == crate::api::Mode::Desktop),
        )
    };
    let form =
        cx.new(|cx| NewWorkspace::new(app.clone(), String::new(), home, desktop, root, window, cx));
    reopen(&form, window, cx);
}

/// Shows the form as the dialog of the window. The form keeps its state while
/// the folder browser is open over it, so it is shown again as it was.
fn reopen(form: &Entity<NewWorkspace>, window: &mut Window, cx: &mut App) {
    let focus = form.read(cx).name.read(cx).focus_handle(cx);
    ui::open_modal(
        window,
        cx,
        Modal::new("New workspace")
            .size(ModalSize::Medium)
            .focus(focus)
            .body(form.clone()),
    );
}

/// Opens the folder browser for the location; the picked folder goes into the
/// form, then the form is shown again.
fn browse(form: Entity<NewWorkspace>, window: &mut Window, cx: &mut App) {
    let start = form.read(cx).location.read(cx).value().trim().to_owned();
    let start = (!start.is_empty()).then_some(start);
    let back = form.clone();
    super::browse_folder(
        window,
        cx,
        "Choose the location",
        "Select this folder",
        start,
        move |picked, window, cx| {
            if let Some(path) = picked {
                back.update(cx, |form, cx| form.set_location(path, window, cx));
            }
            reopen(&back, window, cx);
        },
    );
}

struct NewWorkspace {
    app: Entity<AppModel>,
    name: Entity<InputState>,
    location: Entity<InputState>,
    /// On the desktop the workspace goes into a folder the user picks. On a
    /// server it goes under the server's root.
    desktop: bool,
    root: Option<String>,
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

impl NewWorkspace {
    fn new(
        app: Entity<AppModel>,
        name: String,
        location: String,
        desktop: bool,
        root: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let location_input = cx.new(|cx| InputState::new(window, cx).default_value(location));
        let subscriptions = vec![
            cx.observe(&name_input, |_, _, cx| cx.notify()),
            cx.observe(&location_input, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &name_input,
                window,
                |this: &mut Self, _: &Entity<InputState>, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &location_input,
                window,
                |this: &mut Self, _: &Entity<InputState>, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit(window, cx);
                    }
                },
            ),
        ];
        Self {
            app,
            name: name_input,
            location: location_input,
            desktop,
            root,
            busy: false,
            _subscriptions: subscriptions,
        }
    }

    fn set_location(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.location
            .update(cx, |input, cx| input.set_value(path, window, cx));
    }

    /// Makes the workspace and shows it. The form stays open when that fails,
    /// with the error as a toast.
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = self.name.read(cx).value().trim().to_owned();
        let location = self.location.read(cx).value().trim().to_owned();
        if !can_create(&name, &location, self.desktop) {
            return;
        }
        self.busy = true;
        cx.notify();
        let parent = self.desktop.then_some(location);
        let call = cx.api().create_workspace(&name, parent.as_deref());
        let form = cx.entity();
        let app = self.app.clone();
        window
            .spawn(cx, async move |cx| {
                let answer = call.await;
                form.update(cx, |form, cx| {
                    form.busy = false;
                    cx.notify();
                });
                match answer {
                    Ok(info) => {
                        app.update(cx, |model, cx| model.added(info, cx));
                        cx.update(ui::close_modal).ok();
                    }
                    Err(e) => {
                        cx.update(|window, cx| super::report(window, cx, &e)).ok();
                    }
                }
            })
            .detach();
    }
}

impl Render for NewWorkspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let form = cx.entity();
        let name = self.name.read(cx).value().trim().to_owned();
        let location = self.location.read(cx).value().trim().to_owned();
        let can = can_create(&name, &location, self.desktop);

        let mut name_field = field("Name", TextField::new(&self.name), cx);
        if let Some(problem) = (!name.is_empty()).then(|| name_problem(&name)).flatten() {
            name_field = name_field.child(field_error(problem, cx));
        }

        let location_field = if self.desktop {
            let browse_from = form.clone();
            let picker = div()
                .flex()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(TextField::new(&self.location)),
                )
                .child(
                    Button::new("browse-location")
                        .label("Browse")
                        .on_click(move |window, cx| browse(browse_from.clone(), window, cx)),
                );
            field("Location", picker, cx).child(field_hint(
                "The workspace is a new folder with this name inside the location.",
                cx,
            ))
        } else {
            let root = self
                .root
                .clone()
                .unwrap_or_else(|| "the server folder".into());
            div().flex().flex_col().child(field_hint(
                format!("The workspace is created under {root}."),
                cx,
            ))
        };

        let cancel = Button::new("new-workspace-cancel")
            .label("Cancel")
            .on_click(ui::close_modal);
        let create = Button::new("new-workspace-create")
            .label("Create workspace")
            .primary()
            .busy(self.busy)
            .disabled(self.busy || !can)
            .on_click(move |window, cx| {
                form.update(cx, |this, cx| this.submit(window, cx));
            });

        ui::stack()
            .child(name_field)
            .child(location_field)
            .child(dialog_actions().child(cancel).child(create))
    }
}
