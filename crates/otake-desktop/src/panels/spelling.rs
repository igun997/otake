//! The Spelling section of the AI panel: the words the model is not sure of,
//! each with the spelling it proposes, and a form for a word of the reviewer's
//! own. Every action is one call to `POST /spelling`, and the meta it answers
//! takes the place of the panel's. From the terms review contract.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AsyncWindowContext, Context, Div, Entity, FontWeight, Subscription, WeakEntity, Window,
};

use super::ai::{heading, hint, section, small, AiPanel};
use crate::api::{Replacement, Suggestion};
use crate::theme::{self, Palette};
use crate::ui::{self, field, Button, Checkbox, TextField, ToastKind};

/// The section's state between renders: a row per suggestion, and the form
/// for a word of the reviewer's own.
pub(super) struct Spelling {
    rows: Vec<Row>,
    /// The word in the transcript, and its spelling, for the form.
    own_heard: Entity<InputState>,
    own_meant: Entity<InputState>,
    /// Keep the corrections as terms of the workspace. Checked by default.
    remember: bool,
    /// A call is running: the actions wait for it.
    busy: bool,
}

/// A suggestion, with the field that holds the spelling to write.
struct Row {
    suggestion: Suggestion,
    /// Starts as the spelling the model proposes; Replace writes what is in it.
    meant: Entity<InputState>,
    /// Enter in the field accepts the row.
    _enter: Subscription,
}

impl Spelling {
    pub(super) fn new(window: &mut Window, cx: &mut Context<AiPanel>) -> Spelling {
        Spelling {
            rows: Vec::new(),
            own_heard: cx.new(|cx| InputState::new(window, cx)),
            own_meant: cx.new(|cx| InputState::new(window, cx)),
            remember: true,
            busy: false,
        }
    }

    /// Takes the suggestions of a meta, in the order the server sent them. A
    /// suggestion that is still there keeps its field, so a spelling being
    /// typed survives a reload of the meta.
    fn sync(&mut self, suggestions: &[Suggestion], window: &mut Window, cx: &mut Context<AiPanel>) {
        let mut old = std::mem::take(&mut self.rows);
        self.rows = suggestions
            .iter()
            .map(
                |suggestion| match old.iter().position(|row| row.suggestion == *suggestion) {
                    Some(index) => old.swap_remove(index),
                    None => Row::new(suggestion.clone(), window, cx),
                },
            )
            .collect();
    }
}

impl Row {
    fn new(suggestion: Suggestion, window: &mut Window, cx: &mut Context<AiPanel>) -> Row {
        let meant =
            cx.new(|cx| InputState::new(window, cx).default_value(suggestion.meant.clone()));
        let heard = suggestion.heard.clone();
        let enter = cx.subscribe_in(
            &meant,
            window,
            move |this: &mut AiPanel, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.accept(&heard, window, cx);
                }
            },
        );
        Row {
            suggestion,
            meant,
            _enter: enter,
        }
    }
}

impl AiPanel {
    /// Makes the rows of the suggestions of a meta. The form is made the first time.
    pub(super) fn sync_spelling(
        &mut self,
        suggestions: &[Suggestion],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.spelling
            .get_or_insert_with(|| Spelling::new(window, cx))
            .sync(suggestions, window, cx);
    }

    /// Writes the spelling in the field of the row of `heard`.
    fn accept(&mut self, heard: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.spelling.as_ref().and_then(|spelling| {
            spelling
                .rows
                .iter()
                .find(|row| row.suggestion.heard == heard)
        }) else {
            return;
        };
        let meant = row.meant.read(cx).value().trim().to_owned();
        let message = format!("Replaced {heard} by {meant}.");
        let replace = vec![Replacement {
            heard: heard.to_owned(),
            meant,
        }];
        self.send(replace, Vec::new(), message, false, window, cx);
    }

    fn dismiss(&mut self, heard: &str, window: &mut Window, cx: &mut Context<Self>) {
        let message = format!("Dismissed {heard}.");
        self.send(
            Vec::new(),
            vec![heard.to_owned()],
            message,
            false,
            window,
            cx,
        );
    }

