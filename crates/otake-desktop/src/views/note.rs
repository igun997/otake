//! A note in its tab: the page with its title, the banners that say what
//! happened on disk, and the two ways to see the text, reading and editing.
//! Measures follow `NoteView.svelte` of the web UI.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Sizable as _, Size};
use gpui_kit::prelude::*;
use gpui_kit::{
    canvas, div, point, px, AnyElement, App, AsyncApp, AsyncWindowContext, ClickEvent, Context,
    Div, Entity, FontWeight, KeyDownEvent, ScrollHandle, SharedString, Stateful, Subscription,
    WeakEntity, Window,
};

use crate::api::{ApiError, Edited};
use crate::app::Otake;
use crate::assets::IconName;
use crate::diff::diff_lines;
use crate::docs::{renamed_path, Doc, DocEvent};
use crate::paths;
use crate::shell::header::Header;
use crate::theme::{self, ActivePalette as _};
use crate::times::{format_time, now_ms, relative_time};
use crate::ui::{self, ToastKind};
use crate::views::editor::NoteEditor;
use crate::views::reader::{Reader, ReaderEvent};
use crate::views::revision;
use crate::workspace::{Changed, Workspace};

/// Below this width of the page area the page margins shrink.
const NARROW: f32 = 900.;

/// How many frames a reveal waits for the reader to paint the line it wants.
const REVEAL_FRAMES: u32 = 120;

/// The title as the user is typing it, in a field that replaces the title.
struct Rename {
    state: Entity<InputState>,
    _submitted: Subscription,
}

/// The reading view of a saved state of the note, open in place of the note.
struct Viewer {
    /// The revision shown, by its id.
    id: String,
    reader: Entity<Reader>,
    _following: Subscription,
}

pub struct NoteView {
    path: String,
    workspace: Entity<Workspace>,
    doc: Entity<Doc>,
    editor: Option<Entity<NoteEditor>>,
    reader: Option<(Entity<Reader>, Subscription)>,
    /// The saved state on screen, when the viewer shows one.
    viewer: Option<Viewer>,
    /// The latest change to the note, for the "Edited by" line.
    edited: Option<Edited>,
    /// Counts the meta questions asked, so that a late answer to an old one is dropped.
    edited_asked: u64,
    /// A restore is being written.
    restoring: bool,
    rename: Option<Rename>,
    /// A line to bring into view. Shared with the paint that scrolls to it.
    reveal: Rc<Cell<Option<u32>>>,
    /// Frames the pending reveal has waited for the reader to paint.
    reveal_frames: Rc<Cell<u32>>,
    /// The scroll position of the page.
    scroll: ScrollHandle,
    /// The page area is narrower than [`NARROW`]: set while painting.
    narrow: Rc<Cell<bool>>,
    /// The editor's content height last drawn, to size the editor once it is known.
    content_height: f32,
    _subscriptions: Vec<Subscription>,
}

