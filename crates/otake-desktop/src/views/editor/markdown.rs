//! The source of a note as the editor shows it: the reader's emphasis, links
//! and code drawn over the Markdown itself, with the marks faint. The kit
//! colours and weights text, but cannot change the size of a line, so
//! headings keep the body size here.

use std::ops::Range;

use gpui_kit::base::input::FoldRange;
use gpui_kit::component::input::{
    EditorState, HighlightStyleResolver, InputEdit, InputHighlighter, Rope,
};
use gpui_kit::{
    px, Context, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString, StrikethroughStyle,
    UnderlineStyle, Window,
};

use crate::theme::Palette;

/// The colours of the source look, from the palette. They are opaque: the kit
/// blends a highlight colour over the editor's text colour, so a translucent
/// token would come out as the text colour itself.
#[derive(Clone, Copy)]
pub struct Look {
    pub faint: Hsla,
    pub muted: Hsla,
    pub link_underline: Hsla,
    pub tag_bg: Hsla,
}

impl Look {
    pub fn of(palette: &Palette) -> Look {
        Look {
            faint: palette.bg.blend(palette.text_faint),
            muted: palette.bg.blend(palette.text_muted),
            link_underline: palette.link_underline,
            tag_bg: palette.bg_tag,
        }
    }
}

/// What a stretch of source is, as far as its look goes. The flags stack:
/// a link inside a heading is bold and underlined. Code is not marked: the
/// web editor keeps it in the text colour, and the kit cannot change its font.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    /// Markup: the marks around a construct.
    pub faint: bool,
    pub tag: bool,
    pub front_matter: bool,
}

impl Style {
    fn or(self, other: Style) -> Style {
        Style {
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            strike: self.strike || other.strike,
            underline: self.underline || other.underline,
            faint: self.faint || other.faint,
            tag: self.tag || other.tag,
            front_matter: self.front_matter || other.front_matter,
        }
    }

    fn is_plain(self) -> bool {
        self == Style::default()
    }

    fn to_highlight(self, look: &Look) -> HighlightStyle {
        let color = if self.faint {
            Some(look.faint)
        } else if self.front_matter {
            Some(look.muted)
        } else {
            None
        };
        HighlightStyle {
            color,
            font_weight: self.bold.then_some(FontWeight::SEMIBOLD),
            font_style: self.italic.then_some(FontStyle::Italic),
            background_color: self.tag.then_some(look.tag_bg),
            underline: self.underline.then(|| UnderlineStyle {
                thickness: px(1.),
                color: Some(look.link_underline),
                wavy: false,
            }),
            strikethrough: self.strike.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: None,
            }),
            fade_out: None,
        }
    }
}

/// Splits `text` into its lines: the start offset of each and its text
/// without the line break.
fn lines(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    for raw in text.split_inclusive('\n') {
        out.push((start, raw.trim_end_matches(['\n', '\r'])));
        start += raw.len();
    }
    if text.is_empty() {
        out.clear();
    }
    out
}

/// The styled stretches of `text`, in order, without overlaps. Stretches
/// that are plain are left out.
pub fn runs(text: &str) -> Vec<(Range<usize>, Style)> {
    let all = lines(text);
    let mut out = Vec::new();
    let mut index = 0;

    // Front matter opens the document with `---` and closes at the next one.
    // Without a closing fence it runs to the end, as in the editor's parser.
    if let Some((_, first)) = all.first() {
        if first.trim_end() == "---" {
            let last = all
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, (_, line))| line.trim_end() == "---")
                .map_or(all.len() - 1, |(i, _)| i);
            let end = all[last].0 + all[last].1.len();
            out.push((
                0..end,
                Style {
                    front_matter: true,
                    ..Style::default()
                },
            ));
            index = last + 1;
        }
    }

    let mut in_fence = false;
    for (start, line) in all.iter().skip(index) {
        let mut parts = Vec::new();
        line_parts(text, *start, line, &mut in_fence, &mut parts);
        out.extend(compose(&parts));
    }
    out
}

/// The parts of the line that starts at `start` in `text`.
fn line_parts(
    text: &str,
    start: usize,
    line: &str,
    in_fence: &mut bool,
    parts: &mut Vec<(Range<usize>, Style)>,
) {
    let end = start + line.len();
    if line.trim_start().starts_with("```") {
        *in_fence = !*in_fence;
        parts.push((
            start..end,
            Style {
                faint: true,
                ..Style::default()
            },
        ));
        return;
    }
    // The text of a fence is code: no markup is read inside it.
    if *in_fence {
        return;
    }
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
        parts.push((
            start..start + hashes,
            Style {
                faint: true,
                ..Style::default()
            },
        ));
        let heading = Style {
            bold: true,
            ..Style::default()
        };
        inline(&text[start + hashes..end], start + hashes, heading, parts);
        return;
    }
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    let marker = if trimmed.starts_with('>') {
        Some(1)
    } else {
        list_marker(trimmed)
    };
    let mut at = start;
    if let Some(width) = marker {
        let from = start + indent;
        parts.push((
            from..from + width,
            Style {
                faint: true,
                ..Style::default()
            },
        ));
        at = from + width;
    }
    inline(&text[at..end], at, Style::default(), parts);
}

