//! The command line: the field at the foot of the page column, on every
//! screen. A `›` in accent-text, a mono field, and a Run button. Enter runs
//! what was written; what it starts shows in the agent's room, which opens.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::Focusable as _;
use gpui_kit::{div, px, App, Context, Entity, EventEmitter, FocusHandle, Subscription, Window};

use crate::agent::Agent;
use crate::theme::{self, ActivePalette as _};
use crate::ui::Button;
use crate::workspace::Workspace;

/// The command line started a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked;

pub struct Command {
    agent: Entity<Agent>,
    input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Asked> for Command {}

impl Command {
    pub fn new(
        agent: Entity<Agent>,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Command {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Ask, or tell Otake what to do")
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
        // The agent's state (a chat model, a run in progress, a folder scope) draws here too.
        let watching = cx.observe(&agent, |_, _, cx| cx.notify());
        let following = cx.observe(&workspace, |_, _, cx| cx.notify());
        Command {
            agent,
            input,
            _subscriptions: vec![submitted, watching, following],
        }
    }

    /// The focus handle of the field: Ctrl+J puts the keys in it.
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }

    /// Starts a run with what is written, when there is something and the agent is free.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let text = text.trim().to_owned();
        let agent = self.agent.read(cx);
        if text.is_empty() || agent.busy() || !agent.ready() {
            return;
        }
        self.agent.update(cx, |agent, cx| {
            let scope = agent.scope.clone();
            agent.ask(&text, &scope, cx);
        });
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.emit(Asked);
        cx.notify();
    }

    /// What the field says while it is empty: the scope it asks about, or that no model is set.
    fn placeholder(&self, cx: &App) -> String {
        let agent = self.agent.read(cx);
        if !agent.ready() {
            return "No chat model is set up.".to_owned();
        }
        match agent
            .scope
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
        {
            Some(folder) if !agent.scope.is_empty() => format!("Ask about {folder}"),
            _ => "Ask, or tell Otake what to do".to_owned(),
        }
    }
}

impl Render for Command {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let (ready, busy) = {
            let agent = self.agent.read(cx);
            (agent.ready(), agent.busy())
        };
        let empty = self.input.read(cx).value().is_empty();
        let placeholder = self.placeholder(cx);
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
        });
        let view = cx.entity().downgrade();
        let disabled = !ready || busy || empty;
        // The primary action is the accent only while it can be pressed: disabled, it is neutral.
        let run = Button::new("command-run")
            .label(if busy { "Running" } else { "Run" })
            .busy(busy)
            .disabled(disabled)
            .when(!disabled, |run| run.primary())
            .on_click(move |window, cx| {
                view.update(cx, |this, cx| this.run(window, cx)).ok();
            });
        div()
            .h(theme::COMMAND_H)
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .bg(palette.bg_elev)
            .border_t_1()
            .border_color(palette.border)
            .child(
                div()
                    .flex_none()
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.accent_text)
                    .child("›"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    // What is typed is mono; the placeholder is the sans of the interface.
                    .when(!empty, |field| field.font_family(theme::FONT_MONO))
                    .text_size(theme::TEXT_UI)
                    .child(Input::new(&self.input).appearance(false).disabled(!ready)),
            )
            .child(run)
    }
}
