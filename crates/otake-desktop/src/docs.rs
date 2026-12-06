//! The open notes: their text on disk and in the editor, saved as the user
//! types. [`Buffer`] is one note's state without the UI and is tested on its
//! own; [`Doc`] runs it against the API; [`Docs`] keeps the notes of a
//! workspace open for as long as a tab shows them.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt as _;
use gpui_kit::AppContext as _;
use gpui_kit::{
    App, AsyncApp, AsyncWindowContext, Context, Entity, EventEmitter, SharedString, Subscription,
    Task, WeakEntity, Window,
};

use crate::api::{Api, ApiError, ApiResult, Call, Kind, Note, SavedNote};
use crate::app::Otake;
use crate::paths;
use crate::workspace::{Target, Workspace};

/// A save waits this long after the last keystroke.
pub const AUTOSAVE: Duration = Duration::from_millis(800);

/// Why the server refused a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The file changed on disk since it was read: 409.
    Conflict,
    /// The file is gone: 404.
    Missing,
    Other,
}

/// What a change on disk means for a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskChange {
    /// An echo of our own save, or a note already gone or being saved.
    Ignore,
    /// Clean buffer: read the file again and show it.
    Reload,
    /// Unsaved edits: keep them and ask what to do.
    Mark,
}

/// One note's text: what is on disk and what is in the editor. No I/O here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Buffer {
    /// The text last confirmed on disk.
    saved: String,
    /// The text in the editor.
    text: String,
    /// The mtime of the file as last seen: the base of the next save.
    mtime: i64,
    /// Bumped whenever the text is replaced from outside the editor, so the
    /// editor knows to show it again.
    version: u64,
    saving: bool,
    conflict: bool,
    /// A change on disk arrived while there were unsaved edits: its mtime.
    external: Option<i64>,
    missing: bool,
}

impl Buffer {
    pub fn new(content: String, mtime: i64) -> Buffer {
        Buffer {
            saved: content.clone(),
            text: content,
            mtime,
            ..Buffer::default()
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn dirty(&self) -> bool {
        self.text != self.saved
    }

    pub fn saving(&self) -> bool {
        self.saving
    }

    pub fn conflict(&self) -> bool {
        self.conflict
    }

    pub fn external(&self) -> bool {
        self.external.is_some()
    }

    pub fn missing(&self) -> bool {
        self.missing
    }

    /// The editor changed the text. Returns whether it differs from before.
    pub fn edit(&mut self, text: String) -> bool {
        if text == self.text {
            return false;
        }
        self.text = text;
        true
    }

    /// The text was replaced from outside the editor.
    pub fn replace(&mut self, text: String) {
        self.text = text;
        self.version += 1;
    }

    /// The write to send, when there is one to send now. A normal save needs
    /// unsaved text and no open conflict or deletion; an overwrite sends the
    /// buffer whatever is on disk. Nothing goes out while a save is running.
    pub fn begin_save(&mut self, overwrite: bool) -> Option<SaveRequest> {
        if self.saving {
            return None;
        }
        if !overwrite && !(self.dirty() && !self.conflict && !self.missing) {
            return None;
        }
        self.saving = true;
        Some(SaveRequest {
            text: self.text.clone(),
            base_mtime: if overwrite { None } else { Some(self.mtime) },
        })
    }

    /// A save went through with the text it was sent with.
    pub fn saved(&mut self, text: &str, mtime: i64) {
        self.saved = text.to_owned();
        self.mtime = mtime;
        self.conflict = false;
        self.external = None;
        self.saving = false;
    }

    pub fn refused(&mut self, refusal: Refusal) {
        self.saving = false;
        match refusal {
            Refusal::Conflict => self.conflict = true,
            Refusal::Missing => self.missing = true,
            Refusal::Other => {}
        }
    }

    /// The file changed on disk; `mtime` is its new modification time.
    pub fn disk_changed(&mut self, mtime: i64) -> DiskChange {
        if mtime == self.mtime || self.missing || self.saving {
            return DiskChange::Ignore;
        }
        if self.dirty() {
            self.external = Some(mtime);
            DiskChange::Mark
        } else {
            DiskChange::Reload
        }
    }

    /// The file was read again after a change while the buffer was clean.
    /// Unsaved edits that arrived meanwhile win.
    pub fn quiet_reloaded(&mut self, content: String, mtime: i64) {
        if self.dirty() {
            return;
        }
        if content != self.saved {
            self.saved = content.clone();
            self.text = content;
            self.version += 1;
        }
        self.mtime = mtime;
        self.external = None;
    }

    /// The file is gone from disk.
    pub fn gone(&mut self) {
        self.missing = true;
    }

    /// "Reload from disk": the file's text replaces the buffer, whatever it was.
    pub fn reloaded(&mut self, content: String, mtime: i64) {
        self.saved = content.clone();
        self.text = content;
        self.mtime = mtime;
        self.version += 1;
        self.conflict = false;
        self.external = None;
        self.missing = false;
    }

    /// "Keep my version": the disk version becomes the base of the next save.
    pub fn keep_mine(&mut self) {
        if let Some(mtime) = self.external.take() {
            self.mtime = mtime;
        }
        self.conflict = false;
    }
}

/// What a save sends: the text and the mtime it must still find on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveRequest {
    pub text: String,
    pub base_mtime: Option<i64>,
}

fn refusal_of(error: &ApiError) -> Refusal {
    match error.status {
        409 => Refusal::Conflict,
        404 => Refusal::Missing,
        _ => Refusal::Other,
    }
}

fn load_message(error: &ApiError) -> String {
    if error.status == 404 {
        "This note no longer exists.".to_owned()
    } else {
        error.message.clone()
    }
}

/// Ticks (`checked`) or clears the task box of the source line `line` (from
/// 0). `None` when that line is not a task item.
pub fn toggle_task(text: &str, line: usize, checked: bool) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut done = false;
    for (index, raw) in text.split_inclusive('\n').enumerate() {
        if index == line {
            out.push_str(&tick_box(raw, checked)?);
            done = true;
        } else {
            out.push_str(raw);
        }
    }
    done.then_some(out)
}

