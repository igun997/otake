//! The list of workspaces, and making, opening and cloning one. The dialogs
//! are the web's `WorkspaceSwitcher`, `NewWorkspaceDialog`, `FolderBrowser` and
//! `CloneDialog`. Each one calls the API and then tells the [`AppModel`], which
//! lists the workspace and shows it. A dialog that asks for a folder hands
//! over to the folder browser, and comes back with the folder picked.

mod browser;
mod clone;
mod names;
mod new;
mod switcher;

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, Div, ElementId, Entity, KeyDownEvent, SharedString, Stateful, WeakEntity, Window,
};

pub use browser::browse_folder;
pub use switcher::ANCHOR;

use crate::api::ApiError;
use crate::app::{AppModel, OtakeContext as _};
use crate::theme::{self, ActivePalette as _};
use crate::ui::{self, show_toast, spinner, ToastKind};

/// What a choice does when it is picked.
pub(super) type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// Wraps `f` as a [`Run`].
pub(super) fn run(f: impl Fn(&mut Window, &mut App) + 'static) -> Run {
    Rc::new(f)
}

/// A [`Run`] that updates the entity behind `weak` with `f`. A dialog that is
/// already gone does nothing.
pub(super) fn act<T: 'static>(
    weak: WeakEntity<T>,
    f: impl Fn(&mut T, &mut Window, &mut gpui_kit::Context<T>) + 'static,
) -> Run {
    run(move |window, cx| {
        weak.update(cx, |this, cx| f(this, window, cx)).ok();
    })
}

/// A row a dialog offers as a choice: a tab stop that runs `run` on a click,
/// Enter or Space. With no `run` the row cannot be chosen now and is only
/// drawn. The caller adds its children and its width.
pub(super) fn choice(
    id: impl Into<ElementId>,
    run: Option<Run>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id: ElementId = id.into();
    let focus = run
        .is_some()
        .then(|| ui::focus_handle_for(id.clone(), window, cx));
    choice_on(id, focus, run, cx)
}

/// [`choice`] with the focus handle given by the caller, for a dialog that
/// keeps its rows' handles itself (the arrow keys move between them). A row
/// with no handle or no `run` is only drawn.
pub(super) fn choice_on(
    id: impl Into<ElementId>,
    focus: Option<gpui_kit::FocusHandle>,
    run: Option<Run>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.palette().clone();
    let row = div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .text_color(p.text);
    let (Some(focus), Some(run)) = (focus, run) else {
        return row;
    };
    let hover = p.bg_hover;
    let by_key = run.clone();
    row.track_focus(&focus)
        .tab_stop(true)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .focus(move |style| style.bg(hover))
        .on_click(move |_, window, cx| run(window, cx))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                by_key(window, cx);
            }
        })
}

/// A line that says something is being read: a spinner and the text, as the
/// web's dialogs show it while they wait.
pub(super) fn busy_hint(text: impl Into<SharedString>, cx: &App) -> Div {
    let color = cx.palette().text_muted;
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(spinner(px(12.), color))
        .child(ui::field_hint(text, cx))
}

/// A failed call: the error is a toast, and the dialog that asked stays open.
pub(super) fn report(window: &mut Window, cx: &mut App, error: &ApiError) {
    show_toast(window, cx, ToastKind::Error, error.message.clone());
}

/// The switcher: every workspace of this Otake, and the ways to add one.
pub fn open(app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    switcher::open(app, window, cx);
}

/// The dialog that makes a new workspace.
pub fn open_new(app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    new::open(app, window, cx);
}

/// The folder browser that opens a folder as a workspace.
pub fn open_folder(app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    let app = app.clone();
    browse_folder(
        window,
        cx,
        "Open folder as workspace",
        "Open as workspace",
        None,
        move |picked, window, cx| {
            let Some(path) = picked else {
                return;
            };
            let call = cx.api().open_workspace_path(&path);
            window
                .spawn(cx, async move |cx| match call.await {
                    Ok(info) => {
                        app.update(cx, |model, cx| model.added(info, cx));
                    }
                    Err(e) => {
                        cx.update(|window, cx| report(window, cx, &e)).ok();
                    }
                })
                .detach();
        },
    );
}

/// The dialog that clones a workspace from a server.
pub fn open_clone(app: &Entity<AppModel>, window: &mut Window, cx: &mut App) {
    clone::open(app, window, cx);
}