    /// Writes the spelling of every row, each in its field.
    fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spelling) = self.spelling.as_ref() else {
            return;
        };
        let replace: Vec<Replacement> = spelling
            .rows
            .iter()
            .map(|row| Replacement {
                heard: row.suggestion.heard.clone(),
                meant: row.meant.read(cx).value().trim().to_owned(),
            })
            .collect();
        if replace.is_empty() {
            return;
        }
        let message = format!("Replaced {}.", counted(replace.len() as u64, "spelling"));
        self.send(replace, Vec::new(), message, false, window, cx);
    }

    /// Replaces a word of the reviewer's own everywhere in the transcript.
    fn replace_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spelling) = self.spelling.as_ref() else {
            return;
        };
        let heard = spelling.own_heard.read(cx).value().trim().to_owned();
        let meant = spelling.own_meant.read(cx).value().trim().to_owned();
        let message = format!("Replaced {heard} by {meant}.");
        let replace = vec![Replacement { heard, meant }];
        self.send(replace, Vec::new(), message, true, window, cx);
    }

    /// One call to `POST /spelling` for this recording. The meta it answers
    /// replaces the panel's, and `message` is shown when it did. The form is
    /// cleared on success when `clear_form` is set.
    fn send(
        &mut self,
        replace: Vec<Replacement>,
        dismiss: Vec<String>,
        message: String,
        clear_form: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spelling) = self.spelling.as_mut() else {
            return;
        };
        if spelling.busy {
            return;
        }
        spelling.busy = true;
        let remember = spelling.remember;
        cx.notify();
        let (api, workspace) = {
            let workspace = self.workspace.read(cx);
            (workspace.api().clone(), workspace.id().to_owned())
        };
        let call = api.correct_spelling(&workspace, &self.path, &replace, &dismiss, remember);
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if let Some(spelling) = this.spelling.as_mut() {
                        spelling.busy = false;
                        if clear_form && answer.is_ok() {
                            spelling
                                .own_heard
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            spelling
                                .own_meant
                                .update(cx, |input, cx| input.set_value("", window, cx));
                        }
                    }
                    match answer {
                        Ok(meta) => {
                            this.apply(meta, window, cx);
                            this.changed = true;
                            ui::show_toast(window, cx, ToastKind::Ok, message);
                        }
                        Err(err) => ui::show_toast(window, cx, ToastKind::Error, err.message),
                    }
                    cx.notify();
                });
            },
        )
        .detach();
    }

    /// The Spelling section: the suggestions to check, the box that keeps the
    /// corrections, and the form for a word of the reviewer's own. A reader
    /// without write access sees the suggestions and no actions.
    pub(super) fn spelling_block(&self, palette: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let spelling = self.spelling.as_ref()?;
        let writable = self.workspace.read(cx).info.can_write();
        if !writable && spelling.rows.is_empty() {
            return None;
        }
        let busy = spelling.busy;
        let panel = cx.entity();
        let mut block = section(palette).child(heading("Spelling", palette));
        if !spelling.rows.is_empty() {
            let count = counted(spelling.rows.len() as u64, "spelling");
            block = block.child(hint(&format!("{count} to check"), palette));
            let mut list = div().flex().flex_col().gap(px(10.)).w_full();
            for (index, row) in spelling.rows.iter().enumerate() {
                list = list.child(self.spelling_row(index, row, writable, busy, palette, cx));
            }
            block = block.child(list);
            if writable {
                let replace_all = panel.clone();
                block = block.child(
                    Button::new("spelling-all")
                        .label("Replace all")
                        .primary()
                        .small()
                        .disabled(busy)
                        .on_click(move |window, cx| {
                            replace_all.update(cx, |this, cx| this.replace_all(window, cx))
                        }),
                );
            }
        }
        if writable {
            let remember = panel.clone();
            block = block.child(
                Checkbox::new("spelling-remember", spelling.remember)
                    .label("Remember for this workspace")
                    .disabled(busy)
                    .on_change(move |on, _, cx| {
                        remember.update(cx, |this, cx| {
                            if let Some(spelling) = this.spelling.as_mut() {
                                spelling.remember = on;
                            }
                            cx.notify();
                        })
                    }),
            );
            let replace_own = panel.clone();
            block = block.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .w_full()
                    .child(heading("Replace a word everywhere", palette))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_end()
                            .gap(px(8.))
                            .child(
                                field(
                                    "Word in the transcript",
                                    TextField::new(&spelling.own_heard).disabled(busy),
                                    cx,
                                )
                                .flex_1()
                                .min_w(px(160.)),
                            )
                            .child(
                                field(
                                    "Spelling",
                                    TextField::new(&spelling.own_meant).disabled(busy),
                                    cx,
                                )
                                .flex_1()
                                .min_w(px(160.)),
                            )
                            .child(
                                Button::new("spelling-own")
                                    .label("Replace")
                                    .primary()
                                    .small()
                                    .disabled(busy)
                                    .on_click(move |window, cx| {
                                        replace_own
                                            .update(cx, |this, cx| this.replace_own(window, cx))
                                    }),
                            ),
                    ),
            );
        }
        Some(block)
    }

    /// One suggestion: the word as heard, the field with the spelling, the
    /// count, the actions, and the passage it is in.
    fn spelling_row(
        &self,
        index: usize,
        row: &Row,
        writable: bool,
        busy: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let suggestion = &row.suggestion;
        let panel = cx.entity();
        let mut line = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(suggestion.heard.clone()),
            )
            .child(small("→", palette));
        if writable {
            line = line.child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .child(TextField::new(&row.meant).height(px(28.)).disabled(busy)),
            );
        } else {
            line = line.child(div().child(suggestion.meant.clone()));
        }
        line = line.child(small(&counted(suggestion.count, "time"), palette));
        if writable {
            let accept = panel.clone();
            let accept_heard = suggestion.heard.clone();
            let dismiss_heard = suggestion.heard.clone();
            line = line
                .child(
                    Button::new(("spelling-replace", index))
                        .label("Replace")
                        .primary()
                        .small()
                        .disabled(busy)
                        .on_click(move |window, cx| {
                            accept.update(cx, |this, cx| this.accept(&accept_heard, window, cx))
                        }),
                )
                .child(
                    Button::new(("spelling-dismiss", index))
                        .label("Dismiss")
                        .ghost()
                        .small()
                        .disabled(busy)
                        .on_click(move |window, cx| {
                            panel.update(cx, |this, cx| this.dismiss(&dismiss_heard, window, cx))
                        }),
                );
        }
        div().flex().flex_col().gap(px(2.)).child(line).child(
            div()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child(suggestion.context.clone()),
        )
    }
}

/// "1 time", "4 times": a count with its word.
fn counted(count: u64, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}
