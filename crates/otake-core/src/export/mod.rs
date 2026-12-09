//! Documents out of notes: Word (`.docx`), PDF, and Excel (`.xlsx`) workbooks with
//! formulas, from a note, from Markdown, or from a workbook spec.
//!
//! Every format is written by pure Rust code, with no external program and no
//! system library, so the output is the same on every machine. The fonts of the
//! PDF are Inter and JetBrains Mono, embedded.

mod docx;
mod model;
mod parse;
mod pdf;
mod session;
mod sheet;
mod table;
mod xlsx;

#[cfg(test)]
mod tests;

pub use model::{Block, Document, Image, ImageFormat, Picture};
pub use parse::note as read_note;
pub use session::WorkspaceAssets;
pub use sheet::{tables_of, Workbook};

use crate::{Error, Result};

/// The file formats of an export.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Docx,
    Pdf,
    /// The tables of a note, one sheet each; or a workbook spec.
    Xlsx,
}

impl Format {
    pub fn parse(text: &str) -> Result<Format> {
        match text.trim().to_ascii_lowercase().as_str() {
            "docx" => Ok(Format::Docx),
            "pdf" => Ok(Format::Pdf),
            "xlsx" => Ok(Format::Xlsx),
            other => Err(Error::invalid(format!(
                "format must be docx, pdf or xlsx, not `{other}`"
            ))),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Docx => "docx",
            Format::Pdf => "pdf",
            Format::Xlsx => "xlsx",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Format::Docx => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            }
            Format::Pdf => "application/pdf",
            Format::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        }
    }
}

/// Finds the image files a note refers to. The workspace implements it; a test can
/// hand over its own.
pub trait Assets {
    /// The picture at `src` as the note wrote it (relative to the note's folder, or
    /// to the workspace), `None` when there is no PNG or JPEG there.
    fn picture(&self, src: &str) -> Option<Picture>;
}

impl Picture {
    /// Reads PNG or JPEG bytes. Other formats are not embedded and give `None`.
    pub fn from_bytes(bytes: Vec<u8>) -> Option<Picture> {
        let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()?;
        let format = match reader.format()? {
            image::ImageFormat::Png => ImageFormat::Png,
            image::ImageFormat::Jpeg => ImageFormat::Jpeg,
            _ => return None,
        };
        let (width, height) = reader.into_dimensions().ok()?;
        Some(Picture {
            bytes,
            format,
            width,
            height,
            scale: 1.0,
        })
    }
}

/// The bytes of a Word document of a document.
pub fn write_word(doc: &Document) -> Result<Vec<u8>> {
    docx::render(doc)
}

/// The bytes of a PDF of a document: A4, with page numbers.
pub fn write_pdf(doc: &Document) -> Result<Vec<u8>> {
    pdf::render(doc)
}
