//! Inline text: runs of text that can be selected, emphasis and link colours as
//! highlights, and the pieces that are clicked (links, wikilinks, tags) as
//! elements of their own, so that text wraps around them the way a line does.

use gpui_kit::base::SelectableText;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AnyElement, Context, FontStyle, FontWeight, HighlightStyle, MouseButton,
    StrikethroughStyle, TextStyleRefinement, UnderlineStyle,
};

use crate::markdown::{wiki_label, Inline, Link, Style};
use crate::theme;

use super::blocks::mono_style;
use super::{Pass, Reader, ReaderEvent, Resolutions, RUN_JOIN};

/// The resolved target of a link, if the workspace has it.
pub(super) fn hit<'a>(resolved: &'a Resolutions, target: &str) -> Option<&'a crate::api::Resolved> {
    resolved.get(target)?.as_ref()
}

/// The highlight for emphasis, strikethrough and a finished task; None when
/// the text is plain.
fn highlight(style: Style, pass: &Pass) -> Option<HighlightStyle> {
    let mut highlight = HighlightStyle::default();
    let mut any = false;
    if style.bold {
        highlight.font_weight = Some(FontWeight::SEMIBOLD);
        any = true;
    }
    if style.italic {
        highlight.font_style = Some(FontStyle::Italic);
        any = true;
    }
    if style.strike || pass.done {
        highlight.strikethrough = Some(StrikethroughStyle {
            thickness: px(1.),
            color: None,
        });
        any = true;
    }
    if pass.done {
        highlight.color = Some(pass.palette.text_muted);
    }
    any.then_some(highlight)
}

/// Splits text after each space, as a line would wrap it: each word keeps its
/// trailing space. A line break in the source is a space in the page.
fn words(text: &str) -> Vec<String> {
    text.replace('\n', " ")
        .split_inclusive(' ')
        .map(str::to_owned)
        .collect()
}

/// Whether the pieces can be one run of text: no links, tags or code blocks
/// of their own.
fn is_flat(inlines: &[Inline]) -> bool {
    inlines.iter().all(|inline| match inline {
        Inline::Text { link, style, .. } => link.is_none() && !style.code,
        Inline::Break => true,
        _ => false,
    })
}

impl Reader {
    /// The inline pieces of a paragraph, heading or table cell. Embedded
    /// pictures and notes are blocks of their own, so text is split around them.
    pub(super) fn inlines(
        &self,
        inlines: &[Inline],
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let embeds = inlines
            .iter()
            .any(|inline| matches!(inline, Inline::Embed { .. } | Inline::RemoteImage { .. }));
        if !embeds {
            return self.flow(inlines, pass, cx);
        }
        let mut column = div().flex().flex_col().w_full();
        let mut start = 0;
        for (index, inline) in inlines.iter().enumerate() {
            let block = match inline {
                Inline::Embed { target, alias, alt } => {
                    Some(self.embed(target, alias.as_deref(), alt.as_deref(), pass, cx))
                }
                Inline::RemoteImage { src, alt } => Some(self.picture(src, None, alt, pass)),
                _ => None,
            };
            if let Some(block) = block {
                if start < index {
                    column = column.child(self.flow(&inlines[start..index], pass, cx));
                }
                column = column.child(block);
                start = index + 1;
            }
        }
        if start < inlines.len() {
            column = column.child(self.flow(&inlines[start..], pass, cx));
        }
        column.into_any_element()
    }

    /// Inline pieces on lines: one run of text when nothing in it is clicked,
    /// otherwise a row of words and pieces that wraps.
    fn flow(&self, inlines: &[Inline], pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        if is_flat(inlines) {
            return self.flat(inlines, pass);
        }
        let mut row = div().flex().flex_wrap().items_center().w_full();
        let outer = pass.row_runs.replace(0);
        for inline in inlines {
            row = row.children(self.piece(inline, pass, cx));
        }
        pass.row_runs = outer;
        row.into_any_element()
    }

    /// The text of flat pieces as one selectable run, with its highlights.
    fn flat(&self, inlines: &[Inline], pass: &mut Pass) -> AnyElement {
        let mut text = String::new();
        let mut highlights = Vec::new();
        for inline in inlines {
            match inline {
                Inline::Text {
                    text: piece, style, ..
                } => {
                    let start = text.len();
                    text.push_str(&piece.replace('\n', " "));
                    if let Some(highlight) = highlight(*style, pass) {
                        if text.len() > start {
                            highlights.push((start..text.len(), highlight));
                        }
                    }
                }
                Inline::Break => text.push('\n'),
                _ => {}
            }
        }
        self.run_with(text, TextStyleRefinement::default(), highlights, pass)
    }

