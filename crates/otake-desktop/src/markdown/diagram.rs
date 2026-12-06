//! Mermaid source to SVG, in Rust (`mermaid-rs-renderer`): no browser and no
//! JavaScript. The colours come in as CSS strings, so this module knows
//! nothing about the palette; the reader maps its palette onto `Colors`.

use mermaid_rs_renderer::{RenderOptions, Theme};

/// The page colours a diagram is drawn with, as the web's Mermaid theme
/// takes them from the stylesheet.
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

/// Draws the diagram of `source` as an SVG document. The error is the
/// renderer's message for source it cannot read.
pub fn render(source: &str, colors: &Colors) -> Result<String, String> {
    let mut options = RenderOptions::mermaid_default();
    options.theme = theme(colors);
    mermaid_rs_renderer::render_with_options(source, options).map_err(|error| error.to_string())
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

    fn colors() -> Colors {
        let c = |s: &str| s.to_owned();
        Colors {
            background: c("#ffffff"),
            surface: c("#f7f7f5"),
            hover: c("rgba(55, 53, 47, 0.06)"),
            border: c("rgba(55, 53, 47, 0.09)"),
            border_strong: c("rgba(55, 53, 47, 0.16)"),
            text: c("#37352f"),
            muted: c("rgba(55, 53, 47, 0.7)"),
            faint: c("rgba(55, 53, 47, 0.5)"),
            accent: c("#2383e2"),
            accent_strong: c("#0077d4"),
            accent_contrast: c("#ffffff"),
            warn: c("#946300"),
            ok: c("#3b7556"),
            danger: c("#c4352f"),
            graph_attach: c("#9065b0"),
            font: c("Inter, sans-serif"),
        }
    }

    #[test]
    fn a_flowchart_renders_to_an_svg_document() {
        let svg = render(
            "flowchart LR\n  A[Order placed] --> B{In stock?}\n",
            &colors(),
        )
        .expect("a flowchart renders");
        assert!(svg.starts_with("<svg"), "{}", &svg[..svg.len().min(80)]);
        assert!(svg.contains("Order placed"));
    }

    #[test]
    fn source_that_is_not_a_diagram_is_an_error_message() {
        assert!(render("this is not a diagram at all", &colors()).is_err());
    }
}
