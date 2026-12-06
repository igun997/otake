//! The faces of the PDF: Inter and JetBrains Mono from the desktop app's assets,
//! compiled in, so a PDF looks the same on every machine.

use ttf_parser::{Face as TtfFace, GlyphId};

use crate::{Error, Result};

const INTER_REGULAR: &[u8] =
    include_bytes!("../../../../otake-desktop/assets/fonts/Inter-Regular.ttf");
const INTER_BOLD: &[u8] = include_bytes!("../../../../otake-desktop/assets/fonts/Inter-Bold.ttf");
const INTER_ITALIC: &[u8] =
    include_bytes!("../../../../otake-desktop/assets/fonts/Inter-Italic.ttf");
/// Inter has no bold italic in the assets; the semi-bold italic is the closest.
const INTER_BOLD_ITALIC: &[u8] =
    include_bytes!("../../../../otake-desktop/assets/fonts/Inter-SemiBoldItalic.ttf");
const MONO_REGULAR: &[u8] =
    include_bytes!("../../../../otake-desktop/assets/fonts/JetBrainsMono-Regular.ttf");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Mono,
}

impl Face {
    pub const ALL: [Face; 5] = [
        Face::Regular,
        Face::Bold,
        Face::Italic,
        Face::BoldItalic,
        Face::Mono,
    ];

    pub fn index(self) -> usize {
        match self {
            Face::Regular => 0,
            Face::Bold => 1,
            Face::Italic => 2,
            Face::BoldItalic => 3,
            Face::Mono => 4,
        }
    }

    /// The PostScript name the font is embedded under.
    pub fn base_font(self) -> &'static str {
        match self {
            Face::Regular => "Inter-Regular",
            Face::Bold => "Inter-Bold",
            Face::Italic => "Inter-Italic",
            Face::BoldItalic => "Inter-SemiBoldItalic",
            Face::Mono => "JetBrainsMono-Regular",
        }
    }

    pub fn data(self) -> &'static [u8] {
        match self {
            Face::Regular => INTER_REGULAR,
            Face::Bold => INTER_BOLD,
            Face::Italic => INTER_ITALIC,
            Face::BoldItalic => INTER_BOLD_ITALIC,
            Face::Mono => MONO_REGULAR,
        }
    }

    pub fn is_italic(self) -> bool {
        matches!(self, Face::Italic | Face::BoldItalic)
    }

    pub fn is_mono(self) -> bool {
        self == Face::Mono
    }
}

/// The parsed faces, read once per document.
pub struct Fonts {
    faces: Vec<TtfFace<'static>>,
}

impl Fonts {
    pub fn load() -> Result<Fonts> {
        let faces = Face::ALL
            .iter()
            .map(|face| {
                TtfFace::parse(face.data(), 0).map_err(|e| {
                    Error::internal(format!(
                        "the built-in font {} is unreadable: {e}",
                        face.base_font()
                    ))
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Fonts { faces })
    }

    pub fn face(&self, face: Face) -> &TtfFace<'static> {
        &self.faces[face.index()]
    }

    /// The character to draw: itself when the face has it, `?` otherwise.
    pub fn resolve(&self, face: Face, ch: char) -> char {
        if self.glyph(face, ch).is_some() {
            ch
        } else {
            '?'
        }
    }

    pub fn glyph(&self, face: Face, ch: char) -> Option<u16> {
        self.face(face).glyph_index(ch).map(|GlyphId(id)| id)
    }

    /// Advance of a character at `size` points.
    pub fn advance(&self, face: Face, ch: char, size: f32) -> f32 {
        let font = self.face(face);
        let units = self
            .glyph(face, ch)
            .and_then(|id| font.glyph_hor_advance(GlyphId(id)))
            .unwrap_or(0);
        f32::from(units) * size / f32::from(font.units_per_em())
    }

    /// Distance from the baseline up to the top of the face, at `size` points.
    pub fn ascent(&self, face: Face, size: f32) -> f32 {
        let font = self.face(face);
        f32::from(font.ascender()) * size / f32::from(font.units_per_em())
    }

    /// Distance from the baseline down to the bottom of the face, at `size` points.
    pub fn descent(&self, face: Face, size: f32) -> f32 {
        let font = self.face(face);
        -f32::from(font.descender()) * size / f32::from(font.units_per_em())
    }
}