impl NoteView {
    pub fn new(
        path: String,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> NoteView {
        let changes =
            cx.subscribe(
                &workspace,
                |this: &mut Self, _, change: &Changed, cx| match change {
                    Changed::Moved { from, to } if paths::is_within(&this.path, from) => {
                        this.path = paths::remap(&this.path, from, to);
                        this.load_edited(cx);
                        cx.notify();
                    }
                    Changed::Reveal { path, line } if *path == this.path => {
                        this.reveal.set(Some(*line));
                        this.reveal_frames.set(0);
                        cx.notify();
                    }
                    Changed::Meta { path } if *path == this.path => this.load_edited(cx),
                    Changed::Viewer => cx.notify(),
                    _ => {}
                },
            );
        let doc = workspace.update(cx, |workspace, cx| workspace.note_doc(&path, cx));
        let following = cx.observe(&doc, |this: &mut Self, _, cx| {
            this.sync_reader(cx);
            cx.notify();
        });
        let failures = cx.subscribe_in(&doc, window, |_, _, event: &DocEvent, window, cx| {
            if let DocEvent::Failed(message) = event {
                ui::show_toast(window, cx, ToastKind::Error, message.clone());
            }
        });
        let mut view = NoteView {
            path,
            workspace,
            doc,
            editor: None,
            reader: None,
            viewer: None,
            edited: None,
            edited_asked: 0,
            restoring: false,
            rename: None,
            reveal: Rc::new(Cell::new(None)),
            reveal_frames: Rc::new(Cell::new(0)),
            scroll: ScrollHandle::new(),
            narrow: Rc::new(Cell::new(false)),
            content_height: 0.,
            _subscriptions: vec![changes, following, failures],
        };
        view.load_edited(cx);
        view
    }

    /// The latest change to the note, from its meta.
    fn load_edited(&mut self, cx: &mut Context<Self>) {
        self.edited_asked += 1;
        let asked = self.edited_asked;
        let workspace = self.workspace.read(cx);
        let call = workspace.api().meta(workspace.id(), &self.path);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if let (true, Ok(meta)) = (this.edited_asked == asked, answer) {
                    this.edited = meta.edited;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The reading view of the saved state `id`, whose text is `content`.
    fn new_viewer(
        &self,
        id: String,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Viewer {
        let (workspace, path) = (self.workspace.clone(), self.path.clone());
        let reader = cx.new(|cx| Reader::new(workspace, path.clone(), window, cx));
        reader.update(cx, |reader, cx| reader.set_source(&path, &content, cx));
        let following = cx.subscribe_in(
            &reader,
            window,
            |this: &mut Self, _, event: &ReaderEvent, window, cx| {
                // A saved state is read only: its task boxes do nothing.
                if !matches!(event, ReaderEvent::ToggleTask { .. }) {
                    this.reader_event(event, window, cx);
                }
            },
        );
        Viewer {
            id,
            reader,
            _following: following,
        }
    }

    pub fn toggle_changes(&mut self, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.toggle_changes(cx));
    }

    pub fn close_revision(&mut self, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.close_revision(cx));
    }

    /// "Restore this version": the saved state is written back as the new
    /// text of the note. Unsaved edits go to disk first, so they stay in the
    /// history next to the restored text.
    pub fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restoring {
            return;
        }
        let workspace = self.workspace.read(cx);
        let Some(viewing) = workspace
            .revision
            .as_ref()
            .filter(|viewing| viewing.path == self.path)
        else {
            return;
        };
        let (id, when) = (viewing.revision.id.clone(), viewing.revision.time);
        let (api, workspace_id) = (workspace.api().clone(), workspace.id().to_owned());
        let path = self.path.clone();
        let flush = self.doc.update(cx, |doc, _| doc.start_write(false));
        let doc = self.doc.clone();
        let call = api.restore_revision(&workspace_id, &id);
        self.restoring = true;
        cx.notify();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                if let Some((text, write)) = flush {
                    let answer = write.await;
                    doc.update(cx, |doc, cx| doc.finish_write(text, answer, cx));
                }
                let answer = call.await;
                this.update_in(cx, |this, window, cx| {
                    this.restoring = false;
                    match answer {
                        Ok(restored) => {
                            this.workspace.update(cx, |workspace, cx| {
                                workspace.close_revision(cx);
                                workspace.doc_disk_changed(&path, restored.mtime, cx);
                                workspace.history_changed(&path, cx);
                            });
                            ui::show_toast(
                                window,
                                cx,
                                ToastKind::Ok,
                                format!("Restored the version of {}.", format_time(when)),
                            );
                        }
                        Err(error) => ui::show_toast(window, cx, ToastKind::Error, error.message),
                    }
                    cx.notify();
                })
                .ok();
            },
        )
        .detach();
    }

    /// What the saved state on screen has that the note does not, and the
    /// other way round, as the lines of the diff.
    fn changes_view(&self, cx: &App) -> Div {
        let text: &str = self
            .doc
            .read(cx)
            .buffer()
            .map_or("", |buffer| buffer.text());
        let saved = self
            .workspace
            .read(cx)
            .revision
            .as_ref()
            .map_or("", |viewing| viewing.content.as_str());
        revision::changes(&diff_lines(saved, text), cx)
    }

    /// Reading mode shows the text the note holds now.
    fn sync_reader(&mut self, cx: &mut Context<Self>) {
        let Some((reader, _)) = &self.reader else {
            return;
        };
        let Some(text) = self.doc.read(cx).buffer().map(|b| b.text().to_owned()) else {
            return;
        };
        let path = self.path.clone();
        reader.update(cx, |reader, cx| reader.set_source(&path, &text, cx));
    }

    fn set_editing(&mut self, editing: bool, cx: &mut App) {
        let otake = cx.global_mut::<Otake>();
        if otake.prefs.note_editing == editing {
            return;
        }
        otake.prefs.note_editing = editing;
        otake.prefs.save();
        if !editing {
            let doc = self.doc.clone();
            doc.update(cx, |doc, cx| doc.flush(cx));
        }
        cx.refresh_windows();
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = paths::note_title(&self.path).to_owned();
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(title)
                .submit_on_enter(true)
        });
        state.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        let submitted = cx.subscribe_in(
            &state,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.finish_rename(true, window, cx),
                InputEvent::Blur => this.finish_rename(false, window, cx),
                _ => {}
            },
        );
        self.rename = Some(Rename {
            state,
            _submitted: submitted,
        });
        cx.notify();
    }

    /// Applies the title as typed. With `to_body`, the cursor moves into the
    /// text once the note is renamed.
    fn finish_rename(&mut self, to_body: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let typed = rename.state.read(cx).value().to_string();
        let path = self.path.clone();
        // The move is applied later, under the new path: the body takes focus there.
        let mut focus = path.clone();
        if typed.trim() != paths::note_title(&path) {
            self.workspace.update(cx, |workspace, cx| {
                workspace.rename_path(&path, &typed, window, cx)
            });
            if let Ok(Some(moved)) = renamed_path(&path, true, &typed) {
                focus = moved;
            }
        }
        if to_body && cx.global::<Otake>().prefs.note_editing {
            self.workspace
                .update(cx, |workspace, _| workspace.docs.editor_focus = Some(focus));
        }
        cx.notify();
    }

    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        self.rename = None;
        cx.notify();
    }

    fn reader_event(&mut self, event: &ReaderEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            ReaderEvent::Open(path) => {
                let path = path.clone();
                self.workspace
                    .update(cx, |workspace, cx| workspace.open_path(&path, cx));
            }
            ReaderEvent::Create(name) => {
                let name = name.clone();
                self.workspace
                    .update(cx, |workspace, cx| workspace.create_linked_note(&name, cx));
            }
            ReaderEvent::Link(target) => open_link(&self.workspace, target, &self.path, cx),
            // The tags dialog opens on the tag clicked, with its notes.
            ReaderEvent::Tag(tag) => {
                crate::dialogs::tags::open_with(&self.workspace, tag, window, cx)
            }
            ReaderEvent::ToggleTask { line, checked } => {
                let (line, checked) = (*line, *checked);
                let doc = self.doc.clone();
                doc.update(cx, |doc, cx| doc.toggle_task(line, checked, cx));
            }
        }
    }

    /// The header's buttons: editing and reading.
    fn mode_buttons(&self, editing: bool, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette().clone();
        let edit = ui::icon_button("mode-edit", IconName::PenLine, "Editing", px(28.), cx)
            .when(editing, |button| button.bg(palette.bg_active))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_editing(true, cx)));
        let read = ui::icon_button("mode-read", IconName::Eye, "Reading", px(28.), cx)
            .when(!editing, |button| button.bg(palette.bg_active))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_editing(false, cx)));
        div().flex().gap(px(2.)).child(edit).child(read)
    }

    /// Brings the pending line into view in reading mode, once the reader has
    /// painted it: a line it has not placed yet waits for the next frames, up
    /// to a limit.
    fn reveal_canvas(&self, reader: Entity<Reader>) -> AnyElement {
        let reveal = self.reveal.clone();
        let frames = self.reveal_frames.clone();
        let scroll = self.scroll.clone();
        canvas(
            move |_, window, cx| {
                let Some(line) = reveal.get() else {
                    return;
                };
                let top = reader.read(cx).top_of_line(line as usize);
                let viewport = scroll.bounds();
                match top {
                    Some(top) if viewport.size.height > px(0.) => {
                        let local = f32::from(top - viewport.origin.y).max(0.);
                        let max = f32::from(scroll.max_offset().y).max(0.);
                        scroll.set_offset(point(px(0.), px(-local.min(max))));
                        reveal.set(None);
                        frames.set(0);
                        // The page was laid out before this: draw it again where it now is.
                        window.refresh();
                    }
                    _ if frames.get() < REVEAL_FRAMES => {
                        frames.set(frames.get() + 1);
                        window.refresh();
                    }
                    _ => {
                        reveal.set(None);
                        frames.set(0);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}

impl Render for NoteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let editing = cx.global::<Otake>().prefs.note_editing;
        let title = paths::note_title(&self.path).to_owned();
        // A saved note says nothing: only work in flight and work not yet kept are worth a word.
        let header_status = self.doc.read(cx).buffer().and_then(|buffer| {
            if buffer.saving() {
                Some("Saving…")
            } else if buffer.dirty() {
                Some("Unsaved changes")
            } else {
                None
            }
        });
        let mut header = Header::for_path(&self.workspace, &self.path, title.clone());
        if let Some(status) = header_status {
            header = header.status(status);
        }
        if let Some(edited) = &self.edited {
            let who = edited
                .by
                .as_ref()
                .map_or("Outside Otake", |by| by.name.as_str());
            header = header.edited(
                format!("Edited by {who}, {}", relative_time(edited.time, now_ms())),
                format_time(edited.time),
            );
        }
        let header = header.action(self.mode_buttons(editing, cx));

        let doc = self.doc.read(cx);
        let Some(buffer) = doc.buffer() else {
            let message: SharedString = match doc.error() {
                Some(error) => error.clone(),
                None => "Loading…".into(),
            };
            let colour = if doc.error().is_some() {
                palette.danger
            } else {
                palette.text_muted
            };
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(header)
                .child(
                    div()
                        .flex_1()
                        .p(px(24.))
                        .text_center()
                        .text_color(colour)
                        .child(message),
                )
                .into_any_element();
        };
        let (missing, conflict, external) =
            (buffer.missing(), buffer.conflict(), buffer.external());

        // The saved state on screen: its reading view is made when it opens.
        let revision_id = self
            .workspace
            .read(cx)
            .revision
            .as_ref()
            .filter(|viewing| viewing.path == self.path)
            .map(|viewing| viewing.revision.id.clone());
        if revision_id.as_deref() != self.viewer.as_ref().map(|viewer| viewer.id.as_str()) {
            self.viewer = match revision_id {
                Some(id) => {
                    let content = self
                        .workspace
                        .read(cx)
                        .revision
                        .as_ref()
                        .map(|viewing| viewing.content.clone())
                        .unwrap_or_default();
                    Some(self.new_viewer(id, content, window, cx))
                }
                None => None,
            };
        }
        let viewing = self.viewer.is_some();
        let show_changes = self.workspace.read(cx).show_changes;

        // Show what the editor or reader needs, once the note is on screen.
        if editing && self.editor.is_none() {
            let (workspace, doc) = (self.workspace.clone(), self.doc.clone());
            self.editor = Some(cx.new(|cx| NoteEditor::new(workspace, doc, window, cx)));
            self.reader = None;
        }
        if !editing && self.reader.is_none() {
            self.editor = None;
            let (workspace, path) = (self.workspace.clone(), self.path.clone());
            let reader = cx.new(|cx| Reader::new(workspace, path, window, cx));
            let following = cx.subscribe_in(
                &reader,
                window,
                |this: &mut Self, _, event: &ReaderEvent, window, cx| {
                    this.reader_event(event, window, cx);
                },
            );
            self.reader = Some((reader, following));
            self.sync_reader(cx);
        }
        if self.rename.is_none()
            && self.workspace.read(cx).docs.pending_rename.as_deref() == Some(self.path.as_str())
        {
            self.workspace
                .update(cx, |workspace, _| workspace.docs.pending_rename = None);
            self.start_rename(window, cx);
        }
        if let Some(editor) = self.editor.clone() {
            if self.workspace.read(cx).docs.editor_focus.as_deref() == Some(self.path.as_str()) {
                self.workspace
                    .update(cx, |workspace, _| workspace.docs.editor_focus = None);
                editor.update(cx, |editor, cx| editor.focus(window, cx));
            }
            if let Some(line) = self.reveal.take() {
                editor.update(cx, |editor, cx| editor.go_to_line(line, window, cx));
            }
        }

        let body: AnyElement = if viewing && show_changes {
            self.changes_view(cx).into_any_element()
        } else if let Some(viewer) = &self.viewer {
            viewer.reader.clone().into_any_element()
        } else {
            match &self.editor {
                Some(editor) => {
                    let editor = editor.clone();
                    let height = editor.read(cx).content_height(cx);
                    if (height - self.content_height).abs() > 0.5 {
                        self.content_height = height;
                        cx.notify();
                    }
                    editor.into_any_element()
                }
                None => match &self.reader {
                    Some((reader, _)) => reader.clone().into_any_element(),
                    None => div().into_any_element(),
                },
            }
        };
        let reveal = match &self.reader {
            Some((reader, _)) if self.editor.is_none() && !viewing => {
                Some(self.reveal_canvas(reader.clone()))
            }
            _ => None,
        };
        let bar = match self.workspace.read(cx).revision.as_ref() {
            Some(viewing) if viewing.path == self.path => Some(revision::bar(
                viewing,
                show_changes,
                self.restoring,
                &cx.entity().downgrade(),
                cx,
            )),
            _ => None,
        };

        let narrow = self.narrow.get();
        let page_pad = if narrow {
            theme::PAGE_PAD_NARROW
        } else {
            theme::PAGE_PAD
        };
        let viewport = window.viewport_size();
        let title_row = self.title_row(&title, viewing, &palette, cx);
        // With one tab, the header shows the title: the page does not repeat it.
        let single_tab = self.workspace.read(cx).tabs.len() == 1;

        let banner = if missing {
            Some((
                palette.danger,
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .child("This note was deleted on disk. Your edits cannot be saved."),
                Vec::new(),
            ))
        } else if conflict {
            Some((
                palette.warn,
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .child("This note changed on disk, so your version was not saved."),
                vec![
                    banner_button(
                        "banner-reload",
                        "Reload from disk",
                        false,
                        cx,
                        |this, cx| {
                            let doc = this.doc.clone();
                            doc.update(cx, |doc, cx| doc.reload(cx));
                        },
                    ),
                    banner_button(
                        "banner-overwrite",
                        "Overwrite with my version",
                        true,
                        cx,
                        |this, cx| {
                            let doc = this.doc.clone();
                            doc.update(cx, |doc, cx| doc.overwrite(cx));
                        },
                    ),
                ],
            ))
        } else if external {
            Some((
                palette.warn,
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .child("This note changed on disk while you have unsaved edits."),
                vec![
                    banner_button(
                        "banner-reload",
                        "Reload from disk",
                        false,
                        cx,
                        |this, cx| {
                            let doc = this.doc.clone();
                            doc.update(cx, |doc, cx| doc.reload(cx));
                        },
                    ),
                    banner_button("banner-keep", "Keep my version", false, cx, |this, cx| {
                        let doc = this.doc.clone();
                        doc.update(cx, |doc, cx| doc.keep_mine(cx));
                    }),
                ],
            ))
        } else {
            None
        };

        let mut banner_row = None;
        if let Some((colour, text, buttons)) = banner {
            banner_row = Some(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(8.))
                    .flex_none()
                    .border_b_1()
                    .border_color(colour)
                    .bg(palette.bg_sidebar)
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.text)
                    .child(text)
                    .children(buttons)
                    .into_any_element(),
            );
        }

        let page_height = f32::from(viewport.height);
        // The page keeps its own scroll handle: a reveal scrolls with it.
        let page = div()
            .id("note-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .mx_auto()
                    .w_full()
                    .max_w(theme::PAGE_W + theme::PAGE_PAD * 2.)
                    .px(page_pad)
                    .pt(px(80.))
                    .pb(px(page_height * 0.3))
                    .flex()
                    .flex_col()
                    .text_size(theme::TEXT_PAGE)
                    .line_height(gpui_kit::relative(1.5))
                    .when(!single_tab, |page| page.child(title_row))
                    .child(body),
            );

        // The page measures its own width: the narrow layout depends on it.
        let narrow_flag = self.narrow.clone();
        let measure = canvas(
            move |bounds, window, _| {
                let is_narrow = f32::from(bounds.size.width) <= NARROW;
                if narrow_flag.get() != is_narrow {
                    narrow_flag.set(is_narrow);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .when_some(bar, |column, bar| column.child(bar))
            .when_some(banner_row, |column, row| column.child(row))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(measure)
                    .child(div().flex_1().min_h_0().child(page))
                    // After the page: the reader has placed its blocks by then.
                    .when_some(reveal, |column, reveal| column.child(reveal))
                    .vertical_scrollbar(&self.scroll),
            )
            .into_any_element()
    }
}

impl NoteView {
    /// The title: a button that turns into a field when it is clicked.
    fn title_row(
        &self,
        title: &str,
        viewing: bool,
        palette: &crate::theme::Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = div()
            .text_size(theme::TEXT_TITLE)
            .font_weight(FontWeight::BOLD)
            .line_height(gpui_kit::relative(1.2))
            .mb(px(16.));
        // A saved state has a name that is not changed here.
        if viewing {
            return row.child(title.to_owned()).into_any_element();
        }
        if let Some(rename) = &self.rename {
            return row
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        this.cancel_rename(cx);
                    }
                }))
                .child(
                    gpui_kit::component::input::Input::new(&rename.state)
                        .with_size(Size::XSmall)
                        .appearance(false)
                        .bordered(false)
                        .text_size(theme::TEXT_TITLE)
                        .font_weight(FontWeight::BOLD)
                        .line_height(gpui_kit::relative(1.2))
                        .ml(px(-4.)),
                )
                .into_any_element();
        }
        let hover = palette.bg_hover;
        row.child(
            div()
                .id("note-title")
                .mx(px(-6.))
                .px(px(6.))
                .rounded(theme::RADIUS)
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("Rename").build(window, cx)
                })
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.start_rename(window, cx);
                }))
                .child(title.to_owned()),
        )
        .into_any_element()
    }
}

