//! A note as it reads: the rendered Markdown of one note, drawn the way
//! `web/src/styles/markdown.css` draws it. The host lays out the title, the
//! scroll and the page; this view is the body. The parsing is in
//! `crate::markdown`; this module fetches what the note points at and lays it out.

mod blocks;
mod diagram;
mod embed;
mod inline;
mod passage;
mod properties;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use crate::actions::SelectAll;
use gpui_kit::base::{TextSelection, TextSelectionHandle};
use gpui_kit::prelude::*;
use gpui_kit::{
    canvas, div, App, AsyncApp, Context, Entity, EventEmitter, FocusHandle, Image, ImageFormat,
    MouseButton, MouseDownEvent, Pixels, SharedString, Subscription, WeakEntity, Window,
};

use crate::api::{Api, Call, Kind, Resolved};
use crate::markdown::{self, Block, Inline, Link, Note};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::workspace::Workspace;
use blocks::{stack, Flow};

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
    /// The top of each top-level block, by its index in the note. Positions
    /// are as if the page were not scrolled, so that the host can scroll to them.
    blocks: HashMap<usize, Pixels>,
    /// The width of the body, in px: diagrams fit it. Kept across paints.
    width: f32,
}

/// What the reader tells its host.
#[derive(Clone, Debug, PartialEq)]
pub enum ReaderEvent {
    /// A link to a file of the workspace was followed: its path.
    Open(String),
    /// A link to a note that does not exist yet was followed: the name it
    /// was written with.
    Create(String),
    /// A link to a heading of a note (`Note#Heading` or `#Heading`), as it is
    /// written. The host finds the note and the heading.
    Link(String),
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
    media: HashMap<String, embed::Media>,
    /// Keeps the players of the media in view redrawn while they play.
    watching: Vec<Subscription>,
    layout: Rc<RefCell<Layout>>,
    /// Counts the notes shown, so that a resolve answer for an older note is dropped.
    generation: u64,
    /// Every run of text on the page as the last render drew it: Select All reaches them.
    selectable: Rc<RefCell<Vec<TextSelectionHandle>>>,
    /// The reader as a weak handle, for the clicks of its runs.
    this: WeakEntity<Reader>,
    /// Holds the keyboard while the page is clicked, so that Select All reaches it.
    focus: FocusHandle,
}

impl EventEmitter<ReaderEvent> for Reader {}

/// What one paint needs: the palette,
/// the link targets in scope (the note's, or an embedded note's), the width of
/// the page and the window's height, and the counters that keep element ids
/// and reading order unique.
pub(super) struct Pass {
    palette: Palette,
    resolved: Rc<Resolutions>,
    /// 0 for the note itself, 1 for a note embedded in it.
    depth: u8,
    /// Inside a task that is done: its text is struck through and muted.
    done: bool,
    /// The width of the page's body, in px, from the last paint (0 before the first).
    width: f32,
    /// The height of the window, in px.
    view_height: f32,
    order: u64,
    ids: u64,
    /// How many lists the pass is inside: a nested list has another marker.
    list_depth: u8,
    /// The reader, and the runs of the page, for clicks and for Select All.
    reader: WeakEntity<Reader>,
    selectable: Rc<RefCell<Vec<TextSelectionHandle>>>,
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
            media: HashMap::new(),
            watching: Vec::new(),
            layout: Rc::new(RefCell::new(Layout::default())),
            generation: 0,
            selectable: Rc::default(),
            this: cx.weak_entity(),
            focus: cx.focus_handle(),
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

    /// The top of the block that holds source line `line` (from 0), as the
    /// page places it when it is not scrolled. None when that block has not
    /// been painted yet, or the line is in the front matter.
    pub fn top_of_line(&self, line: usize) -> Option<Pixels> {
        let index = markdown::block_at_line(&self.note.starts, line)?;
        self.layout.borrow().blocks.get(&index).copied()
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
    /// notes, media and diagrams. Each one is asked for once.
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
        let mut media = Vec::new();
        let mut remote = Vec::new();
        markdown::each_inline(blocks, &mut |inline| match inline {
            Inline::Embed { target, .. } => {
                if let Some(Some(hit)) = resolved.get(target) {
                    match hit.kind {
                        Kind::Image => images.push(hit.path.clone()),
                        Kind::Note if depth == 0 => notes.push(hit.path.clone()),
                        Kind::Audio | Kind::Video | Kind::Pdf => {
                            media.push((hit.path.clone(), hit.kind))
                        }
                        _ => {}
                    }
                }
            }
            Inline::RemoteImage { src, .. } => remote.push(src.clone()),
            _ => {}
        });
        let diagrams: Vec<String> = {
            let mut found = Vec::new();
            markdown::each_diagram(blocks, &mut |source| found.push(source.to_owned()));
            found
        };
        for path in images {
            self.request_image(&path, cx);
        }
        for src in remote {
            self.request_remote(&src, cx);
        }
        for path in notes {
            self.request_note(&path, cx);
        }
        for (path, kind) in media {
            self.request_media(&path, kind, cx);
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
        self.load_picture(path.to_owned(), Some(format), call, cx);
    }

    /// A picture on the web, from its address: only http and https are read.
    fn request_remote(&mut self, url: &str, cx: &mut Context<Self>) {
        if self.images.contains_key(url) {
            return;
        }
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            self.images.insert(
                url.to_owned(),
                Slot::Failed("Only web addresses can be shown.".into()),
            );
            return;
        }
        self.images.insert(url.to_owned(), Slot::Loading);
        let call = self.api(cx).fetch_url(url);
        self.load_picture(url.to_owned(), image_format(url), call, cx);
    }