/// The width of the list marker or quote that starts `line`: `-`, `*` or `+`,
/// or a number with `.` or `)`, and a space after it.
fn list_marker(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    let width = if digits == 0 {
        usize::from(matches!(bytes.first(), Some(b'-' | b'*' | b'+')))
    } else if matches!(bytes.get(digits), Some(b'.' | b')')) {
        digits + 1
    } else {
        0
    };
    (width > 0 && bytes.get(width) == Some(&b' ')).then_some(width)
}

/// Marks the inline constructs of one line. `base` is where `line` starts in
/// the document; `inherit` is the look the line already has.
fn inline(line: &str, base: usize, inherit: Style, out: &mut Vec<(Range<usize>, Style)>) {
    let bytes = line.as_bytes();
    if inherit != Style::default() {
        out.push((base..base + line.len(), inherit));
    }
    let mut at = 0;
    while at < line.len() {
        let rest = &line[at..];
        let abs = |range: Range<usize>| (base + range.start)..(base + range.end);
        let faint = Style {
            faint: true,
            ..inherit
        };
        if rest.starts_with("![[") || rest.starts_with("[[") {
            let open = if rest.starts_with("![[") { 3 } else { 2 };
            if let Some(close) = rest[open..].find("]]") {
                let inner = &rest[open..open + close];
                if !inner.contains(['[', ']']) {
                    let whole = at..at + open + close + 2;
                    out.push((
                        abs(whole.clone()),
                        Style {
                            underline: true,
                            ..inherit
                        },
                    ));
                    at = whole.end;
                    continue;
                }
            }
        }
        match bytes[at] {
            b'`' => {
                if let Some(close) = rest[1..].find('`') {
                    out.push((abs(at..at + 1), faint));
                    out.push((abs(at + 1 + close..at + 2 + close), faint));
                    at += close + 2;
                    continue;
                }
            }
            b'[' => {
                if let Some(mid) = rest.find("](") {
                    if let Some(end) = rest[mid..].find(')') {
                        let text_end = at + mid;
                        let link_end = text_end + end + 1;
                        out.push((abs(at..at + 1), faint));
                        out.push((
                            abs(at + 1..text_end),
                            Style {
                                underline: true,
                                ..inherit
                            },
                        ));
                        out.push((abs(text_end..link_end), faint));
                        at = link_end;
                        continue;
                    }
                }
            }
            b'*' | b'_' | b'~' => {
                let delimiter = if rest.starts_with("**") || rest.starts_with("__") {
                    Some((
                        2,
                        Style {
                            bold: true,
                            ..inherit
                        },
                    ))
                } else if rest.starts_with("~~") {
                    Some((
                        2,
                        Style {
                            strike: true,
                            ..inherit
                        },
                    ))
                } else if !rest[1..].starts_with(char::is_whitespace) {
                    Some((
                        1,
                        Style {
                            italic: true,
                            ..inherit
                        },
                    ))
                } else {
                    None
                };
                if let Some((width, inner)) = delimiter {
                    let mark = &rest[..width];
                    if let Some(close) = rest[width..].find(mark) {
                        if close > 0 {
                            out.push((abs(at..at + width), faint));
                            out.push((abs(at + width..at + width + close), inner));
                            out.push((abs(at + width + close..at + 2 * width + close), faint));
                            at += 2 * width + close;
                            continue;
                        }
                    }
                }
            }
            b'#' => {
                let preceded = at == 0 || bytes[at - 1].is_ascii_whitespace();
                let tag_len = rest[1..]
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))
                    .map(char::len_utf8)
                    .sum::<usize>();
                if preceded && tag_len > 0 && !rest[1..].starts_with('#') {
                    out.push((
                        abs(at..at + 1 + tag_len),
                        Style {
                            tag: true,
                            ..inherit
                        },
                    ));
                    at += 1 + tag_len;
                    continue;
                }
            }
            _ => {}
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
}

/// Layers the parts of each line: where parts overlap, their looks stack.
/// Only the styled stretches come back, in order.
fn compose(parts: &[(Range<usize>, Style)]) -> Vec<(Range<usize>, Style)> {
    let mut sorted: Vec<&(Range<usize>, Style)> =
        parts.iter().filter(|(r, _)| !r.is_empty()).collect();
    sorted.sort_by_key(|(range, _)| range.start);
    let mut cuts: Vec<usize> = sorted
        .iter()
        .flat_map(|(range, _)| [range.start, range.end])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    let mut out: Vec<(Range<usize>, Style)> = Vec::new();
    for pair in cuts.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        let style = sorted
            .iter()
            .filter(|(range, _)| range.start <= from && to <= range.end)
            .fold(Style::default(), |style, (_, look)| style.or(*look));
        if style.is_plain() {
            continue;
        }
        match out.last_mut() {
            Some((range, last)) if range.end == from && *last == style => range.end = to,
            _ => out.push((from..to, style)),
        }
    }
    out
}

