//! The editing of a note: its Markdown source in a text editor that grows
//! with its text, so that the page scrolls as one, as in the web UI.

mod attachments;
mod markdown;
mod wikilinks;

use std::rc::Rc;
use std::sync::Arc;

use crate::ui;
use gpui_kit::base::input::{DiagnosticColors, InputEditorStyle};
use gpui_kit::component::input::highlight_contains;
use gpui_kit::component::input::{
    Editor, EditorState, GutterStyle, HighlightStyleResolver, InputEvent, InputHighlighter,
    InputHighlighterFactory, InputHit, InputHitArea, Position, Redo,
};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::Size;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, App, ClipboardEntry, ClipboardItem, Context, Entity, ExternalPaths, HighlightStyle,
    ImageFormat, KeyDownEvent, MouseButton, MouseDownEvent, Subscription, WeakEntity, Window,
};

use crate::docs::Doc;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::views::note;
use crate::workspace::Workspace;

use markdown::{Look, MarkdownHighlighter};
use wikilinks::LinkCompletion;

/// The editor is never shorter than this share of the window.
const MIN_HEIGHT: f32 = 0.6;

/// Resolves no style names: the look of the source is computed by the highlighter.
struct NoStyles;

impl HighlightStyleResolver for NoStyles {
    fn style(&self, _: &str) -> Option<HighlightStyle> {
        None
    }
}

pub struct NoteEditor {
    workspace: Entity<Workspace>,
    doc: Entity<Doc>,
    state: Entity<EditorState>,
    /// The buffer version the editor shows.
    shown: u64,
    /// Whether the colours were set for a dark scheme.
    dark: bool,
    _subscriptions: [Subscription; 2],
}

impl NoteEditor {
    /// An editor for a note whose text is loaded.
    pub fn new(
        workspace: Entity<Workspace>,
        doc: Entity<Doc>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> NoteEditor {
        let (text, shown) = doc
            .read(cx)
            .buffer()
            .map(|buffer| (buffer.text().to_owned(), buffer.version()))
            .unwrap_or_default();
        let palette = cx.palette().clone();
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(false)
                .folding(false)
                .soft_wrap(true)
                // The web editor does not pair brackets: `[[` stays as typed until a name is picked.
                .auto_close(false)
                .placeholder("Start writing…")
                .default_value(text)
        });
        state.update(cx, |state, cx| {
            restyle(state, &palette, cx);
            state.lsp_mut().completion_provider = Some(Rc::new(LinkCompletion {
                workspace: workspace.clone(),
            }));
            state
                .lsp_mut()
                .set_completion_highlighter(Rc::new(highlight_contains));
        });
        let typed = cx.subscribe_in(
            &state,
            window,
            |this: &mut Self, _, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => this.pushed(cx),
                InputEvent::Blur => {
                    let doc = this.doc.clone();
                    doc.update(cx, |doc, cx| doc.flush(cx));
                }
                _ => {}
            },
        );
        let replaced = cx.observe_in(&doc, window, |this: &mut Self, _, window, cx| {
            this.sync(window, cx);
        });
        NoteEditor {
            workspace,
            doc,
            state,
            shown,
            dark: palette.dark,
            _subscriptions: [typed, replaced],
        }
    }

    /// The text the editor holds went to the note.
    fn pushed(&mut self, cx: &mut Context<Self>) {
        let text = self.state.read(cx).value().to_string();
        let doc = self.doc.clone();
        doc.update(cx, |doc, cx| doc.edit(text, cx));
    }

    /// The note's text was replaced from outside (a reload, a ticked task):
    /// the editor shows it.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((version, text)) = self
            .doc
            .read(cx)
            .buffer()
            .map(|buffer| (buffer.version(), buffer.text().to_owned()))
        else {
            return;
        };
        if version == self.shown {
            return;
        }
        self.shown = version;
        self.state
            .update(cx, |state, cx| state.set_value(text, window, cx));
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| state.focus(window, cx));
    }

    /// Moves the cursor to a line (from 0) and scrolls it into view.
    pub fn go_to_line(&self, line: u32, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |state, cx| {
            state.set_cursor_position(Position { line, character: 0 }, window, cx);
        });
    }

    /// The height the text needs, as the editor laid it out last.
    pub fn content_height(&self, cx: &App) -> f32 {
        self.state.read(cx).content_height_f64() as f32
    }

    /// A click with Ctrl (or Cmd) on a wikilink opens what it points to.
    fn click(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        if event.button != MouseButton::Left
            || !(event.modifiers.control || event.modifiers.platform)
        {
            return;
        }
        let Some(InputHit {
            area: InputHitArea::Text { offset, .. },
            ..
        }) = self.state.read(cx).hit_test(event.position)
        else {
            return;
        };
        let doc = self.doc.read(cx);
        let (Some(text), from) = (
            doc.buffer().map(|buffer| buffer.text().to_owned()),
            doc.path().to_owned(),
        ) else {
            return;
        };
        if let Some(target) = wikilinks::wikilink_at(&text, offset) {
            note::open_link(&self.workspace, &target, &from, cx);
        }
    }

    /// Files pasted or dropped: stored in the attachments folder, embedded at `at`.
    fn files_arrived(
        &mut self,
        files: Vec<(String, Vec<u8>)>,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (api, workspace) = (
            self.workspace.read(cx).api().clone(),
            self.workspace.read(cx).id().to_owned(),
        );
        let this: WeakEntity<Self> = cx.weak_entity();
        let workspace_entity = self.workspace.clone();
        cx.spawn_in(window, async move |_, cx| {
            let mut names = Vec::new();
            for (name, bytes) in files {
                match api
                    .upload(&workspace, None, &name, bytes, attachments::mime_of(&name))
                    .await
                {
                    Ok(entry) => names.push(entry.name),
                    Err(error) => {
                        let _ = cx.update(|window, cx| {
                            ui::show_toast(window, cx, ui::ToastKind::Error, error.message);
                        });
                    }
                }
            }
            if names.is_empty() {
                return;
            }
            workspace_entity.update(cx, |workspace, cx| workspace.load_tree(cx));
            let _ = this.update_in(cx, |this, window, cx| {
                this.insert_embeds(&names, at, window, cx);
            });
        })
        .detach();
    }

    fn insert_embeds(
        &mut self,
        names: &[String],
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = attachments::embeds(names);
        self.state.update(cx, |state, cx| {
            state.set_selected_range(at..at, cx);
            state.insert(text, window, cx);
        });
    }

    /// Reads the files at `paths` on the background thread and hands them over.
    fn upload_paths(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let this: WeakEntity<Self> = cx.weak_entity();
        cx.spawn_in(window, async move |_, cx| {
            let mut files = Vec::new();
            for path in paths {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let bytes = cx
                    .background_executor()
                    .spawn(async move { std::fs::read(&path) })
                    .await;
                if let Ok(bytes) = bytes {
                    files.push((name, bytes));
                }
            }
            if files.is_empty() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.files_arrived(files, at, window, cx)
            });
        })
        .detach();
    }

    /// Pasted files and pasted images become attachments. Text pastes as usual,
    /// so this answers `false` for it.
    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let at = self.state.read(cx).cursor();
        let mut paths = Vec::new();
        let mut images = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(list) => paths.extend(list.paths().iter().cloned()),
                ClipboardEntry::Image(image) => {
                    let name = match image.format {
                        ImageFormat::Png => "image.png",
                        ImageFormat::Jpeg => "image.jpg",
                        ImageFormat::Gif => "image.gif",
                        ImageFormat::Webp => "image.webp",
                        _ => continue,
                    };
                    images.push((name.to_owned(), image.bytes().to_vec()));
                }
                ClipboardEntry::String(_) => {}
            }
        }
        let handled = !paths.is_empty() || !images.is_empty();
        if !images.is_empty() {
            self.files_arrived(images, at, window, cx);
        }
        if !paths.is_empty() {
            self.upload_paths(paths, at, window, cx);
        }
        handled
    }

    fn drop_files(&mut self, dropped: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let at = self
            .state
            .read(cx)
            .hit_test(window.mouse_position())
            .and_then(|hit| match hit.area {
                InputHitArea::Text { offset, .. } => Some(offset),
                _ => None,
            })
            .unwrap_or_else(|| self.state.read(cx).cursor());
        let paths = dropped.paths().to_vec();
        self.upload_paths(paths, at, window, cx);
    }
}

