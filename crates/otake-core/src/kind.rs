use serde::{Deserialize, Serialize};

/// What a workspace entry is, decided by its extension alone.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Folder,
    Note,
    Image,
    Pdf,
    Document,
    Audio,
    Video,
    Other,
}

impl Kind {
    pub fn of(path: &str) -> Kind {
        match crate::paths::ext(path).as_str() {
            "md" | "markdown" => Kind::Note,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif" | "heic" | "heif"
            | "tif" | "tiff" | "ico" => Kind::Image,
            "pdf" => Kind::Pdf,
            "docx" | "pptx" | "xlsx" | "xlsm" | "csv" | "tsv" | "txt" => Kind::Document,
            "mp3" | "wav" | "m4a" | "ogg" | "oga" | "flac" | "aac" | "opus" | "wma" | "weba" => {
                Kind::Audio
            }
            "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "ogv" | "mpeg" | "mpg" | "3gp" => {
                Kind::Video
            }
            _ => Kind::Other,
        }
    }

    /// A PDF, an office file, a CSV or a text file: a file whose text is read out of it.
    pub fn extracts_text(self) -> bool {
        matches!(self, Kind::Pdf | Kind::Document)
    }

    /// Image, audio or video: the kinds a multimodal model can describe.
    pub fn is_media(self) -> bool {
        matches!(self, Kind::Image | Kind::Audio | Kind::Video)
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Folder => "Folder",
            Kind::Note => "Note",
            Kind::Image => "Image",
            Kind::Pdf => "PDF",
            Kind::Document => "Document",
            Kind::Audio => "Audio",
            Kind::Video => "Video",
            Kind::Other => "File",
        }
    }
}