/// The look of a note's source, computed when its text changes.
pub struct MarkdownHighlighter {
    look: Look,
    runs: Vec<(Range<usize>, HighlightStyle)>,
}

impl MarkdownHighlighter {
    pub fn new(look: Look) -> MarkdownHighlighter {
        MarkdownHighlighter {
            look,
            runs: Vec::new(),
        }
    }

    fn compute(&mut self, text: &str) {
        self.runs = runs(text)
            .into_iter()
            .map(|(range, style)| (range, style.to_highlight(&self.look)))
            .collect();
    }
}

impl InputHighlighter for MarkdownHighlighter {
    fn language(&self) -> SharedString {
        "markdown".into()
    }

    fn update(
        &mut self,
        _edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        self.compute(&text.to_string());
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut out = Vec::new();
        let mut at = range.start;
        let first = self.runs.partition_point(|(run, _)| run.end <= range.start);
        for (run, style) in &self.runs[first..] {
            if run.start >= range.end {
                break;
            }
            let (from, to) = (run.start.max(range.start), run.end.min(range.end));
            if from > at {
                out.push((at..from, HighlightStyle::default()));
            }
            if to > from {
                out.push((from..to, *style));
                at = to;
            }
        }
        if at < range.end {
            out.push((at..range.end, HighlightStyle::default()));
        }
        out
    }

    fn fold_ranges(&self, _text: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style_at(text: &str, at: usize) -> Style {
        runs(text)
            .into_iter()
            .find(|(range, _)| range.contains(&at))
            .map_or(Style::default(), |(_, style)| style)
    }

    #[test]
    fn a_heading_is_bold_and_its_marks_are_faint() {
        let text = "## Title\nbody";
        assert!(style_at(text, 4).bold);
        assert!(style_at(text, 0).faint);
        assert!(!style_at(text, 10).bold);
    }

    #[test]
    fn a_hash_without_a_space_is_a_tag_not_a_heading() {
        let text = "#project later";
        assert!(!style_at(text, 2).bold);
        assert!(style_at(text, 2).tag);
        assert!(!style_at(text, 10).tag);
    }

    #[test]
    fn emphasis_strong_and_strike_mark_their_contents_only() {
        let text = "a **bold** and *it* and ~~gone~~";
        assert!(style_at(text, 5).bold);
        assert!(!style_at(text, 0).bold);
        assert!(style_at(text, 16).italic);
        assert!(style_at(text, 27).strike);
        assert!(style_at(text, 2).faint);
    }

    #[test]
    fn a_link_underlines_its_text_and_fades_its_target() {
        let text = "see [the note](Other.md) now";
        assert!(style_at(text, 6).underline);
        assert!(style_at(text, 20).faint);
        assert!(!style_at(text, 26).underline);
    }

    #[test]
    fn a_wikilink_is_underlined_whole() {
        let text = "x [[Plan|the plan]] y";
        assert!(style_at(text, 2).underline);
        assert!(style_at(text, 18).underline);
        assert!(!style_at(text, 20).underline);
    }

    #[test]
    fn front_matter_runs_to_its_closing_fence() {
        let text = "---\ntitle: x\n---\n# Real";
        assert!(style_at(text, 6).front_matter);
        assert!(!style_at(text, 18).front_matter);
        assert!(style_at(text, 21).bold);
    }

    #[test]
    fn inline_code_keeps_its_text_plain_and_its_ticks_faint() {
        let text = "use `**x**` now";
        assert!(style_at(text, 4).faint);
        assert!(!style_at(text, 5).bold);
        assert!(style_at(text, 10).faint);
    }

    #[test]
    fn fenced_code_shows_no_markup_between_its_fences() {
        let text = "```\n**x**\n```\nafter";
        assert!(style_at(text, 0).faint);
        assert!(!style_at(text, 5).bold);
        assert!(!style_at(text, 14).faint);
    }

    #[test]
    fn list_markers_are_faint_and_the_items_are_not() {
        let text = "- item\n1. two\n* star";
        assert!(style_at(text, 0).faint);
        assert!(!style_at(text, 2).faint);
        assert!(style_at(text, 7).faint);
        assert!(style_at(text, 14).faint);
    }

    #[test]
    fn styled_stretches_do_not_overlap_and_stay_in_order() {
        let text = "# A **b** `c`\n> quote #tag";
        let mut last = 0;
        for (range, _) in runs(text) {
            assert!(range.start >= last);
            assert!(range.start < range.end);
            last = range.end;
        }
    }
}
