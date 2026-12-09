//! The window: what it shows while the app is not there yet, the list of
//! workspaces, the first-run setup, and the frame of the workspace on screen.
//! Which one follows `web/src/App.svelte` and the phases of
//! `web/src/lib/stores/session.svelte.ts`.

mod dock;
pub mod file_menu;
mod frame;
pub mod header;
mod right;
pub(crate) mod room;
mod sidebar;
mod tabs;

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::base::input::Copy;
use gpui_kit::base::TextSelection;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, svg, AnyElement, App, Context, Entity, FontWeight, SharedString, Subscription, Window,
};

use crate::api::Settings;
use crate::app::AppModel;
use crate::assets;
use crate::theme::{self, ActivePalette as _};
use crate::ui::Button;
use crate::views::picker::picker;
use crate::views::setup::Setup;
use crate::workspace::Workspace;

pub use frame::Frame;

pub struct Shell {
    app: Entity<AppModel>,
    /// The frame of the workspace on screen, with that workspace's id.
    frame: Option<(String, Entity<Frame>)>,
    /// The first-run setup of the workspace on screen, with its id.
    setup: Option<(String, Entity<Setup>)>,
    /// Redraws the window when the workspace on screen changes, as its
    /// settings do.
    following: Option<(String, Subscription)>,
    /// When the window opened: the splash draws itself in from then.
    opened: Instant,
    _subscriptions: [Subscription; 2],
}

/// How long the splash plays, with the timing of `web/index.html`: each fold of the mark
/// draws in over 0.9 s, the second 0.15 s after the first, and the name rises over 0.45 s
/// from 0.65 s. The window keeps the splash until it has played.
const SPLASH: Duration = Duration::from_millis(1100);

/// The two folds of the mark, as in `assets/brand/otake-mark.svg`.
const FOLDS: [&str; 2] = [
    "M44 77 C31 85 15 74 20 61 C10 51 15 35 26 33 C23 20 36 13 44 24 V49 C44 61 30 61 30 50",
    "M56 77 C69 85 85 74 80 61 C90 51 85 35 74 33 C77 20 64 13 56 24 V49 C56 61 70 61 70 50",
];

/// A dash as long as one fold (153.3 in the view box's units), so that its offset uncovers
/// the fold from its start.
const FOLD_DASH: f32 = 154.;

/// Where the workspace on screen stands: its settings are not read yet, its
/// setup is not done, or it is ready to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Loading,
    Setup,
    Ready,
}

/// What the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Loading,
    Failed,
    Picker,
    Setup,
    Workspace,
}

/// The phase of the window. A workspace on screen decides by its settings.
/// Without one, the list is shown once it was asked for or the app has
/// answered, and a failure shows its own state unless the list was asked for.
pub fn phase(answered: bool, failed: bool, listed: bool, on_screen: Option<Screen>) -> Phase {
    match on_screen {
        Some(Screen::Ready) => Phase::Workspace,
        Some(Screen::Setup) => Phase::Setup,
        Some(Screen::Loading) => Phase::Loading,
        None if failed && !listed => Phase::Failed,
        None if answered => Phase::Picker,
        None => Phase::Loading,
    }
}

