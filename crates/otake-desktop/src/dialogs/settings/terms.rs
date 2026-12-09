//! Settings: the terms of the workspace. A term is the spelling of a name, a
//! product or an abbreviation, with the ways it was misheard. Whisper is told
//! the terms before it listens, and the misheard forms are corrected in every
//! transcript. The list loads and saves on its own, not with the settings draft.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, AsyncWindowContext, Context, Div, Entity, WeakEntity, Window};

use crate::api::{Api, Term};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    field_hint, icon_button, notice, row, rows, section_title, show_toast, stack, Button,
    TextField, ToastKind, Tone,
};
use crate::workspace::Workspace;

/// One term being edited: its spelling, and the misheard forms in one comma separated field.
struct Entry {
    term: Entity<InputState>,
    heard: Entity<InputState>,
}

impl Entry {
    fn new(
        term: String,
        heard: String,
        window: &mut Window,
        cx: &mut Context<TermsEditor>,
    ) -> Entry {
        Entry {
            term: cx.new(|cx| InputState::new(window, cx).default_value(term)),
            heard: cx.new(|cx| InputState::new(window, cx).default_value(heard)),
        }
    }
}

/// The list of the workspace's terms, with the button that adds one and the one that saves.
pub struct TermsEditor {
    api: Api,
    workspace_id: String,
    /// Without write access the list is read only.
    writable: bool,
    entries: Vec<Entry>,
    load_error: String,
    saving: bool,
}

impl TermsEditor {
    pub fn new(
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TermsEditor {
        let (api, workspace_id, writable) = {
            let workspace = workspace.read(cx);
            (
                workspace.api().clone(),
                workspace.id().to_owned(),
                workspace.info.can_write(),
            )
        };
        let editor = TermsEditor {
            api,
            workspace_id,
            writable,
            entries: Vec::new(),
            load_error: String::new(),
            saving: false,
        };
        editor.load(window, cx);
        editor
    }

    fn load(&self, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.terms(&self.workspace_id);
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    match answer {
                        Ok(terms) => {
                            this.load_error.clear();
                            this.show(terms.terms, window, cx);
                        }
                        Err(err) => this.load_error = err.message,
                    }
                    cx.notify();
                });
            },
        )
        .detach();
    }

    /// Replaces the rows with the terms as the server has them.
    fn show(&mut self, terms: Vec<Term>, window: &mut Window, cx: &mut Context<Self>) {
        self.entries = terms
            .into_iter()
            .map(|term| Entry::new(term.term, term.heard.join(", "), window, cx))
            .collect();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = Entry::new(String::new(), String::new(), window, cx);
        entry.term.update(cx, |input, cx| input.focus(window, cx));
        self.entries.push(entry);
        cx.notify();
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.entries.len() {
            self.entries.remove(index);
        }
        cx.notify();
    }

    /// Sends the list as it reads now. A row with misheard forms and no spelling is refused here,
    /// and an empty row is left out.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let mut terms = Vec::new();
        for entry in &self.entries {
            let term = entry.term.read(cx).value().trim().to_owned();
            let heard: Vec<String> = entry
                .heard
                .read(cx)
                .value()
                .split(',')
                .map(str::trim)
                .filter(|word| !word.is_empty())
                .map(str::to_owned)
                .collect();
            if term.is_empty() {
                if heard.is_empty() {
                    continue;
                }
                show_toast(window, cx, ToastKind::Error, "Every term needs a spelling.");
                return;
            }
            terms.push(Term { term, heard });
        }
        self.saving = true;
        cx.notify();
        let call = self.api.set_terms(&self.workspace_id, &terms);
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.saving = false;
                    match answer {
                        Ok(stored) => {
                            this.show(stored.terms, window, cx);
                            show_toast(window, cx, ToastKind::Ok, "Terms saved.");
                        }
                        Err(err) => show_toast(window, cx, ToastKind::Error, err.message),
                    }
                    cx.notify();
                });
            },
        )
        .detach();
    }

    fn entry_row(&self, index: usize, entry: &Entry, this: &WeakEntity<Self>, cx: &App) -> Div {
        let mut line = row(cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(TextField::new(&entry.term).disabled(!self.writable)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(TextField::new(&entry.heard).disabled(!self.writable)),
            );
        if self.writable {
            let remove = this.clone();
            line = line.child(
                icon_button(
                    ("term-remove", index),
                    IconName::Trash,
                    "Remove",
                    px(28.),
                    cx,
                )
                .on_click(move |_, _, cx| {
                    remove.update(cx, |this, cx| this.remove(index, cx)).ok();
                }),
            );
        }
        line
    }
}

impl Render for TermsEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let muted = cx.palette().text_muted;
        let mut block = stack()
            .child(section_title("Terms", cx))
            .child(field_hint(
                "Names, products and abbreviations as they are spelled. Whisper is told them before it listens, and the ways they were misheard are corrected in every transcript.",
                cx,
            ));
        if !self.load_error.is_empty() {
            block = block.child(notice(self.load_error.clone(), Tone::Danger, None, cx));
        }
        if self.entries.is_empty() {
            block = block.child(
                rows(cx).child(
                    row(cx).child(
                        div()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(muted)
                            .child("No terms yet."),
                    ),
                ),
            );
        } else {
            let header = div()
                .flex()
                .gap(px(12.))
                .text_size(theme::TEXT_SMALL)
                .text_color(muted)
                .child(div().flex_1().min_w_0().child("Spelling"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child("Misheard as, comma separated"),
                );
            let items: Vec<Div> = self
                .entries
                .iter()
                .enumerate()
                .map(|(index, entry)| self.entry_row(index, entry, &this, cx))
                .collect();
            block = block.child(header).child(rows(cx).children(items));
        }
        if self.writable {
            let add = this.clone();
            let save = this.clone();
            block = block.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        Button::new("terms-add")
                            .label("Add term")
                            .ghost()
                            .small()
                            .disabled(self.saving)
                            .on_click(move |window, cx| {
                                add.update(cx, |this, cx| this.add(window, cx)).ok();
                            }),
                    )
                    .child(
                        Button::new("terms-save")
                            .label("Save")
                            .primary()
                            .disabled(self.saving)
                            .busy(self.saving)
                            .on_click(move |window, cx| {
                                save.update(cx, |this, cx| this.save(window, cx)).ok();
                            }),
                    ),
            );
        }
        block
    }
}
