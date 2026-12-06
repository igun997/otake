//! Mermaid diagrams as pictures, in pure Rust. `mermaid-rs-renderer` lays the
//! source out as SVG (no browser, no JavaScript); `resvg` rasterizes it. The
//! fonts are compiled in, so a diagram looks the same on every machine.
//!
//! The palette is the print one: white paper, dark text, and the accent of the
//! web's light theme. The desktop app draws the same diagrams on its own palette
//! with the same renderer.

use std::sync::{Arc, LazyLock};

use mermaid_rs_renderer::{RenderOptions, Theme};
use resvg::{tiny_skia, usvg};

const INTER_REGULAR: &[u8] = include_bytes!("../../otake-desktop/assets/fonts/Inter-Regular.ttf");
const INTER_BOLD: &[u8] = include_bytes!("../../otake-desktop/assets/fonts/Inter-Bold.ttf");
const JETBRAINS_MONO: &[u8] =
    include_bytes!("../../otake-desktop/assets/fonts/JetBrainsMono-Regular.ttf");

/// Pixels per CSS pixel for a diagram that has room: 3 prints sharp at page width.
const MAX_SCALE: f32 = 3.0;
/// Pixels a diagram may take in all (RGBA: 24 MB), so a huge one is drawn at a lower scale.
const MAX_PIXELS: f32 = 6_000_000.0;

/// The colours a diagram is drawn with, as CSS strings, as the web's Mermaid theme takes them.
pub struct Colors {
    pub background: String,
    pub surface: String,
    pub hover: String,
    pub border: String,
    pub border_strong: String,
    pub text: String,
    pub muted: String,
    pub faint: String,
    pub accent: String,
    pub accent_strong: String,
    pub accent_contrast: String,
    pub warn: String,
    pub ok: String,
    pub danger: String,
    pub graph_attach: String,
    pub font: String,
}

/// A diagram drawn as a PNG.
pub struct Png {
    pub bytes: Vec<u8>,
    /// The size of the PNG in pixels.
    pub width: u32,
    pub height: u32,
    /// Pixels per CSS pixel: the diagram is drawn this much larger than its layout size.
    pub scale: f32,
}

/// The print palette: the web's light theme on white paper. Its colours are the
/// light values of `web/src/styles/theme.css`, the grays resolved on white.
pub fn print_colors() -> Colors {
    let hex = |value: &str| value.to_string();
    Colors {
        background: hex("#ffffff"),
        surface: hex("#f7f6f3"),
        hover: hex("#f1f1ef"),
        border: hex("#e9e9e7"),
        border_strong: hex("#dfdedc"),
        text: hex("#37352f"),
        muted: hex("#73716d"),
        faint: hex("#9b9a97"),
        accent: hex("#2383e2"),
        accent_strong: hex("#0077d4"),
        accent_contrast: hex("#ffffff"),
        warn: hex("#946300"),
        ok: hex("#3b7556"),
        danger: hex("#c4352f"),
        graph_attach: hex("#9065b0"),
        font: hex("Inter, sans-serif"),
    }
}

/// The SVG of the diagram of `source`. The error is the renderer's message for
/// source it cannot read.
pub fn svg(source: &str, colors: &Colors) -> Result<String, String> {
    let mut options = RenderOptions::mermaid_default();
    let mut theme = theme(colors);
    // Gantt bars are drawn in the border colour by default; the web draws them in
    // the accent, while flowchart nodes keep the hairline border.
    if source
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("gantt")
    {
        theme.primary_border_color = colors.accent.clone();
    }
    options.theme = theme;
    mermaid_rs_renderer::render_with_options(&unquote_edge_labels(source), options)
        .map_err(|error| error.to_string())
}

/// Draws the diagram of `source` on white paper, as a PNG at print resolution.
pub fn render_png(source: &str) -> Result<Png, String> {
    let svg = svg(source, &print_colors())?;
    let options = usvg::Options {
        fontdb: FONTS.clone(),
        font_family: "Inter".to_string(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).map_err(|error| error.to_string())?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    if !(width > 0.0 && height > 0.0) {
        return Err("the diagram has no size".to_string());
    }
    let scale = scale_for(width, height);
    let pixels_w = (width * scale).ceil() as u32;
    let pixels_h = (height * scale).ceil() as u32;
    let mut pixmap =
        tiny_skia::Pixmap::new(pixels_w, pixels_h).ok_or("the diagram is too large to draw")?;
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let bytes = pixmap.encode_png().map_err(|error| error.to_string())?;
    Ok(Png {
        bytes,
        width: pixels_w,
        height: pixels_h,
        scale,
    })
}

/// The scale a diagram of this layout size is drawn at: print resolution, fewer
/// pixels for a diagram too large to draw at that resolution within `MAX_PIXELS`.
fn scale_for(width: f32, height: f32) -> f32 {
    (MAX_PIXELS / (width * height)).sqrt().min(MAX_SCALE)
}

/// The fonts of every diagram, loaded once. Only these fonts are known to the
/// renderer, so text never depends on what the machine has installed.
static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    for data in [INTER_REGULAR, INTER_BOLD, JETBRAINS_MONO] {
        db.load_font_data(data.to_vec());
    }
    db.set_sans_serif_family("Inter");
    db.set_serif_family("Inter");
    db.set_monospace_family("JetBrains Mono");
    Arc::new(db)
});

