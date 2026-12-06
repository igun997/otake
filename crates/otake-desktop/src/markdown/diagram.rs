//! Mermaid source to SVG. The renderer and the web's Mermaid theme are in
//! `otake-core`, so the reading view and the exports draw the same diagrams; the
//! reader maps its palette onto `Colors`.

pub use otake_core::diagram::Colors;

/// A diagram drawn: its SVG document, and the size its viewBox gives, in px
/// (0 when the SVG does not say).
pub struct Drawing {
    pub svg: String,
    pub width: f32,
    pub height: f32,
}

/// Draws the diagram of `source`. The error is the renderer's message for
/// source it cannot read.
pub fn render(source: &str, colors: &Colors) -> Result<Drawing, String> {
    let svg = otake_core::diagram::svg(source, colors)?;
    let (width, height) = natural_size(&svg).unwrap_or((0., 0.));
    Ok(Drawing { svg, width, height })
}

/// The size of the drawing: the third and fourth numbers of its `viewBox`.
fn natural_size(svg: &str) -> Option<(f32, f32)> {
    let start = svg.find("viewBox=\"")? + "viewBox=\"".len();
    let end = svg[start..].find('"')?;
    let values: Vec<f32> = svg[start..start + end]
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|part| part.parse().ok())
        .collect();
    match values.as_slice() {
        [_, _, width, height, ..] => Some((*width, *height)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_is_read_from_the_view_box() {
        assert_eq!(
            natural_size("<svg viewBox=\"0 0 640.5 120\" width=\"1\">"),
            Some((640.5, 120.))
        );
        assert_eq!(natural_size("<svg>"), None);
    }
}
