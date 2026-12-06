//! The window: what it shows while the app is not there yet, and the frame
//! of the workspace on screen once it is.

pub mod file_menu;
mod frame;
pub mod header;
mod right;
mod sidebar;
mod tabs;

use gpui_kit::prelude::*;
use gpui_kit::{div, svg, Context, Entity, FontWeight, SharedString, Subscription, Window};

use crate::app::AppModel;
use crate::assets;
use crate::theme::{self, ActivePalette as _};

pub use frame::Frame;

pub struct Shell {
    app: Entity<AppModel>,
    /// The frame of the workspace on screen, with that workspace's id.
    frame: Option<(String, Entity<Frame>)>,
    _subscriptions: [Subscription; 2],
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
            _subscriptions: [observing, appearance],
        }
    }

    /// The frame of the workspace on screen, made when that workspace
    /// changes.
    fn current_frame(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Frame>> {
        let Some(workspace) = self.app.read(cx).current.clone() else {
            self.frame = None;
            return None;
        };
        let id = workspace.read(cx).id().to_owned();
        match &self.frame {
            Some((shown, frame)) if *shown == id => Some(frame.clone()),
            _ => {
                let app = self.app.clone();
                let frame = cx.new(|cx| Frame::new(app, workspace, window, cx));
                self.frame = Some((id, frame.clone()));
                Some(frame)
            }
        }
    }
}

/// The mark over a line of text, in the middle of the window.
fn notice(text: SharedString, failed: bool, cx: &Context<Shell>) -> impl IntoElement {
    let palette = cx.palette();
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_4()
        .child(
            svg()
                .data(assets::MARK)
                .size(gpui_kit::px(56.))
                .text_color(palette.text),
        )
        .child(
            div()
                .text_size(theme::TEXT_UI)
                .font_weight(FontWeight::MEDIUM)
                .text_color(if failed {
                    palette.danger
                } else {
                    palette.text_muted
                })
                .child(text),
        )
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.current_frame(window, cx);
        let app = self.app.read(cx);
        let palette = cx.palette();
        let content = match (frame, &app.info, &app.error) {
            (Some(frame), _, _) => frame.into_any_element(),
            (None, None, Some(error)) => notice(error.clone(), true, cx).into_any_element(),
            (None, None, None) => notice("Starting Otake…".into(), false, cx).into_any_element(),
            (None, Some(_), _) => notice("No workspace yet.".into(), false, cx).into_any_element(),
        };
        div()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .font_family(theme::FONT_UI)
            .text_size(theme::TEXT_UI)
            .child(content)
    }
}