/// Mermaid reads `|"text"|` as the label `text`; the renderer would draw the
/// quotes, so they are taken off first.
fn unquote_edge_labels(source: &str) -> String {
    source.replace("|\"", "|").replace("\"|", "|")
}

/// The web's `themeVariables`, on the renderer's theme.
fn theme(colors: &Colors) -> Theme {
    let mut theme = Theme::mermaid_default();
    theme.font_family = colors.font.clone();
    theme.background = colors.background.clone();
    theme.primary_color = colors.surface.clone();
    theme.primary_text_color = colors.text.clone();
    theme.primary_border_color = colors.border_strong.clone();
    theme.secondary_color = colors.hover.clone();
    theme.tertiary_color = colors.hover.clone();
    theme.line_color = colors.muted.clone();
    theme.edge_label_background = colors.background.clone();
    theme.cluster_background = colors.surface.clone();
    theme.cluster_border = colors.border.clone();
    theme.sequence_actor_fill = colors.surface.clone();
    theme.sequence_actor_border = colors.border_strong.clone();
    theme.sequence_actor_line = colors.muted.clone();
    theme.sequence_note_fill = colors.surface.clone();
    theme.sequence_note_border = colors.border_strong.clone();
    theme.sequence_activation_fill = colors.hover.clone();
    theme.sequence_activation_border = colors.border_strong.clone();
    theme.text_color = colors.text.clone();
    let git = [
        colors.accent.clone(),
        colors.text.clone(),
        colors.warn.clone(),
        colors.ok.clone(),
        colors.danger.clone(),
        colors.graph_attach.clone(),
        colors.muted.clone(),
        colors.accent_strong.clone(),
    ];
    theme.git_inv_colors = git.clone();
    theme.git_colors = git;
    theme.git_branch_label_colors = std::array::from_fn(|_| colors.accent_contrast.clone());
    theme.git_commit_label_color = colors.text.clone();
    theme.git_commit_label_background = colors.surface.clone();
    theme.git_tag_label_color = colors.text.clone();
    theme.git_tag_label_background = colors.surface.clone();
    theme.git_tag_label_border = colors.border_strong.clone();
    theme.pie_colors = [
        colors.accent.clone(),
        colors.text.clone(),
        colors.warn.clone(),
        colors.ok.clone(),
        colors.danger.clone(),
        colors.graph_attach.clone(),
        colors.accent_strong.clone(),
        colors.muted.clone(),
        colors.border_strong.clone(),
        colors.faint.clone(),
        colors.hover.clone(),
        colors.surface.clone(),
    ];
    theme.pie_title_text_color = colors.text.clone();
    theme.pie_section_text_color = colors.accent_contrast.clone();
    theme.pie_legend_text_color = colors.text.clone();
    theme.pie_stroke_color = colors.background.clone();
    theme.pie_outer_stroke_color = colors.border_strong.clone();
    theme
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLOWCHART: &str = "flowchart LR\n  A[Order] --> B{Stock?}\n  B -->|\"yes\"| C[Deliver]";

    #[test]
    fn a_flowchart_is_drawn_as_a_png_at_print_scale() {
        let png = render_png(FLOWCHART).expect("a flowchart is drawn");
        assert!(png.bytes.starts_with(b"\x89PNG"), "PNG signature");
        assert!(png.scale >= 1.0, "scale {}", png.scale);
        assert!(
            png.width as f32 >= 2.0 * 40.0,
            "a few nodes: {}px",
            png.width
        );
        let decoded = image::load_from_memory(&png.bytes).expect("a decodable PNG");
        assert_eq!((decoded.width(), decoded.height()), (png.width, png.height));
    }

    #[test]
    fn source_the_renderer_cannot_read_is_an_error() {
        assert!(render_png("this is not a diagram at all").is_err());
    }

    #[test]
    fn large_diagrams_are_drawn_at_a_capped_number_of_pixels() {
        assert_eq!(scale_for(100.0, 100.0), MAX_SCALE);
        let (width, height) = (9000.0, 7000.0);
        let scale = scale_for(width, height);
        assert!(scale < MAX_SCALE);
        let pixels = (width * scale) * (height * scale);
        assert!(pixels <= MAX_PIXELS * 1.001, "{pixels} pixels");
    }
}
