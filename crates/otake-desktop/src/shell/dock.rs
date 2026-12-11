//! The dock: the agent's prompt at the foot of every page but the agent's own. A pill, centred,
//! with the send button at its end and an open button beside it. What is sent, and the chip
//! above the pill, open the agent's sheet. While the sheet is closed the chip says what the
//! agent is doing, or that it answered.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, px, App, Context, Div, Entity, EventEmitter, FocusHandle, FontWeight, SharedString,
    Stateful, Subscription, Window,
};

use crate::agent::Agent;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, agent as parts};
use crate::workspace::{Target, Workspace};

/// The dock sent a request, or the person asked for the agent to be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open;

pub struct Dock {
    agent: Entity<Agent>,
    workspace: Entity<Workspace>,
    input: Entity<InputState>,
    /// Whether the agent was working at the last look: a run that ends with the sheet closed
    /// is an answer the chip reports.
    was_busy: bool,
    /// A run ended while the sheet was closed, and nobody has opened it since.
    answered: bool,
    /// Whether the sheet is open: the chip is not shown over it.
    sheet_open: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Open> for Dock {}

impl Dock {
    pub fn new(
        agent: Entity<Agent>,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Dock {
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
        let watching = cx.observe(&agent, |this: &mut Self, _, cx| this.agent_changed(cx));
        let following = cx.observe(&workspace, |this: &mut Self, _, cx| {
            // The agent's page shows what the chip would say: it is seen there, so it is not news.
            if this.on_agent_page(cx) {
                this.answered = false;
            }
            cx.notify();
        });
        let was_busy = agent.read(cx).busy();
        Dock {
            agent,
            workspace,
            input,
            was_busy,
            answered: false,
            sheet_open: false,
            _subscriptions: vec![submitted, watching, following],
        }
    }

    /// The focus handle of the field: Ctrl+J puts the keys in it.
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }

    /// Tells the dock whether the sheet is open. Opening it clears the answer the chip showed.
    pub fn set_sheet_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.sheet_open = open;
        if open {
            self.answered = false;
        }
        cx.notify();
    }

    /// A run ending while the sheet is closed is an answer for the chip.
    fn agent_changed(&mut self, cx: &mut Context<Self>) {
        let busy = self.agent.read(cx).busy();
        if self.was_busy && !busy && !self.sheet_open && !self.on_agent_page(cx) {
            self.answered = true;
        }
        self.was_busy = busy;
        cx.notify();
    }

    /// Whether the agent's own page is the open tab: the dock is not shown there.
    fn on_agent_page(&self, cx: &App) -> bool {
        matches!(self.workspace.read(cx).active(), Some(Target::Agent))
    }

    /// Starts a run with what is written, when there is something and the agent is free.
    /// What is sent opens the sheet.
    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let text = text.trim().to_owned();
        let agent = self.agent.read(cx);
        if text.is_empty() || agent.busy() || !agent.ready() || agent.sending > 0 {
            return;
        }
        self.agent.update(cx, |agent, cx| {
            let scope = agent.scope.clone();
            agent.ask(&text, &scope, cx);
        });
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.emit(Open);
        cx.notify();
    }

    /// The chip above the pill: while the agent works, its latest step; after an answer, the
    /// title of the run. Either one opens the sheet.
    fn chip(&self, busy: bool, palette: &Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.sheet_open || !(busy || self.answered) {
            return None;
        }
        let agent = self.agent.read(cx);
        let last = agent.runs().last();
        let what = if busy {
            last.and_then(|run| run.steps.last().cloned())
                .unwrap_or_else(|| "Starting".to_owned())
        } else {
            let title = last
                .map(|run| {
                    if run.title.is_empty() {
                        run.ask.clone()
                    } else {
                        run.title.clone()
                    }
                })
                .unwrap_or_default();
            format!("Answered: {title}")
        };
        let hover = palette.bg_hover;
        let view = cx.entity().downgrade();
        let mut chip = div()
            .id("dock-chip")
            .h(px(32.))
            .max_w_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(theme::RADIUS_PILL)
            .bg(palette.bg)
            .shadow(palette.shadow())
            .text_size(theme::TEXT_SMALL)
            .text_color(palette.text_muted)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(move |_, _, cx| {
                view.update(cx, |_, cx| cx.emit(Open)).ok();
            });
        if busy {
            chip = chip.child(ui::spinner(px(12.), palette.accent));
        }
        Some(
            chip.child(div().min_w_0().truncate().child(SharedString::from(what)))
                .child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.accent_text)
                        .child("Show"),
                ),
        )
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let (ready, busy) = {
            let agent = self.agent.read(cx);
            (agent.ready(), agent.busy())
        };
        let empty = self.input.read(cx).value().is_empty();
        let placeholder = self.agent.read(cx).hint();
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
        });
        let view = cx.entity().downgrade();
        let sendable = ready && !busy && !empty;
        let send = parts::send_button("dock-send", busy, sendable, &palette, move |window, cx| {
            view.update(cx, |this, cx| this.run(window, cx)).ok();
        });
        // A folder asked about is named in the pill, with the way to let go of it.
        let scope = self.agent.read(cx).scope.clone();
        let folder = (!scope.is_empty()).then(|| {
            let name = scope.rsplit('/').next().unwrap_or(&scope).to_owned();
            let agent = self.agent.clone();
            div()
                .flex_none()
                .max_w(px(220.))
                .h(px(32.))
                .pl(px(10.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(theme::RADIUS_PILL)
                .bg(palette.bg_input)
                .text_size(theme::TEXT_SMALL)
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text_muted)
                .child(ui::icon(IconName::Folder, px(14.), palette.text_muted))
                .child(div().min_w_0().truncate().child(SharedString::from(name)))
                .child(
                    ui::icon_button(
                        "dock-scope-drop",
                        IconName::X,
                        "Ask about the whole workspace",
                        px(24.),
                        cx,
                    )
                    .on_click(move |_, _, cx| {
                        agent.update(cx, |agent, cx| {
                            agent.scope.clear();
                            cx.notify();
                        });
                    }),
                )
        });
        let pill = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .py(px(8.))
            .pl(px(18.))
            .pr(px(8.))
            .rounded(px(26.))
            .bg(palette.bg)
            .border_1()
            .border_color(palette.border)
            .shadow(palette.shadow())
            .when(folder.is_some(), |pill| pill.pl(px(8.)))
            .when_some(folder, |pill, folder| pill.child(folder))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme::TEXT_UI)
                    .child(Input::new(&self.input).appearance(false).disabled(!ready)),
            )
            .child(send);
        let pill = parts::busy_ring(
            "dock-ring",
            div().flex_1().min_w_0(),
            pill,
            px(26.),
            busy,
            cx.reduce_motion(),
        );
        let open = ui::icon_button(
            "dock-open",
            IconName::Maximize2,
            "Open the agent",
            px(32.),
            cx,
        )
        .on_click({
            let view = cx.entity().downgrade();
            move |_, _, cx| {
                view.update(cx, |_, cx| cx.emit(Open)).ok();
            }
        });
        let chip = self.chip(busy, &palette, cx);
        div()
            .w_full()
            .flex_none()
            .px(px(24.))
            .pt(px(6.))
            .pb(px(14.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .when_some(chip, |dock, chip| dock.child(chip))
            .child(
                div()
                    .w_full()
                    .max_w(px(680.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(pill)
                    .child(open),
            )
    }
}