    /// The pieces of a line that is not flat: words, clicked links and tags.
    fn piece(&self, inline: &Inline, pass: &mut Pass, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match inline {
            Inline::Text { text, style, link } => {
                let link = link.as_ref().map(|link| {
                    let unresolved = match link {
                        Link::Note(target) => {
                            hit(&pass.resolved, target).is_none()
                                && !crate::markdown::link_base(target).is_empty()
                        }
                        _ => false,
                    };
                    (link, unresolved)
                });
                // Code is one piece: its inner spaces do not split it into chips.
                let pieces = if style.code {
                    vec![text.replace('\n', " ")]
                } else {
                    words(text)
                };
                pieces
                    .into_iter()
                    .map(|word| self.token(&word, *style, link, pass, cx))
                    .collect()
            }
            Inline::Wiki { target, alias } => {
                let label = wiki_label(target, alias.as_deref());
                let link = Link::Note(target.clone());
                let unresolved = hit(&pass.resolved, target).is_none()
                    && !crate::markdown::link_base(target).is_empty();
                vec![self.token(
                    &label,
                    Style::default(),
                    Some((&link, unresolved)),
                    pass,
                    cx,
                )]
            }
            Inline::Tag(name) => vec![self.tag(name, pass, cx)],
            Inline::Break => vec![div().w_full().h(px(0.)).into_any_element()],
            Inline::RemoteImage { .. } | Inline::Embed { .. } => Vec::new(),
        }
    }

    /// One word or label: its emphasis, its link look, and its click.
    pub(super) fn token(
        &self,
        text: &str,
        style: Style,
        link: Option<(&Link, bool)>,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = pass.palette.clone();
        let mut highlight = highlight(style, pass).unwrap_or_default();
        if let Some((_, unresolved)) = link {
            let (color, underline) = if unresolved {
                (palette.text_faint, palette.text_faint)
            } else {
                (palette.text, palette.link_underline)
            };
            highlight.color = Some(color);
            highlight.underline = Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(underline),
                wavy: false,
            });
        }
        if style.code {
            highlight.color = Some(palette.code_inline);
        }
        let highlights = if text.is_empty() {
            Vec::new()
        } else {
            vec![(0..text.len(), highlight)]
        };
        let mut run = self.run_with(
            text.to_owned(),
            if style.code {
                mono_style(px(13.6), px(20.))
            } else {
                TextStyleRefinement::default()
            },
            highlights,
            pass,
        );
        if style.code {
            run = div()
                .px(px(5.44))
                .h(px(20.))
                .rounded(theme::RADIUS_SM)
                .bg(palette.bg_code_inline)
                .child(run)
                .into_any_element();
        }
        match link {
            Some((link, _)) => {
                let id = pass.next_id();
                let link = link.clone();
                let resolved = pass.resolved.clone();
                div()
                    .id(id)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.follow(&link, &resolved, cx);
                    }))
                    .child(run)
                    .into_any_element()
            }
            None => run,
        }
    }

    /// A tag as a chip: 20 px high, the tag colour, and a click that passes it on.
    pub(super) fn tag(&self, name: &str, pass: &mut Pass, cx: &mut Context<Self>) -> AnyElement {
        let id = pass.next_id();
        let name = name.to_owned();
        let label = self.plain(&format!("#{name}"), pass);
        div()
            .id(id)
            .h(px(20.))
            .px(px(6.))
            .rounded(theme::RADIUS_SM)
            .bg(pass.palette.bg_tag)
            .flex()
            .items_center()
            .text_size(theme::TEXT_UI)
            .line_height(px(20.))
            .whitespace_nowrap()
            .text_color(pass.palette.text)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(ReaderEvent::Tag(name.clone()));
            }))
            .child(label)
            .into_any_element()
    }

    /// Plain text that can be selected.
    pub(super) fn plain(&self, text: &str, pass: &mut Pass) -> AnyElement {
        self.run_with(
            text.to_owned(),
            TextStyleRefinement::default(),
            Vec::new(),
            pass,
        )
    }

    /// A run of text with a style applied to all of it (mono for code).
    pub(super) fn run(
        &self,
        text: &str,
        style: TextStyleRefinement,
        pass: &mut Pass,
    ) -> AnyElement {
        self.run_with(text.to_owned(), style, Vec::new(), pass)
    }

    pub(super) fn run_with(
        &self,
        text: String,
        style: TextStyleRefinement,
        highlights: Vec<(std::ops::Range<usize>, HighlightStyle)>,
        pass: &mut Pass,
    ) -> AnyElement {
        let id = pass.next_id();
        let order = pass.next_order();
        // A selection does not paint the space at the very end of a run; the mark after
        // it lets the selection cover the space. Copying drops the mark (see `joined`).
        let text = if text.ends_with(' ') {
            format!("{text}{RUN_JOIN}")
        } else {
            text
        };
        // A run that goes on in the row of the one before it says so, for copying.
        let continues = pass.row_runs.as_mut().is_some_and(|runs| {
            *runs += 1;
            *runs > 1
        });
        let (text, highlights) = if continues {
            let shift = RUN_JOIN.len_utf8();
            (
                format!("{RUN_JOIN}{text}"),
                highlights
                    .into_iter()
                    .map(|(range, style)| (range.start + shift..range.end + shift, style))
                    .collect(),
            )
        } else {
            (text, highlights)
        };
        // Each run is a participant of its own in the window's selection (a
        // handle holds one run); the order makes a selection across runs read
        // and copy in the order of the note.
        SelectableText::new(id, text)
            .document_order(order)
            .text_style(style)
            .highlights(highlights)
            .into_any_element()
    }
}