/// The screen of a workspace from its settings. The setup is shown while
/// `setup_done` is not set.
pub fn screen(settings: Option<&Settings>) -> Screen {
    match settings {
        None => Screen::Loading,
        Some(settings) if settings.flag("setup_done") => Screen::Ready,
        Some(_) => Screen::Setup,
    }
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Shell {
        let app = cx.new(AppModel::new);
        let observing = cx.observe(&app, |_, _, cx| cx.notify());
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            theme::system_changed(window, cx);
            cx.notify();
        });
        Shell {
            app,
            frame: None,
            setup: None,
            following: None,
            opened: Instant::now(),
            _subscriptions: [observing, appearance],
        }
    }

    /// Watches the workspace on screen, so that a change of its settings
    /// redraws the window.
    fn follow(&mut self, current: Option<&Entity<Workspace>>, cx: &mut Context<Self>) {
        let Some(workspace) = current else {
            self.following = None;
            return;
        };
        let id = workspace.read(cx).id().to_owned();
        if self
            .following
            .as_ref()
            .is_some_and(|(shown, _)| *shown == id)
        {
            return;
        }
        let subscription = cx.observe(workspace, |_, _, cx| cx.notify());
        self.following = Some((id, subscription));
    }

    /// The frame of the workspace on screen, made when that workspace changes.
    fn frame(
        &mut self,
        workspace: &Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = workspace.read(cx).id().to_owned();
        let frame = match &self.frame {
            Some((shown, frame)) if *shown == id => frame.clone(),
            _ => {
                let app = self.app.clone();
                let workspace = workspace.clone();
                let frame = cx.new(|cx| Frame::new(app, workspace, window, cx));
                self.frame = Some((id, frame.clone()));
                frame
            }
        };
        frame.into_any_element()
    }

    /// The first-run setup of the workspace on screen, made when that
    /// workspace changes. Its settings are read by the time it is shown.
    fn setup(
        &mut self,
        workspace: &Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = workspace.read(cx).id().to_owned();
        let shown = match &self.setup {
            Some((shown, setup)) if *shown == id => Some(setup.clone()),
            _ => None,
        };
        let setup = match shown {
            Some(setup) => setup,
            None => {
                let Some(settings) = workspace.read(cx).settings.clone() else {
                    return splash(None, cx);
                };
                let app = self.app.clone();
                let workspace = workspace.clone();
                let setup = cx.new(|cx| Setup::new(workspace, app, settings, window, cx));
                self.setup = Some((id, setup.clone()));
                setup
            }
        };
        setup.into_any_element()
    }
}

/// The mark with each fold drawn up to a share of its length, at an opacity. A fold that has
/// not begun is left out, and one that is done is drawn plainly: a dash that covers nothing,
/// or everything, is not a dash the renderer takes.
fn mark_drawn(folds: [(f32, f32); 2]) -> Vec<u8> {
    let mut image = String::from(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" fill="none" stroke="currentColor" stroke-width="8" stroke-linecap="round" stroke-linejoin="round">"#,
    );
    for (fold, (drawn, opacity)) in FOLDS.iter().zip(folds) {
        let hidden = FOLD_DASH * (1. - drawn);
        if hidden >= FOLD_DASH - 0.5 {
            continue;
        }
        let _ = if hidden <= 0.5 {
            write!(image, r#"<path d="{fold}" stroke-opacity="{opacity:.3}"/>"#)
        } else {
            write!(
                image,
                r#"<path d="{fold}" stroke-dasharray="{FOLD_DASH}" stroke-dashoffset="{hidden:.2}" stroke-opacity="{opacity:.3}"/>"#,
            )
        };
    }
    image.push_str("</svg>");
    image.into_bytes()
}

/// The mark and the name while the app starts: the splash of `web/index.html`. `played` is
/// how far its draw-in is; `None` shows it as it ends, still.
fn splash(played: Option<Duration>, cx: &App) -> AnyElement {
    let palette = cx.palette();
    let mut mark = svg().size(px(104.)).text_color(palette.text);
    let (mut solid, mut sunk) = (1., 0.);
    match played.map(|played| played.as_secs_f32()) {
        None => mark = mark.data(assets::MARK),
        Some(at) => {
            let draw = cubic_bezier(0.65, 0., 0.35, 1.);
            let fold = |delay: f32| {
                let share = ((at - delay) / 0.9).clamp(0., 1.);
                (draw(share), (share / 0.12).min(1.))
            };
            mark = mark.data(&mark_drawn([fold(0.), fold(0.15)]));
            let rise = cubic_bezier(0., 0., 0.58, 1.)(((at - 0.65) / 0.45).clamp(0., 1.));
            (solid, sunk) = (rise, 8. * (1. - rise));
        }
    }
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(20.))
        .child(mark)
        .child(
            div()
                .relative()
                .top(px(sunk))
                .opacity(solid)
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(22.))
                .child("Otake"),
        )
        .into_any_element()
}

