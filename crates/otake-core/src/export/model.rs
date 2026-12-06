//! The document both writers draw from: a note read as blocks of styled text.
//! Word and PDF differ in layout only; what a note says is decided once, here.

/// Inline formatting of a run of text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    /// Target of a Markdown link; wikilinks are plain text and carry none.
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

pub type Inlines = Vec<Span>;

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        content: Inlines,
    },
    Paragraph(Inlines),
    List {
        ordered: bool,
        start: u64,
        items: Vec<Item>,
    },
    Quote(Vec<Block>),
    /// A code block; `caption` is set for Mermaid diagrams, which are kept as source.
    Code {
        text: String,
        caption: Option<String>,
    },
    Table(Table),
    Rule,
    Image(Image),
    /// The front matter of the note as a two-column table.
    Properties(Vec<(String, String)>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// `Some` for a task list item: whether its box is ticked.
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub align: Vec<Align>,
    pub header: Vec<Inlines>,
    pub rows: Vec<Vec<Inlines>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub alt: String,
    /// `None` when the file is missing or is not a PNG or JPEG: the alt text stands in.
    pub picture: Option<Picture>,
    /// Drawn centered on the page: the diagrams are; pictures of the workspace are not.
    pub centered: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

/// A picture as stored in the workspace, or as drawn from a diagram: the writers embed the bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
    /// Pixels per CSS pixel: 1 for a picture as stored; more for a diagram drawn at print resolution.
    pub scale: f32,
}

impl Picture {
    /// The size the picture is drawn at, in CSS pixels (96 to the inch).
    pub fn size_px(&self) -> (f32, f32) {
        (
            self.width.max(1) as f32 / self.scale,
            self.height.max(1) as f32 / self.scale,
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub title: String,
    pub blocks: Vec<Block>,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Span {
        Span {
            text: text.into(),
            style: Style::default(),
        }
    }
}

/// The text of inline content without its formatting.
pub fn plain_text(inlines: &[Span]) -> String {
    inlines.iter().map(|span| span.text.as_str()).collect()
}