/// A button on a banner: 32 px, a hairline border, danger in red.
fn banner_button(
    id: &'static str,
    label: &'static str,
    danger: bool,
    cx: &mut Context<NoteView>,
    action: impl Fn(&mut NoteView, &mut Context<NoteView>) + 'static,
) -> Stateful<Div> {
    let palette = cx.palette().clone();
    let (hover, pressed) = (palette.bg_hover, palette.bg_active);
    let (text, border) = if danger {
        (palette.danger, palette.danger.opacity(0.5))
    } else {
        (palette.text, palette.border_strong)
    };
    div()
        .id(id)
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(border)
        .text_color(text)
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| action(this, cx)))
        .child(label)
}

/// Shows or hides the editor: the mode is kept in the preferences, so every
/// note opens in the same mode, as the web UI does.
pub fn toggle_mode(cx: &mut App) {
    let editing = cx.global::<Otake>().prefs.note_editing;
    cx.global_mut::<Otake>().prefs.note_editing = !editing;
    cx.global::<Otake>().prefs.save();
    cx.refresh_windows();
}

/// Opens the note or file a wikilink points to, creates the note when nothing
/// matches, and brings the heading it names into view. A bare `[[#Heading]]`
/// stays in `from`.
pub fn open_link(workspace: &Entity<Workspace>, target: &str, from: &str, cx: &mut App) {
    let (base, heading) = split_link(target);
    let (api, id) = {
        let workspace = workspace.read(cx);
        (workspace.api().clone(), workspace.id().to_owned())
    };
    let workspace = workspace.clone();
    let from = from.to_owned();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut path = from.clone();
        if !base.is_empty() {
            let resolved = api.resolve(&id, &from, std::slice::from_ref(&base)).await;
            let hit = match resolved {
                Ok(resolution) => resolution.resolved.get(&base).cloned().flatten(),
                Err(error) => return report(cx, &error),
            };
            match hit {
                Some(hit) => {
                    path = hit.path;
                    let target = path.clone();
                    workspace.update(cx, |workspace, cx| workspace.open_path(&target, cx));
                }
                None => {
                    workspace.update(cx, |workspace, cx| workspace.create_linked_note(&base, cx));
                    return;
                }
            }
        }
        if heading.is_empty() {
            return;
        }
        match api.meta(&id, &path).await {
            Ok(meta) => {
                let wanted = heading_key(&heading);
                match meta
                    .headings
                    .iter()
                    .find(|h| heading_key(&h.text) == wanted)
                {
                    Some(found) => {
                        let line = found.line.saturating_sub(1);
                        workspace
                            .update(cx, |workspace, cx| workspace.reveal_line(&path, line, cx));
                    }
                    None => toast(
                        cx,
                        ToastKind::Info,
                        format!("No heading “{heading}” in this note."),
                    ),
                }
            }
            Err(error) => report(cx, &error),
        }
    })
    .detach();
}

/// `Note#Heading` gives `Note` and `Heading`.
fn split_link(target: &str) -> (String, String) {
    match target.split_once('#') {
        Some((base, heading)) => (base.trim().to_owned(), heading.trim().to_owned()),
        None => (target.trim().to_owned(), String::new()),
    }
}

/// Headings match case-insensitively and ignore extra spacing.
fn heading_key(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn report(cx: &mut AsyncApp, error: &ApiError) {
    toast(cx, ToastKind::Error, error.message.clone());
}

/// Shows a toast in the window that is active, if any.
fn toast(cx: &mut AsyncApp, kind: ToastKind, message: String) {
    cx.update(|cx| {
        let Some(handle) = cx.active_window() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            ui::show_toast(window, cx, kind, message)
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_splits_into_its_note_and_its_heading() {
        assert_eq!(
            split_link("Plan#Next steps"),
            ("Plan".into(), "Next steps".into())
        );
        assert_eq!(split_link("#Goals"), (String::new(), "Goals".into()));
        assert_eq!(split_link(" Plan "), ("Plan".into(), String::new()));
    }

    #[test]
    fn headings_match_whatever_their_case_and_spacing() {
        assert_eq!(heading_key("  Next   Steps "), "next steps");
    }
}