/// The line with its task box set. Every slice below is a suffix of `raw`,
/// so the prefix before the box is `raw` minus what follows it.
fn tick_box(raw: &str, checked: bool) -> Option<String> {
    let indent = raw.len() - raw.trim_start().len();
    let rest = &raw[indent..];
    let after_marker = match rest.strip_prefix(['-', '*', '+']) {
        Some(after) => after,
        None => {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            rest[digits..].strip_prefix(['.', ')'])?
        }
    };
    let spaces = after_marker.len() - after_marker.trim_start_matches([' ', '\t']).len();
    if spaces == 0 {
        return None;
    }
    let boxed = &after_marker[spaces..];
    if !(boxed.starts_with("[ ]") || boxed.starts_with("[x]") || boxed.starts_with("[X]")) {
        return None;
    }
    let before = &raw[..raw.len() - boxed.len()];
    let tail = &boxed[3..];
    Some(format!(
        "{before}[{}]{tail}",
        if checked { 'x' } else { ' ' }
    ))
}

/// A name the user can give a file or folder, or why not.
pub fn invalid_name(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("Name cannot be empty.")
    } else if name == "." || name == ".." {
        Some("That name is reserved.")
    } else if name.contains(['/', '\\']) {
        Some("Names cannot contain / or \\.")
    } else {
        None
    }
}

/// The path a rename gives `path`, `None` when the name stays. A note keeps
/// its `.md` when the user leaves it out.
pub fn renamed_path(path: &str, is_note: bool, typed: &str) -> Result<Option<String>, String> {
    let mut name = typed.trim().to_owned();
    if is_note && !name.is_empty() && !name.to_lowercase().ends_with(".md") {
        name.push_str(".md");
    }
    if let Some(message) = invalid_name(&name) {
        return Err(message.to_owned());
    }
    let to = paths::join(paths::dirname(path), &name);
    Ok((to != path).then_some(to))
}

/// Events of one open note.
pub enum DocEvent {
    /// No tab shows the note any more and its text is on disk: forget it.
    Released,
    /// A save failed for a reason the user should hear about.
    Failed(SharedString),
}

