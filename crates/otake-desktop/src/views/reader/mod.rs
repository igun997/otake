//! A note as it reads: the rendered Markdown of one note, drawn the way
//! `web/src/styles/markdown.css` draws it. The host lays out the title, the
//! scroll and the page; this view is the body. The parsing is in
//! `crate::markdown`; this module fetches what the note points at and lays it out.

mod blocks;
mod diagram;
mod embed;
mod inline;
mod properties;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TextSelectionHandle;
use gpui_kit::prelude::*;
use gpui_kit::{
    canvas, div, App, AsyncApp, Context, Entity, EventEmitter, Image, ImageFormat, Pixels,
    SharedString, WeakEntity, Window,
};

use crate::api::{Api, Resolved};
use crate::markdown::{self, Block, Inline, Link, Note};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::workspace::Workspace;
use blocks::Flow;

/// What the workspace says each link target is, as the resolve call answers.
type Resolutions = BTreeMap<String, Option<Resolved>>;

/// What the reader does with a request for something it fetches.
#[derive(Clone)]
enum Slot<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// A note embedded in another: its body and the targets its links name.
struct Loaded {
    note: Note,
    resolved: Rc<Resolutions>,
}

/// Where the blocks of the note sit on the page, from the last paint.
#[derive(Default)]
struct Layout {
    origin: Option<Pixels>,
    headings: HashMap<usize, Pixels>,
}

impl Layout {
    fn clear(&mut self) {
        self.origin = None;
        self.headings.clear();
    }
}

/// What the reader tells its host.
#[derive(Clone, Debug, PartialEq)]
pub enum ReaderEvent {
    /// A link to a file of the workspace was followed: its path.
    Open(String),
    /// A link to a note that does not exist yet was followed: the name it
    /// was written with.
    Create(String),
    /// A `#tag` was clicked: its name, without the `#`.
    Tag(String),
    /// A task box was clicked: the line of the source it is on (from 0)
    /// and what it should become. The web's reading view disables task
    /// boxes, so this reader never sends it; the editor's seam keeps it.
    #[allow(dead_code)]
    ToggleTask { line: usize, checked: bool },
}

pub struct Reader {
    workspace: Entity<Workspace>,
    path: String,
    source: String,
    note: Rc<Note>,
    resolved: Rc<Resolutions>,
    error: Option<SharedString>,
    images: HashMap<String, Slot<Arc<Image>>>,
    notes: HashMap<String, Slot<Rc<Loaded>>>,
    diagrams: HashMap<u64, Slot<diagram::Diagram>>,
    selection: TextSelectionHandle,
    layout: Rc<RefCell<Layout>>,
    /// Counts the notes shown, so that a resolve answer for an older note is dropped.
    generation: u64,
}

impl EventEmitter<ReaderEvent> for Reader {}

/// What one paint needs: the palette, the selection document the text joins,
/// the link targets in scope (the note's, or an embedded note's), and the
/// counters that keep element ids and reading order unique.
pub(super) struct Pass {
    palette: Palette,
    selection: TextSelectionHandle,
    resolved: Rc<Resolutions>,
    /// 0 for the note itself, 1 for a note embedded in it.
    depth: u8,
    /// Inside a task that is done: its text is struck through and muted.
    done: bool,
    order: u64,
    ids: u64,
}

impl Pass {
    fn next_id(&mut self) -> gpui_kit::ElementId {
        self.ids += 1;
        gpui_kit::ElementId::Integer(self.ids)
    }

    fn next_order(&mut self) -> u64 {
        self.order += 1;
        self.order
    }
}

