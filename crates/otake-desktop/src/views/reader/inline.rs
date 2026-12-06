//! Inline text: the pieces of a paragraph, heading or table cell as one run of
//! text (see `passage`), with emphasis, link colours, and clicks on links, wikilinks
//! and tags. Embedded pictures and notes are blocks of their own, so text is split
//! around them.

use gpui_kit::prelude::*;
use gpui_kit::{div, px, AnyElement, Context, MouseButton, TextStyleRefinement};

use crate::markdown::{wiki_label, Inline, Link, Style};
use crate::theme;

use super::passage::{Click, Look, Runs, CHIP_SPACE};
use super::{Pass, Reader, ReaderEvent, Resolutions};

/// The resolved target of a link, if the workspace has it.
pub(super) fn hit<'a>(resolved: &'a Resolutions, target: &str) -> Option<&'a crate::api::Resolved> {
    resolved.get(target)?.as_ref()
}

/// Whether a link target is not in the workspace (and names a note).
fn unresolved(resolved: &Resolutions, target: &str) -> bool {
    hit(resolved, target).is_none() && !crate::markdown::link_base(target).is_empty()
}

/// The look of text with a markdown style: emphasis, strikethrough, and the
/// muted, struck-through text of a finished task.
fn look_of(style: Style, pass: &Pass) -> Look {
    Look {
        bold: style.bold,
        italic: style.italic,
        strike: style.strike || pass.done,
        color: pass.done.then_some(pass.palette.text_muted),
        ..Look::default()
    }
}

/// The text of a chip (a tag, inline code): a thin space on each side is its
/// padding. Copying leaves the thin spaces out (`passage::CHIP_SPACE`).
fn chip_text(text: &str) -> String {
    format!("{CHIP_SPACE}{text}{CHIP_SPACE}")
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
            return self.flow(inlines, pass);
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
                    column = column.child(self.flow(&inlines[start..index], pass));
                }
                column = column.child(block);
                start = index + 1;
            }
        }
        if start < inlines.len() {
            column = column.child(self.flow(&inlines[start..], pass));
        }
        column.into_any_element()
    }

    /// The text of a run of inline pieces, with its links and tags as spans.
    fn flow(&self, inlines: &[Inline], pass: &mut Pass) -> AnyElement {
        let mut runs = Runs::default();
        for inline in inlines {
            match inline {
                Inline::Text { text, style, link } => {
                    let (look, click) = self.link_look(link.as_ref(), style, pass);
                    let text = text.replace('\n', " ");
                    if style.code {
                        runs.push(&chip_text(&text), look, click);
                    } else {
                        runs.push(&text, look, click);
                    }
                }
                Inline::Wiki { target, alias } => {
                    let label = wiki_label(target, alias.as_deref());
                    let link = Link::Note(target.clone());
                    let (look, click) = self.link_look(Some(&link), &Style::default(), pass);
                    runs.push(&label, look, click);
                }
                Inline::Tag(name) => {
                    let look = Look {
                        background: Some(pass.palette.bg_tag),
                        ..Look::default()
                    };
                    let click = Click::Tag(name.clone());
                    runs.push(&chip_text(&format!("#{name}")), look, Some(click));
                }
                Inline::Break => runs.push("\n", Look::default(), None),
                Inline::RemoteImage { .. } | Inline::Embed { .. } => {}
            }
        }
        self.passage(runs, None, pass)
    }

    /// The look and click of a piece of text with an optional link: a link is
    /// coloured and underlined, one that names no note is faint, and code is mono.
    fn link_look(&self, link: Option<&Link>, style: &Style, pass: &Pass) -> (Look, Option<Click>) {
        let mut look = look_of(*style, pass);
        let click = link.map(|link| {
            let missing = match link {
                Link::Note(target) => unresolved(&pass.resolved, target),
                _ => false,
            };
            let (color, underline) = if missing {
                (pass.palette.text_faint, pass.palette.text_faint)
            } else {
                (pass.palette.text, pass.palette.link_underline)
            };
            look.color = Some(color);
            look.underline = Some(underline);
            Click::Link(link.clone(), pass.resolved.clone())
        });
        if style.code {
            look.mono = true;
            look.color = Some(pass.palette.code_inline);
            look.background = Some(pass.palette.bg_code_inline);
        }
        (look, click)
    }

    /// A tag as a chip: 20 px high, the tag colour, and a click that passes it on.
    /// Used where a tag sits in a row of its own, such as a property value.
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

    /// One word or label in a row of its own, with its link look and its click.
    /// Used for property values, which sit in rows of chips.
    pub(super) fn token(
        &self,
        text: &str,
        style: Style,
        link: Option<&Link>,
        pass: &mut Pass,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (look, click) = self.link_look(link, &style, pass);
        let mut runs = Runs::default();
        runs.push(text, look, None);
        let run = self.passage(runs, None, pass);
        match click {
            Some(Click::Link(link, resolved)) => {
                let id = pass.next_id();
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
            _ => run,
        }
    }

    /// Plain text that can be selected.
    pub(super) fn plain(&self, text: &str, pass: &mut Pass) -> AnyElement {
        let mut runs = Runs::default();
        runs.push(text, Look::default(), None);
        self.passage(runs, None, pass)
    }

    /// A run of text with a style applied to all of it (mono for code).
    pub(super) fn run(
        &self,
        text: &str,
        style: TextStyleRefinement,
        pass: &mut Pass,
    ) -> AnyElement {
        let mut runs = Runs::default();
        runs.push(text, Look::default(), None);
        self.passage(runs, Some(style), pass)
    }

    /// Text in the look `look`, selectable, clicked as a whole by the caller.
    pub(super) fn labelled(&self, text: &str, look: Look, pass: &mut Pass) -> AnyElement {
        let mut runs = Runs::default();
        runs.push(text, look, None);
        self.passage(runs, None, pass)
    }
}
