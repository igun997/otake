//! Exports and new documents of a workspace: the image lookup of a note, the bytes
//! of an export, and saving a document into the folder.

use serde_json::Value;

use super::model::Picture;
use super::{parse, sheet, write_pdf, write_word, xlsx, Assets, Format};
use crate::history::{current, Hint};
use crate::kind::Kind;
use crate::session::Session;
use crate::workspace::{Entry, Workspace};
use crate::{paths, Error, Result};

/// Larger files are not embedded: a picture that size would make the export unwieldy.
const MAX_PICTURE_BYTES: u64 = 40 * 1024 * 1024;

/// The images a note can show: looked up next to the note first, then from the
/// workspace root, then by file name anywhere in the workspace, as a wikilink finds them.
#[derive(Clone)]
pub struct WorkspaceAssets {
    workspace: Workspace,
    folder: String,
}

impl WorkspaceAssets {
    /// The assets of the note (or document) at `note`.
    pub fn new(workspace: &Workspace, note: &str) -> WorkspaceAssets {
        WorkspaceAssets {
            workspace: workspace.clone(),
            folder: paths::parent(note).to_string(),
        }
    }

    fn read(&self, path: &str) -> Option<Picture> {
        let abs = self.workspace.abs(path).ok()?;
        let meta = std::fs::metadata(&abs).ok()?;
        if !meta.is_file() || meta.len() > MAX_PICTURE_BYTES {
            return None;
        }
        Picture::from_bytes(std::fs::read(abs).ok()?)
    }
}

impl Assets for WorkspaceAssets {
    fn picture(&self, src: &str) -> Option<Picture> {
        if src.contains("://") || src.starts_with("data:") {
            return None;
        }
        let rel = paths::normalize_entry(src.trim_start_matches("./")).ok()?;
        let beside = paths::join(&self.folder, &rel);
        if let Some(picture) = self.read(&beside) {
            return Some(picture);
        }
        if let Some(picture) = self.read(&rel) {
            return Some(picture);
        }
        if rel.contains('/') {
            return None;
        }
        let name = paths::name(&rel).to_string();
        let found = self
            .workspace
            .scan()
            .ok()?
            .into_iter()
            .find(|entry| entry.kind == Kind::Image && paths::name(&entry.path) == name)?;
        self.read(&found.path)
    }
}

/// The bytes of a note in `format`: a Word or PDF file of all of it, or a workbook of its tables.
pub fn note_bytes(
    workspace: &Workspace,
    path: &str,
    content: &str,
    format: Format,
) -> Result<Vec<u8>> {
    let assets = WorkspaceAssets::new(workspace, path);
    let doc = parse::note(content, paths::stem(path), &assets);
    match format {
        Format::Docx => write_word(&doc),
        Format::Pdf => write_pdf(&doc),
        Format::Xlsx => {
            let workbook = sheet::tables_of(&doc)
                .ok_or_else(|| Error::invalid("this note has no table to export"))?;
            xlsx::write(&workbook)
        }
    }
}

/// The bytes of a Word or PDF document written from Markdown; its images are next to `path`.
pub fn markdown_bytes(
    workspace: &Workspace,
    path: &str,
    markdown: &str,
    format: Format,
) -> Result<Vec<u8>> {
    let assets = WorkspaceAssets::new(workspace, path);
    let doc = parse::note(markdown, paths::stem(path), &assets);
    match format {
        Format::Docx => write_word(&doc),
        Format::Pdf => write_pdf(&doc),
        Format::Xlsx => Err(Error::invalid(
            "Markdown makes a Word or PDF document, not a workbook",
        )),
    }
}

/// `path` with the extension of `format`: added when missing, refused when it names another format.
fn with_extension(path: &str, format: Format) -> Result<String> {
    let path = paths::normalize_entry(path)?;
    let wanted = format.extension();
    match paths::ext(&path).as_str() {
        ext if ext == wanted => Ok(path),
        "" => Ok(format!("{path}.{wanted}")),
        other => Err(Error::invalid(format!(
            "{path} ends in .{other}: a {} file ends in .{wanted}",
            wanted.to_uppercase()
        ))),
    }
}

/// Runs CPU-bound work off the async runtime.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| Error::internal("the export stopped unexpectedly"))?
}

impl Session {
    /// The bytes of a note in `format` (see [`note_bytes`]).
    pub async fn export_note(&self, path: &str, format: Format) -> Result<Vec<u8>> {
        let note = self.read_note(path)?;
        let workspace = self.workspace().clone();
        blocking(move || note_bytes(&workspace, &note.path, &note.content, format)).await
    }

    /// Exports a note into the workspace. Without `destination` the file goes next to the
    /// note with its name. Returns the new file.
    pub async fn save_export(
        &self,
        note: &str,
        format: Format,
        destination: Option<&str>,
        overwrite: bool,
    ) -> Result<Entry> {
        let source = self.read_note(note)?;
        let target = match destination {
            Some(destination) => with_extension(destination, format)?,
            None => with_extension(
                &paths::join(paths::parent(&source.path), paths::stem(&source.path)),
                format,
            )?,
        };
        let workspace = self.workspace().clone();
        let bytes = {
            let path = source.path.clone();
            blocking(move || note_bytes(&workspace, &path, &source.content, format)).await?
        };
        self.store(&target, &bytes, overwrite).await
    }

    /// Creates a Word or PDF document from Markdown in the workspace.
    pub async fn create_document(
        &self,
        path: &str,
        format: Format,
        markdown: &str,
        overwrite: bool,
    ) -> Result<Entry> {
        if format == Format::Xlsx {
            return Err(Error::invalid(
                "a workbook is made from sheets: use create_spreadsheet",
            ));
        }
        let target = with_extension(path, format)?;
        let workspace = self.workspace().clone();
        let (path, markdown) = (target.clone(), markdown.to_string());
        let bytes = blocking(move || markdown_bytes(&workspace, &path, &markdown, format)).await?;
        self.store(&target, &bytes, overwrite).await
    }

    /// Creates an `.xlsx` workbook from the `sheets` of a spec in the workspace.
    pub async fn create_spreadsheet(
        &self,
        path: &str,
        sheets: &Value,
        overwrite: bool,
    ) -> Result<Entry> {
        let target = with_extension(path, Format::Xlsx)?;
        let workbook = sheet::Workbook::from_sheets(sheets)?;
        let bytes = blocking(move || xlsx::write(&workbook)).await?;
        self.store(&target, &bytes, overwrite).await
    }

    async fn store(&self, path: &str, bytes: &[u8], overwrite: bool) -> Result<Entry> {
        let workspace = self.workspace();
        if let Ok(existing) = workspace.stat(path) {
            if existing.kind == Kind::Folder {
                return Err(Error::conflict(format!("{path} is a folder")));
            }
            if !overwrite {
                return Err(Error::conflict(format!(
                    "{path} already exists: pass overwrite: true to replace it"
                )));
            }
        }
        let by = current();
        let key = paths::normalize_entry(path)?;
        let _writing = self.writes.lock().await;
        let _intent = self.journal.intend(&key, Hint::by(by));
        workspace.write_bytes(path, bytes)?;
        self.rescan(vec![path.to_string()]).await?;
        self.workspace().stat(path)
    }
}