impl EventEmitter<DocEvent> for Doc {}

/// One open note, bound to the API. It starts loading when made.
pub struct Doc {
    path: String,
    api: Api,
    workspace: String,
    /// `None` while the note loads.
    buffer: Option<Buffer>,
    error: Option<SharedString>,
    /// The last save failure reported, so that a failure repeated every
    /// autosave is said once.
    failure: Option<String>,
    release_when_saved: bool,
    timer: Option<Task<()>>,
}

impl Doc {
    pub fn open(api: Api, workspace: String, path: String, cx: &mut Context<Self>) -> Doc {
        let call = api.note(&workspace, &path);
        cx.spawn(async move |this: WeakEntity<Doc>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |doc, cx| doc.loaded(answer, cx)).ok();
        })
        .detach();
        Doc {
            path,
            api,
            workspace,
            buffer: None,
            error: None,
            failure: None,
            release_when_saved: false,
            timer: None,
        }
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn buffer(&self) -> Option<&Buffer> {
        self.buffer.as_ref()
    }

    /// Why the note could not be loaded.
    pub fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    pub fn dirty(&self) -> bool {
        self.buffer.as_ref().is_some_and(Buffer::dirty)
    }

    pub fn saving(&self) -> bool {
        self.buffer.as_ref().is_some_and(Buffer::saving)
    }

    pub fn rename_to(&mut self, path: String) {
        self.path = path;
    }

    fn loaded(&mut self, answer: ApiResult<Note>, cx: &mut Context<Self>) {
        match answer {
            Ok(note) => self.buffer = Some(Buffer::new(note.content, note.mtime)),
            Err(error) => self.error = Some(load_message(&error).into()),
        }
        cx.notify();
    }

    /// The editor changed the text: it is saved shortly after.
    pub fn edit(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffer.as_mut() else {
            return;
        };
        if buffer.edit(text) {
            self.schedule(cx);
            cx.notify();
        }
    }

    /// The text was replaced from outside the editor, such as a task ticked
    /// in the reader: the editor shows it, and it is saved.
    pub fn replace_text(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffer.as_mut() else {
            return;
        };
        buffer.replace(text);
        self.schedule(cx);
        cx.notify();
    }

    pub fn toggle_task(&mut self, line: usize, checked: bool, cx: &mut Context<Self>) {
        let Some(text) = self
            .buffer
            .as_ref()
            .and_then(|buffer| toggle_task(buffer.text(), line, checked))
        else {
            return;
        };
        self.replace_text(text, cx);
    }

    /// Saves now, when there is something to save.
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        self.save(false, cx);
    }

    /// Saves over whatever is on disk ("Overwrite with my version").
    pub fn overwrite(&mut self, cx: &mut Context<Self>) {
        self.save(true, cx);
    }

    /// "Keep my version": the disk version becomes the base of the next save.
    pub fn keep_mine(&mut self, cx: &mut Context<Self>) {
        if let Some(buffer) = self.buffer.as_mut() {
            buffer.keep_mine();
        }
        self.schedule(cx);
        cx.notify();
    }

    /// "Reload from disk": the file's text replaces what is in the editor.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let call = self.api.note(&self.workspace, &self.path);
        cx.spawn(async move |this: WeakEntity<Doc>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |doc, cx| {
                match answer {
                    Ok(note) => {
                        if let Some(buffer) = doc.buffer.as_mut() {
                            buffer.reloaded(note.content, note.mtime);
                        }
                    }
                    Err(error) => doc.fail_read(&error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The server says the file changed.
    pub fn disk_changed(&mut self, mtime: i64, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffer.as_mut() else {
            return;
        };
        match buffer.disk_changed(mtime) {
            DiskChange::Ignore => {}
            DiskChange::Mark => cx.notify(),
            DiskChange::Reload => self.reload_quietly(cx),
        }
    }

    fn reload_quietly(&mut self, cx: &mut Context<Self>) {
        let call = self.api.note(&self.workspace, &self.path);
        cx.spawn(async move |this: WeakEntity<Doc>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |doc, cx| {
                match answer {
                    Ok(note) => {
                        if let Some(buffer) = doc.buffer.as_mut() {
                            buffer.quiet_reloaded(note.content, note.mtime);
                        }
                    }
                    Err(error) => doc.fail_read(&error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A read of the file failed: a note that is gone is marked so.
    fn fail_read(&mut self, error: &ApiError) {
        if error.status == 404 {
            if let Some(buffer) = self.buffer.as_mut() {
                buffer.gone();
            }
        }
    }

    /// The last tab showing the note closed: save what is left, then forget it.
    pub fn release(&mut self, cx: &mut Context<Self>) {
        self.release_when_saved = true;
        self.flush(cx);
        if !self.dirty() && !self.saving() {
            cx.emit(DocEvent::Released);
        }
    }

    /// Starts a write of the buffer to disk. Returns what was sent and the
    /// call that answers it, which the caller hands to [`Self::finish_write`].
    /// `None` when there is nothing to write now.
    pub fn start_write(&mut self, overwrite: bool) -> Option<(String, Call<SavedNote>)> {
        let buffer = self.buffer.as_mut()?;
        let request = buffer.begin_save(overwrite)?;
        let call = self.api.save_note(
            &self.workspace,
            &self.path,
            &request.text,
            request.base_mtime,
        );
        Some((request.text, call))
    }

    /// The answer to a write started with [`Self::start_write`].
    pub fn finish_write(
        &mut self,
        text: String,
        answer: ApiResult<SavedNote>,
        cx: &mut Context<Self>,
    ) {
        match answer {
            Ok(saved) => {
                if let Some(buffer) = self.buffer.as_mut() {
                    buffer.saved(&text, saved.mtime);
                }
                self.failure = None;
            }
            Err(error) => {
                let refusal = refusal_of(&error);
                if let Some(buffer) = self.buffer.as_mut() {
                    buffer.refused(refusal);
                }
                if refusal == Refusal::Other {
                    self.report(error.message, cx);
                }
            }
        }
        let (dirty, blocked) = match self.buffer.as_ref() {
            Some(buffer) => (buffer.dirty(), buffer.conflict() || buffer.missing()),
            None => (false, true),
        };
        // Edits made while the write ran wait for their own save.
        if dirty && !blocked {
            if self.release_when_saved {
                self.flush(cx);
            } else {
                self.schedule(cx);
            }
        }
        if self.release_when_saved && !dirty {
            cx.emit(DocEvent::Released);
        }
        cx.notify();
    }

    fn save(&mut self, overwrite: bool, cx: &mut Context<Self>) {
        let Some((text, call)) = self.start_write(overwrite) else {
            return;
        };
        cx.spawn(async move |this: WeakEntity<Doc>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |doc, cx| doc.finish_write(text, answer, cx))
                .ok();
        })
        .detach();
        cx.notify();
    }

    /// Saves after [`AUTOSAVE`] unless another edit comes first.
    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.timer = Some(
            cx.spawn(async move |this: WeakEntity<Doc>, cx: &mut AsyncApp| {
                cx.background_executor().timer(AUTOSAVE).await;
                this.update(cx, |doc, cx| doc.flush(cx)).ok();
            }),
        );
    }

    fn report(&mut self, message: String, cx: &mut Context<Self>) {
        if self.failure.as_deref() == Some(message.as_str()) {
            return;
        }
        self.failure = Some(message.clone());
        cx.emit(DocEvent::Failed(message.into()));
    }
}

/// An open note as the workspace keeps it.
struct Open {
    doc: Entity<Doc>,
    _watch: [Subscription; 2],
}

/// The notes open in one workspace, and what the editor is asked to do next.
#[derive(Default)]
pub struct Docs {
    open: HashMap<String, Open>,
    /// A note created with its title in rename mode: the title is asked for
    /// when the note shows.
    pub pending_rename: Option<String>,
    /// A note whose text takes the cursor when it shows.
    pub editor_focus: Option<String>,
}

impl Docs {
    /// Whether the note at `path` has text that is not on disk yet.
    pub fn dirty(&self, path: &str, cx: &App) -> bool {
        self.open
            .get(path)
            .is_some_and(|open| open.doc.read(cx).dirty())
    }

    /// The text of the open note at `path`, once its buffer is loaded.
    pub fn text<'a>(&'a self, path: &str, cx: &'a App) -> Option<&'a str> {
        self.open.get(path)?.doc.read(cx).buffer().map(Buffer::text)
    }

    fn open(
        &mut self,
        api: Api,
        workspace: String,
        path: &str,
        cx: &mut Context<Workspace>,
    ) -> Entity<Doc> {
        if let Some(open) = self.open.get(path) {
            return open.doc.clone();
        }
        let doc = cx.new(|cx| Doc::open(api, workspace, path.to_owned(), cx));
        let watch = [
            cx.observe(&doc, |_, _, cx| cx.notify()),
            cx.subscribe(&doc, |_, doc: Entity<Doc>, event: &DocEvent, cx| {
                if let DocEvent::Released = event {
                    let path = doc.read(cx).path().to_owned();
                    let workspace = cx.entity();
                    // Forgotten after the event: the subscription that heard it goes with the entry.
                    cx.defer(move |cx| {
                        workspace.update(cx, |workspace, cx| workspace.docs.forget(&path, cx));
                    });
                }
            }),
        ];
        self.open.insert(
            path.to_owned(),
            Open {
                doc: doc.clone(),
                _watch: watch,
            },
        );
        doc
    }

    /// Forgets a note that was released, unless it got text again meanwhile.
    fn forget(&mut self, path: &str, cx: &mut Context<Workspace>) {
        let Some(open) = self.open.get(path) else {
            return;
        };
        let doc = open.doc.read(cx);
        if !doc.dirty() && !doc.saving() {
            self.open.remove(path);
        }
    }

    fn release(&mut self, path: &str, cx: &mut Context<Workspace>) {
        if let Some(open) = self.open.get(path) {
            let doc = open.doc.clone();
            doc.update(cx, |doc, cx| doc.release(cx));
        }
    }

    /// The open notes at `path` or below it.
    fn under(&self, path: &str) -> Vec<Entity<Doc>> {
        self.open
            .iter()
            .filter(|(open, _)| paths::is_within(open, path))
            .map(|(_, open)| open.doc.clone())
            .collect()
    }

    /// A file or folder moved: the notes below `from` follow it.
    fn moved(&mut self, from: &str, to: &str, cx: &mut Context<Workspace>) {
        let keys: Vec<String> = self
            .open
            .keys()
            .filter(|path| paths::is_within(path, from))
            .cloned()
            .collect();
        for key in keys {
            let Some(open) = self.open.remove(&key) else {
                continue;
            };
            let new = paths::remap(&key, from, to);
            let doc = open.doc.clone();
            let target = new.clone();
            doc.update(cx, |doc, _| doc.rename_to(target));
            self.open.insert(new, open);
        }
    }

    fn disk_changed(&mut self, path: &str, mtime: i64, cx: &mut Context<Workspace>) {
        if let Some(open) = self.open.get(path) {
            let doc = open.doc.clone();
            doc.update(cx, |doc, cx| doc.disk_changed(mtime, cx));
        }
    }
}

impl Workspace {
    /// The open text of the note at `path`, loaded when no tab has it yet.
    pub fn note_doc(&mut self, path: &str, cx: &mut Context<Self>) -> Entity<Doc> {
        let api = self.api().clone();
        let workspace = self.id().to_owned();
        self.docs.open(api, workspace, path, cx)
    }

    /// Opens a note that was just created. With `rename`, its title is asked
    /// for; otherwise its text takes the cursor. The note opens in editing.
    pub fn open_new_note(&mut self, path: &str, rename: bool, cx: &mut Context<Self>) {
        if rename {
            self.docs.pending_rename = Some(path.to_owned());
        } else {
            self.docs.editor_focus = Some(path.to_owned());
        }
        cx.global_mut::<Otake>().prefs.note_editing = true;
        cx.global::<Otake>().prefs.save();
        self.open(
            Target::File {
                path: path.to_owned(),
                kind: Kind::Note,
            },
            cx,
        );
    }

    /// Renames or moves the file or folder at `path` to `typed`; a note keeps
    /// its `.md`. Unsaved text goes to disk first, then the move happens and
    /// the tabs and open notes follow it.
    pub fn rename_path(
        &mut self,
        path: &str,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_note = self.kind_of(path) == Some(Kind::Note);
        let to = match renamed_path(path, is_note, typed) {
            Ok(Some(to)) => to,
            Ok(None) => return,
            Err(message) => {
                window.push_notification(Notification::error(message), cx);
                return;
            }
        };
        let api = self.api().clone();
        let workspace = self.id().to_owned();
        let open = self.docs.under(path);
        let from = path.to_owned();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Workspace>, cx: &mut AsyncWindowContext| {
                let mut writes = Vec::new();
                for doc in open {
                    if let Some((text, call)) = doc.update(cx, |doc, _| doc.start_write(false)) {
                        writes.push((doc, text, call));
                    }
                }
                for (doc, text, call) in writes {
                    let answer = call.await;
                    doc.update(cx, |doc, cx| doc.finish_write(text, answer, cx));
                }
                match api.move_entry(&workspace, &from, &to).await {
                    Ok(result) => {
                        let _ = this.update_in(cx, |workspace, window, cx| {
                            workspace.moved(&from, &to, cx);
                            workspace.load_tree(cx);
                            if result.updated_notes > 0 {
                                let count = result.updated_notes;
                                let plural = if count == 1 { "" } else { "s" };
                                window.push_notification(
                                    Notification::success(format!(
                                        "Updated links in {count} note{plural}."
                                    )),
                                    cx,
                                );
                            }
                        });
                    }
                    Err(error) => {
                        let _ = cx.update(|window, cx| {
                            window.push_notification(Notification::error(error.message), cx);
                        });
                    }
                }
            },
        )
        .detach();
    }

    /// A tab closed: when no other tab shows the note, it is released.
    pub(crate) fn release_doc(&mut self, path: &str, cx: &mut Context<Self>) {
        self.docs.release(path, cx);
    }

    pub(crate) fn doc_moved(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        self.docs.moved(from, to, cx);
    }

    pub(crate) fn doc_disk_changed(&mut self, path: &str, mtime: i64, cx: &mut Context<Self>) {
        self.docs.disk_changed(path, mtime, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_makes_the_buffer_dirty_until_a_save_confirms_it() {
        let mut buffer = Buffer::new("a".into(), 1);
        assert!(!buffer.dirty());
        assert!(buffer.edit("ab".into()));
        assert!(!buffer.edit("ab".into()));
        assert!(buffer.dirty());

        let request = buffer.begin_save(false).unwrap();
        assert_eq!(request.text, "ab");
        assert_eq!(request.base_mtime, Some(1));
        assert!(buffer.saving());
        buffer.saved(&request.text, 2);
        assert!(!buffer.dirty());
        assert!(!buffer.saving());
    }

    #[test]
    fn nothing_is_sent_while_a_save_runs_or_when_clean() {
        let mut buffer = Buffer::new("a".into(), 1);
        assert_eq!(buffer.begin_save(false), None);
        buffer.edit("b".into());
        assert!(buffer.begin_save(false).is_some());
        buffer.edit("c".into());
        assert_eq!(buffer.begin_save(false), None);
        assert_eq!(buffer.begin_save(true), None);
    }

    #[test]
    fn a_conflict_stops_saves_until_the_user_decides() {
        let mut buffer = Buffer::new("a".into(), 1);
        buffer.edit("b".into());
        buffer.begin_save(false);
        buffer.refused(Refusal::Conflict);
        assert!(buffer.conflict());
        assert_eq!(buffer.begin_save(false), None);

        // Overwrite sends no base: the server takes the buffer as it is.
        let overwrite = buffer.begin_save(true).unwrap();
        assert_eq!(overwrite.base_mtime, None);
        buffer.saved("b", 5);
        assert!(!buffer.conflict());
        assert!(!buffer.dirty());
    }

    #[test]
    fn keep_mine_takes_the_disk_version_as_the_base() {
        let mut buffer = Buffer::new("a".into(), 1);
        buffer.edit("b".into());
        assert_eq!(buffer.disk_changed(7), DiskChange::Mark);
        assert!(buffer.external());
        assert_eq!(buffer.text(), "b");
        buffer.keep_mine();
        assert!(!buffer.external());
        assert_eq!(buffer.begin_save(false).unwrap().base_mtime, Some(7));
    }

    #[test]
    fn a_clean_buffer_reloads_a_changed_file_and_keeps_newer_edits() {
        let mut buffer = Buffer::new("a".into(), 1);
        assert_eq!(buffer.disk_changed(2), DiskChange::Reload);
        let version = buffer.version();
        buffer.quiet_reloaded("from disk".into(), 2);
        assert_eq!(buffer.text(), "from disk");
        assert_eq!(buffer.version(), version + 1);
        assert!(!buffer.dirty());

        buffer.edit("typed".into());
        buffer.quiet_reloaded("later on disk".into(), 3);
        assert_eq!(buffer.text(), "typed");
    }

    #[test]
    fn an_echo_of_our_own_save_is_ignored() {
        let mut buffer = Buffer::new("a".into(), 1);
        buffer.edit("b".into());
        buffer.begin_save(false);
        assert_eq!(buffer.disk_changed(9), DiskChange::Ignore);
        buffer.saved("b", 9);
        assert_eq!(buffer.disk_changed(9), DiskChange::Ignore);
    }

    #[test]
    fn a_deleted_note_cannot_be_saved_until_it_is_reloaded() {
        let mut buffer = Buffer::new("a".into(), 1);
        buffer.edit("b".into());
        buffer.refused(Refusal::Missing);
        assert!(buffer.missing());
        assert_eq!(buffer.begin_save(false), None);
        assert_eq!(buffer.disk_changed(3), DiskChange::Ignore);
        buffer.reloaded("c".into(), 3);
        assert!(!buffer.missing());
        assert_eq!(buffer.text(), "c");
    }

    #[test]
    fn a_reload_replaces_the_text_and_bumps_the_version() {
        let mut buffer = Buffer::new("a".into(), 1);
        buffer.edit("b".into());
        buffer.reloaded("disk".into(), 4);
        assert_eq!(buffer.text(), "disk");
        assert!(!buffer.dirty());
        assert_eq!(buffer.version(), 1);
    }

    #[test]
    fn toggling_a_task_changes_only_its_box() {
        let text = "# List\n- [ ] milk\n  2. [x] eggs\nno task [ ] here\n";
        assert_eq!(
            toggle_task(text, 1, true).as_deref(),
            Some("# List\n- [x] milk\n  2. [x] eggs\nno task [ ] here\n")
        );
        assert_eq!(
            toggle_task(text, 2, false).as_deref(),
            Some("# List\n- [ ] milk\n  2. [ ] eggs\nno task [ ] here\n")
        );
        assert_eq!(toggle_task(text, 3, true), None);
        assert_eq!(toggle_task(text, 9, true), None);
        assert_eq!(
            toggle_task("* [X] last line", 0, false).as_deref(),
            Some("* [ ] last line")
        );
    }

    #[test]
    fn a_rename_keeps_the_md_of_a_note_and_the_folder_of_the_path() {
        assert_eq!(
            renamed_path("Projects/Plan.md", true, " Roadmap "),
            Ok(Some("Projects/Roadmap.md".into()))
        );
        assert_eq!(renamed_path("Projects/Plan.md", true, " Plan "), Ok(None));
        assert_eq!(
            renamed_path("Projects/photo.png", false, "shot.png"),
            Ok(Some("Projects/shot.png".into()))
        );
        assert_eq!(
            renamed_path("Projects/Plan.md", true, "  "),
            Err("Name cannot be empty.".into())
        );
        assert_eq!(
            renamed_path("Plan.md", true, "a/b"),
            Err("Names cannot contain / or \\.".into())
        );
        assert_eq!(
            renamed_path("Plan.md", false, ".."),
            Err("That name is reserved.".into())
        );
    }
}