impl Reader {
    pub fn new(
        workspace: Entity<Workspace>,
        path: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reader {
        Reader {
            workspace,
            path,
            source: String::new(),
            note: Rc::new(Note::default()),
            resolved: Rc::new(BTreeMap::new()),
            error: None,
            images: HashMap::new(),
            notes: HashMap::new(),
            diagrams: HashMap::new(),
            selection: TextSelectionHandle::new(String::new(), cx),
            layout: Rc::new(RefCell::new(Layout::default())),
            generation: 0,
        }
    }

    /// Show `markdown`, the whole text of the note at `path` (front matter
    /// included).
    pub fn set_source(&mut self, path: &str, markdown: &str, cx: &mut Context<Self>) {
        if self.path == path && self.source == markdown {
            return;
        }
        self.path = path.to_owned();
        self.source = markdown.to_owned();
        let mut note = markdown::parse(markdown);
        note.hide_title(markdown::note_title(path));
        self.note = Rc::new(note);
        self.generation += 1;
        // Embedded notes are read again: they may have changed on disk too.
        self.notes.clear();
        self.resolve(cx);
        cx.notify();
    }

    /// The top of the `index`-th heading (from 0, in the order of the note's
    /// headings) relative to the top of this view, from the last paint. None
    /// when the heading is not shown (the title) or the view was not painted.
    #[allow(dead_code)] // The note host scrolls to outline headings with it.
    pub fn heading_top(&self, index: usize) -> Option<Pixels> {
        let layout = self.layout.borrow();
        let top = *layout.headings.get(&index)?;
        Some(top - layout.origin?)
    }

    /// Asks the workspace what every link of the note points at.
    fn resolve(&mut self, cx: &mut Context<Self>) {
        let targets = self.note.link_targets();
        if targets.is_empty() {
            self.resolved = Rc::new(BTreeMap::new());
            return;
        }
        let generation = self.generation;
        let workspace = self.workspace.read(cx);
        let call = workspace
            .api()
            .resolve(workspace.id(), &self.path, &targets);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match answer {
                    Ok(resolution) => {
                        this.resolved = Rc::new(resolution.resolved);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn api(&self, cx: &App) -> Api {
        let workspace = self.workspace.read(cx);
        workspace.api().clone()
    }

    /// Starts the fetches that the blocks on screen need: pictures, embedded
    /// notes and diagrams. Each one is asked for once.
    fn request_assets(&mut self, cx: &mut Context<Self>) {
        let note = self.note.clone();
        let resolved = self.resolved.clone();
        self.request_blocks(&note.blocks, &resolved, 0, cx);
        let loaded: Vec<Rc<Loaded>> = self
            .notes
            .values()
            .filter_map(|slot| match slot {
                Slot::Ready(loaded) => Some(loaded.clone()),
                _ => None,
            })
            .collect();
        for loaded in loaded {
            self.request_blocks(&loaded.note.blocks, &loaded.resolved, 1, cx);
        }
    }

    fn request_blocks(
        &mut self,
        blocks: &[Block],
        resolved: &Resolutions,
        depth: u8,
        cx: &mut Context<Self>,
    ) {
        let mut images = Vec::new();
        let mut notes = Vec::new();
        markdown::each_inline(blocks, &mut |inline| {
            if let Inline::Embed { target, .. } = inline {
                if let Some(Some(hit)) = resolved.get(target) {
                    match hit.kind {
                        crate::api::Kind::Image => images.push(hit.path.clone()),
                        crate::api::Kind::Note if depth == 0 => notes.push(hit.path.clone()),
                        _ => {}
                    }
                }
            }
        });
        let diagrams: Vec<String> = {
            let mut found = Vec::new();
            markdown::each_diagram(blocks, &mut |source| found.push(source.to_owned()));
            found
        };
        for path in images {
            self.request_image(&path, cx);
        }
        for path in notes {
            self.request_note(&path, cx);
        }
        for source in diagrams {
            self.request_diagram(&source, cx);
        }
    }

    fn request_image(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.images.contains_key(path) {
            return;
        }
        let Some(format) = image_format(path) else {
            self.images.insert(
                path.to_owned(),
                Slot::Failed("This picture type is not supported.".into()),
            );
            return;
        };
        self.images.insert(path.to_owned(), Slot::Loading);
        let workspace = self.workspace.read(cx);
        let call = workspace.api().raw(workspace.id(), path);
        let path = path.to_owned();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                let slot = match answer {
                    Ok(bytes) => Slot::Ready(Arc::new(Image::from_bytes(format, bytes))),
                    Err(error) => Slot::Failed(error.message),
                };
                this.images.insert(path, slot);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Reads an embedded note and the targets of its links.
    fn request_note(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.notes.contains_key(path) {
            return;
        }
        self.notes.insert(path.to_owned(), Slot::Loading);
        let api = self.api(cx);
        let workspace = self.workspace.read(cx).id().to_owned();
        let path = path.to_owned();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = match api.note(&workspace, &path).await {
                Ok(note) => {
                    let parsed = markdown::parse(&note.content);
                    let targets = parsed.link_targets();
                    let resolved = if targets.is_empty() {
                        Ok(BTreeMap::new())
                    } else {
                        api.resolve(&workspace, &path, &targets)
                            .await
                            .map(|resolution| resolution.resolved)
                    };
                    resolved.map(|resolved| {
                        Rc::new(Loaded {
                            note: parsed,
                            resolved: Rc::new(resolved),
                        })
                    })
                }
                Err(error) => Err(error),
            };
            this.update(cx, |this, cx| {
                let slot = match answer {
                    Ok(loaded) => Slot::Ready(loaded),
                    Err(error) => Slot::Failed(error.message),
                };
                this.notes.insert(path, slot);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The paint pass for the current palette and link scope.
    fn pass(&self, cx: &App) -> Pass {
        Pass {
            palette: cx.palette().clone(),
            selection: self.selection.clone(),
            resolved: self.resolved.clone(),
            depth: 0,
            done: false,
            order: 0,
            ids: 0,
        }
    }

    /// Follows a link of the text: a note opens (or is created), a web address
    /// goes to the browser, a tag is passed to the host.
    fn follow(&mut self, link: &Link, resolved: &Resolutions, cx: &mut Context<Self>) {
        match link {
            Link::Note(target) => {
                let base = markdown::link_base(target);
                if base.is_empty() {
                    return;
                }
                match resolved.get(base).cloned().flatten() {
                    Some(hit) => cx.emit(ReaderEvent::Open(hit.path)),
                    None => cx.emit(ReaderEvent::Create(base.to_owned())),
                }
            }
            Link::Web(url) => cx.open_url(url),
            Link::Inert => {}
        }
    }
}

impl Render for Reader {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.request_assets(cx);
        self.layout.borrow_mut().clear();
        let mut pass = self.pass(cx);
        let palette = pass.palette.clone();
        let note = self.note.clone();
        let layout = self.layout.clone();
        let mut page = div()
            .relative()
            .w_full()
            .text_size(theme::TEXT_PAGE)
            .line_height(gpui_kit::relative(1.5))
            .text_color(palette.text)
            .child(
                canvas(
                    move |bounds, _, _| layout.borrow_mut().origin = Some(bounds.origin.y),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        if let Some(error) = &self.error {
            page = page.child(div().text_color(palette.danger).child(error.clone()));
        }
        if let Some(properties) = &note.properties {
            page = page.child(self.properties(properties, &mut pass, cx));
        }
        page.child(self.blocks(&note.blocks, &mut pass, cx, Flow::default()))
    }
}

fn image_format(path: &str) -> Option<ImageFormat> {
    let extension = path.rsplit('.').next()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        "svg" => ImageFormat::Svg,
        "bmp" => ImageFormat::Bmp,
        "tif" | "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        _ => return None,
    })
}