/// "Otake could not start.", what went wrong, and the ways out: try again,
/// or show the list of workspaces once the app has answered before.
fn failed(
    app: &Entity<AppModel>,
    answered: bool,
    error: Option<SharedString>,
    cx: &App,
) -> AnyElement {
    let palette = cx.palette();
    let retry = app.clone();
    let list = app.clone();
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .p(px(24.))
        .text_center()
        .child(
            svg()
                .data(assets::MARK)
                .size(px(40.))
                .text_color(palette.icon),
        )
        .child(
            div()
                .mt(px(8.))
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(28.6))
                .child("Otake could not start."),
        )
        .when_some(error, |column, error| {
            column.child(
                div()
                    .max_w(px(480.))
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.text_muted)
                    .child(error),
            )
        })
        .child(
            div()
                .mt(px(12.))
                .flex()
                .gap(px(8.))
                .child(
                    Button::new("startup-retry")
                        .label("Try again")
                        .on_click(move |_, cx| retry.update(cx, |model, cx| model.reload(cx))),
                )
                .when(answered, |row| {
                    row.child(
                        Button::new("startup-list")
                            .label("Show workspaces")
                            .on_click(move |_, cx| {
                                list.update(cx, |model, cx| model.show_picker(cx))
                            }),
                    )
                }),
        )
        .into_any_element()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.app.clone();
        let (answered, failing, listed, error, current) = {
            let model = app.read(cx);
            (
                model.info.is_some(),
                model.error.is_some(),
                model.list_shown,
                model.error.clone(),
                model.current.clone(),
            )
        };
        self.follow(current.as_ref(), cx);
        let on_screen = current
            .as_ref()
            .map(|workspace| screen(workspace.read(cx).settings.as_ref()));
        // The splash plays once, when the window opens, and is not cut short by an app that
        // is ready sooner. Someone who asked for less motion gets it still, and only while
        // the app is not ready.
        let played = self.opened.elapsed();
        let playing = played < SPLASH && !cx.reduce_motion();
        let content = match (phase(answered, failing, listed, on_screen), current) {
            _ if playing => {
                window.request_animation_frame();
                splash(Some(played), cx)
            }
            (Phase::Workspace, Some(workspace)) => self.frame(&workspace, window, cx),
            (Phase::Setup, Some(workspace)) => self.setup(&workspace, window, cx),
            (Phase::Failed, _) => failed(&app, answered, error, cx),
            (Phase::Picker, _) => picker(&app, cx),
            _ => splash(None, cx),
        };
        let palette = cx.palette();
        div()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .font_family(theme::FONT_UI)
            .text_size(theme::TEXT_UI)
            // Text selected in a note is copied as it reads. A field with the
            // focus copies its own text before this is asked.
            .on_action(|_: &Copy, window, cx| {
                let selected = TextSelection::selected_text(window, cx);
                if selected.is_empty() {
                    cx.propagate();
                    return;
                }
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(selected));
            })
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn before_the_first_answer_the_window_waits() {
        assert_eq!(phase(false, false, false, None), Phase::Loading);
    }

    #[test]
    fn a_failure_before_the_first_answer_is_the_failed_state() {
        assert_eq!(phase(false, true, false, None), Phase::Failed);
    }

    #[test]
    fn without_a_workspace_on_screen_the_list_shows_once_the_app_answered() {
        assert_eq!(phase(true, false, false, None), Phase::Picker);
    }

    #[test]
    fn a_failure_after_an_answer_is_the_failed_state_not_the_list() {
        assert_eq!(phase(true, true, false, None), Phase::Failed);
    }

    #[test]
    fn asking_for_the_list_shows_it_over_a_failure() {
        assert_eq!(phase(true, true, true, None), Phase::Picker);
    }

    #[test]
    fn a_workspace_on_screen_decides_the_phase_over_a_failure() {
        assert_eq!(
            phase(true, true, false, Some(Screen::Ready)),
            Phase::Workspace
        );
        assert_eq!(phase(true, false, false, Some(Screen::Setup)), Phase::Setup);
        assert_eq!(
            phase(true, false, false, Some(Screen::Loading)),
            Phase::Loading
        );
    }

    #[test]
    fn the_settings_of_a_workspace_say_whether_its_setup_is_done() {
        assert_eq!(screen(None), Screen::Loading);
        assert_eq!(
            screen(Some(&Settings(json!({"setup_done": true})))),
            Screen::Ready
        );
        assert_eq!(
            screen(Some(&Settings(json!({"setup_done": false})))),
            Screen::Setup
        );
        assert_eq!(screen(Some(&Settings(json!({})))), Screen::Setup);
    }
}