/// The colours of the editing surface, from the palette, and the source look.
fn restyle(state: &mut EditorState, palette: &Palette, cx: &mut Context<EditorState>) {
    state.set_editor_style(editor_style(palette));
    let look = Look::of(palette);
    let factory: InputHighlighterFactory =
        Rc::new(move |_: &str| -> Option<Box<dyn InputHighlighter>> {
            Some(Box::new(MarkdownHighlighter::new(look)))
        });
    state.set_highlighter_factory(factory, cx);
}

fn editor_style(palette: &Palette) -> InputEditorStyle {
    InputEditorStyle {
        foreground: palette.text,
        muted_foreground: palette.text_faint,
        background: palette.bg,
        border: palette.border,
        selection: palette.selection,
        caret: palette.text,
        diagnostics: DiagnosticColors::default(),
        highlight_styles: Arc::new(NoStyles),
        editor_invisible: None,
        editor_active_line: None,
        editor_gutter_background: None,
        fold_icon_renderer: None,
    }
}

impl Render for NoteEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        if palette.dark != self.dark {
            self.dark = palette.dark;
            self.state
                .update(cx, |state, cx| restyle(state, &palette, cx));
        }
        let min = f32::from(window.viewport_size().height) * MIN_HEIGHT;
        let content = self.content_height(cx);
        let height = min.max(content);
        let paste_target = cx.weak_entity();
        let paste = move |item: &ClipboardItem, window: &mut Window, cx: &mut App| {
            paste_target
                .update(cx, |this, cx| this.paste(item, window, cx))
                .unwrap_or(false)
        };

        div()
            .w_full()
            .text_color(palette.text)
            .cursor_text()
            // The kit binds redo to Ctrl+Y only; the web editor also takes Ctrl+Shift+Z.
            .on_key_down(|event: &KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                if keys.modifiers.control && keys.modifiers.shift && keys.key == "z" {
                    window.dispatch_action(Box::new(Redo), cx);
                    cx.stop_propagation();
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| this.click(event, cx)),
            )
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, window, cx| {
                this.drop_files(dropped, window, cx);
            }))
            .child(
                Editor::new(&self.state)
                    .h(px(height))
                    .appearance(false)
                    .bordered(false)
                    // The note's own type: the code editor's defaults are mono, with a gutter.
                    .font_family(theme::FONT_UI)
                    .text_size(theme::TEXT_PAGE)
                    .line_height(gpui_kit::relative(1.5))
                    // The kit's padding follows the size: xsmall is 4 px, which the negative margin takes back.
                    .with_size(Size::XSmall)
                    .ml(px(-4.))
                    .gutter_style(GutterStyle::default().with_gap(px(0.)))
                    .on_paste(paste),
            )
    }
}