    /// Stores the picture a call brings. The bytes say what they are; the
    /// address only decides when they say nothing.
    fn load_picture(
        &mut self,
        key: String,
        format: Option<ImageFormat>,
        call: Call<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                let slot = match answer {
                    Ok(bytes) => match sniff(&bytes).or(format) {
                        Some(format) => Slot::Ready(Arc::new(Image::from_bytes(format, bytes))),
                        None => Slot::Failed("This picture type is not supported.".into()),
                    },
                    Err(error) => Slot::Failed(error.message),
                };
                this.images.insert(key, slot);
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
            resolved: self.resolved.clone(),
            depth: 0,
            done: false,
            width: self.layout.borrow().width,
            view_height: 0.,
            order: 0,
            ids: 0,
            reader: self.this.clone(),
            selectable: self.selectable.clone(),
            list_depth: 0,
        }
    }

    /// Selects the whole text of the page, as Select All does in a text: the window's
    /// selection is cleared, then every run of the page is selected.
    fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        TextSelection::clear(window, cx);
        for handle in self.selectable.borrow().iter() {
            handle.set_local_selection(true, cx);
        }
        window.refresh();
    }

    /// Follows a link of the text: a note opens (or is created), a heading
    /// goes to the host, a web address goes to the browser, a tag is passed on.
    fn follow(&mut self, link: &Link, resolved: &Resolutions, cx: &mut Context<Self>) {
        match link {
            Link::Note(target) => {
                if target.contains('#') {
                    cx.emit(ReaderEvent::Link(target.clone()));
                    return;
                }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.request_assets(cx);
        self.selectable.borrow_mut().clear();
        self.layout.borrow_mut().blocks.clear();
        let mut pass = self.pass(cx);
        pass.view_height = f32::from(window.viewport_size().height);
        let palette = pass.palette.clone();
        let note = self.note.clone();
        let layout = self.layout.clone();
        let measure = self.layout.clone();
        let mut page = div()
            .relative()
            .w_full()
            .text_size(theme::TEXT_PAGE)
            .line_height(gpui_kit::relative(1.5))
            .text_color(palette.text)
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| window.focus(&this.focus, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| this.select_all(window, cx)))
            .child(
                canvas(
                    move |bounds, _, _| {
                        measure.borrow_mut().width = f32::from(bounds.size.width);
                    },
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
        let mut parts = Vec::with_capacity(note.blocks.len());
        for (index, block) in note.blocks.iter().enumerate() {
            if let Some((gap, element)) = self.block(block, &mut pass, cx, Flow::default()) {
                parts.push((gap, track(index, element, layout.clone())));
            }
        }
        page.child(stack(parts, false))
    }
}

/// Records where a top-level block is painted, so that the host can scroll to it.
fn track(
    index: usize,
    element: gpui_kit::AnyElement,
    layout: Rc<RefCell<Layout>>,
) -> gpui_kit::AnyElement {
    div()
        .relative()
        .w_full()
        .child(
            canvas(
                move |bounds, window, _| {
                    let top = bounds.origin.y - window.element_offset().y;
                    layout.borrow_mut().blocks.insert(index, top);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(element)
        .into_any_element()
}

fn image_format(path: &str) -> Option<ImageFormat> {
    let path = path.split(['?', '#']).next().unwrap_or(path);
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

/// The format of a picture by its first bytes, for an address that does not
/// say what it is.
fn sniff(bytes: &[u8]) -> Option<ImageFormat> {
    Some(match bytes {
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [0xFF, 0xD8, 0xFF, ..] => ImageFormat::Jpeg,
        [b'G', b'I', b'F', b'8', ..] => ImageFormat::Gif,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ImageFormat::Webp,
        [b'B', b'M', ..] => ImageFormat::Bmp,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_read_by_its_bytes_before_its_name() {
        assert_eq!(
            sniff(&[0x89, b'P', b'N', b'G', 0, 0]),
            Some(ImageFormat::Png)
        );
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some(ImageFormat::Jpeg));
        assert_eq!(sniff(b"<svg>"), None);
    }

    #[test]
    fn a_picture_address_keeps_its_format_before_the_query() {
        assert_eq!(
            image_format("https://example.com/a.webp?size=2"),
            Some(ImageFormat::Webp)
        );
        assert_eq!(image_format("https://example.com/page"), None);
    }
}
