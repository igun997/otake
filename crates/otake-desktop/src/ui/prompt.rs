//! Prompts: one question over the dialog, answered with a text or a yes or no.
//! From `web/src/lib/dialogs/PromptHost.svelte` and `stores/prompts.svelte.ts`.
//!
//! A prompt is asked for and answered through a channel. The receiver gets
//! the answer. When the prompt is cancelled (Escape, a click outside, Cancel)
//! or replaced by another one, the sender is dropped and the receiver gets an
//! error: treat that as "no".

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Context, Entity, FocusHandle, Focusable as _, SharedString, Window};
use tokio::sync::oneshot;

use super::button::Button;
use super::forms::field;
use super::input::TextField;
use super::modal::{dialog_actions, Modal, ModalSize};
use super::overlay::{self, Slot};
use crate::theme::{self, ActivePalette as _};

/// A question that wants a line of text: a name for a new folder, say.
pub struct TextPrompt {
    title: SharedString,
    label: SharedString,
    value: SharedString,
    ok: SharedString,
}

impl TextPrompt {
    /// The `label` names the field; the answer is the text, trimmed.
    pub fn new(title: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            label: label.into(),
            value: SharedString::default(),
            ok: "OK".into(),
        }
    }

    /// The text the field starts with.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = value.into();
        self
    }

    /// The text of the button that answers.
    pub fn ok(mut self, text: impl Into<SharedString>) -> Self {
        self.ok = text.into();
        self
    }
}

/// A question that wants a yes or a no, such as "Delete this note?".
pub struct ConfirmPrompt {
    title: SharedString,
    message: SharedString,
    ok: SharedString,
    danger: bool,
}

impl ConfirmPrompt {
    pub fn new(title: impl Into<SharedString>, message: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            ok: "OK".into(),
            danger: false,
        }
    }

    /// The text of the button that says yes.
    pub fn ok(mut self, text: impl Into<SharedString>) -> Self {
        self.ok = text.into();
        self
    }

    /// The yes button is a danger button: the question is about removing something.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

/// Asks for a line of text over the dialog. The receiver gets the trimmed
/// text when the user answers.
pub fn ask_text(
    window: &mut Window,
    cx: &mut App,
    prompt: TextPrompt,
) -> oneshot::Receiver<String> {
    let (answer, received) = oneshot::channel();
    let body =
        cx.new(|cx| TextBody::new(window, cx, prompt.value, prompt.label, prompt.ok, answer));
    let focus = body.read(cx).input.read(cx).focus_handle(cx).clone();
    open_prompt(
        window,
        cx,
        Modal::new(prompt.title)
            .size(ModalSize::Small)
            .body(body)
            .focus(focus),
    );
    received
}

/// Asks a yes or no question over the dialog. The receiver gets `true` for
/// yes. Cancelling gives `false`, and the receiver an error.
pub fn ask_confirm(
    window: &mut Window,
    cx: &mut App,
    prompt: ConfirmPrompt,
) -> oneshot::Receiver<bool> {
    let (answer, received) = oneshot::channel();
    let cancel = cx.focus_handle();
    let body = cx.new(|_| ConfirmBody {
        message: prompt.message,
        ok: prompt.ok,
        danger: prompt.danger,
        answer: Some(answer),
        cancel: cancel.clone(),
    });
    open_prompt(
        window,
        cx,
        Modal::new(prompt.title)
            .size(ModalSize::Small)
            .body(body)
            .focus(cancel),
    );
    received
}

/// Shows `modal` over the dialog of the window, which stays open under it: a question asked
/// from inside a dialog.
pub fn open_prompt(window: &mut Window, cx: &mut App, modal: Modal) {
    let layer = overlay::layer(window, cx);
    layer.update(cx, |overlays, cx| {
        overlays.open(Slot::Prompt, modal, window, cx);
    });
}

/// Closes the prompt, if one is open. Its answer is dropped, so the asker
/// gets the cancel.
pub fn close_prompt(window: &mut Window, cx: &mut App) {
    let layer = overlay::layer(window, cx);
    layer.update(cx, |overlays, cx| {
        overlays.close(Slot::Prompt, window, cx);
    });
}

/// The body of a text prompt: the field, Cancel and the answer button. Enter
/// in the field answers.
struct TextBody {
    input: Entity<InputState>,
    label: SharedString,
    ok: SharedString,
    answer: Option<oneshot::Sender<String>>,
    _enter: gpui_kit::Subscription,
}

impl TextBody {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        value: SharedString,
        label: SharedString,
        ok: SharedString,
        answer: oneshot::Sender<String>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let enter = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _: &Entity<InputState>, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit(window, cx);
                }
            },
        );
        Self {
            input,
            label,
            ok,
            answer: Some(answer),
            _enter: enter,
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if let Some(answer) = self.answer.take() {
            // The asker may have stopped waiting: then nobody needs the text.
            let _ = answer.send(text);
        }
        close_prompt(window, cx);
    }
}

impl Render for TextBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let field = field(self.label.clone(), TextField::new(&self.input), cx);
        let cancel = Button::new("prompt-cancel")
            .label("Cancel")
            .on_click(close_prompt);
        let ok = Button::new("prompt-ok")
            .label(self.ok.clone())
            .primary()
            .on_click(move |window, cx| {
                weak.update(cx, |this, cx| this.submit(window, cx)).ok();
            });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(field)
            .child(dialog_actions().child(cancel).child(ok))
    }
}

/// The body of a yes or no prompt: the message, Cancel and the yes button.
struct ConfirmBody {
    message: SharedString,
    ok: SharedString,
    danger: bool,
    answer: Option<oneshot::Sender<bool>>,
    cancel: FocusHandle,
}

impl ConfirmBody {
    fn finish(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(answer) = self.answer.take() {
            let _ = answer.send(yes);
        }
        close_prompt(window, cx);
    }
}

impl Render for ConfirmBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = cx.palette().text;
        let no_weak = cx.weak_entity();
        let yes_weak = cx.weak_entity();
        let cancel = Button::new("prompt-cancel")
            .label("Cancel")
            .focus_handle(self.cancel.clone())
            .on_click(move |window, cx| {
                no_weak
                    .update(cx, |this, cx| this.finish(false, window, cx))
                    .ok();
            });
        let mut ok = Button::new("prompt-ok")
            .label(self.ok.clone())
            .on_click(move |window, cx| {
                yes_weak
                    .update(cx, |this, cx| this.finish(true, window, cx))
                    .ok();
            });
        ok = if self.danger {
            ok.danger()
        } else {
            ok.primary()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .min_w_0()
                    .text_size(theme::TEXT_UI)
                    .line_height(px(21.))
                    .text_color(text)
                    .child(self.message.clone()),
            )
            .child(dialog_actions().child(cancel).child(ok))
    }
}
