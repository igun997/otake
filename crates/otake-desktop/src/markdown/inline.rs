//! The text rules of the web's markdown-it plugins: `[[wikilinks]]`,
//! `![[embeds]]` and `#tags`, found inside the text of a paragraph.

use super::{Inline, Link, Style};

/// Splits `text` into text runs and Obsidian pieces, appending to `out`.
/// `before` is the character that comes before the text in its paragraph
/// (`None` at its start): a tag needs a space or an opening bracket before it.
pub fn scan(
    text: &str,
    before: Option<char>,
    style: Style,
    link: Option<&Link>,
    out: &mut Vec<Inline>,
) {
    let mut plain = String::new();
    let mut previous = before;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(wiki) = wiki_at(rest) {
            flush(&mut plain, style, link, out);
            out.push(wiki.piece);
            at += wiki.len;
            previous = Some(']');
            continue;
        }
        let Some(c) = rest.chars().next() else {
            break;
        };
        if c == '#' && may_start_tag(previous) {
            if let Some((len, name)) = tag_at(rest) {
                flush(&mut plain, style, link, out);
                previous = name.chars().last();
                out.push(Inline::Tag(name.to_owned()));
                at += len;
                continue;
            }
        }
        plain.push(c);
        previous = Some(c);
        at += c.len_utf8();
    }
    flush(&mut plain, style, link, out);
}

fn flush(plain: &mut String, style: Style, link: Option<&Link>, out: &mut Vec<Inline>) {
    if !plain.is_empty() {
        out.push(Inline::Text {
            text: std::mem::take(plain),
            style,
            link: link.cloned(),
        });
    }
}

/// A tag starts a word: after a space, an opening bracket or a comma, or at
/// the start of the paragraph.
fn may_start_tag(before: Option<char>) -> bool {
    match before {
        None => true,
        Some(c) => c.is_whitespace() || matches!(c, '(' | '[' | '{' | ',' | ';'),
    }
}

struct Wiki {
    len: usize,
    piece: Inline,
}

/// `[[inner]]` or `![[inner]]` at the start of `rest`. The inner text has no
/// brackets and no line break, and names a target.
fn wiki_at(rest: &str) -> Option<Wiki> {
    let (embed, body) = match rest.strip_prefix('!') {
        Some(body) => (true, body),
        None => (false, rest),
    };
    let inner_start = body.strip_prefix("[[")?;
    let mut end = None;
    for (index, c) in inner_start.char_indices() {
        match c {
            '\n' | '[' => return None,
            ']' => {
                if inner_start[index + 1..].starts_with(']') {
                    end = Some(index);
                }
                break;
            }
            _ => {}
        }
    }
    let end = end?;
    let inner = &inner_start[..end];
    let (target, alias) = match inner.split_once('|') {
        Some((target, alias)) => (target.trim(), Some(alias.trim().to_owned())),
        None => (inner.trim(), None),
    };
    if target.is_empty() {
        return None;
    }
    let target = target.to_owned();
    let piece = if embed {
        Inline::Embed {
            target,
            alias,
            alt: None,
        }
    } else {
        Inline::Wiki { target, alias }
    };
    Some(Wiki {
        len: usize::from(embed) + 2 + end + 2,
        piece,
    })
}

/// `#name` at the start of `rest`: letters, digits, `_`, `-` and `/`, and at
/// least one letter or one of `_`, `-`, `/` among them.
fn tag_at(rest: &str) -> Option<(usize, &str)> {
    let body = rest.strip_prefix('#')?;
    let end = body
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/')))
        .unwrap_or(body.len());
    let name = &body[..end];
    if !name
        .chars()
        .any(|c| c.is_alphabetic() || matches!(c, '_' | '-' | '/'))
    {
        return None;
    }
    Some((1 + end, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> Vec<Inline> {
        let mut out = Vec::new();
        scan(text, None, Style::default(), None, &mut out);
        out
    }

    fn wiki(target: &str, alias: Option<&str>) -> Inline {
        Inline::Wiki {
            target: target.to_owned(),
            alias: alias.map(str::to_owned),
        }
    }

    fn text(value: &str) -> Inline {
        Inline::plain(value)
    }

    #[test]
    fn wikilinks_keep_their_target_heading_and_alias() {
        assert_eq!(
            run("See [[Returns policy]] and [[Note|Shown]]."),
            vec![
                text("See "),
                wiki("Returns policy", None),
                text(" and "),
                wiki("Note", Some("Shown")),
                text("."),
            ]
        );
        assert_eq!(run("[[Note#Part]]"), vec![wiki("Note#Part", None)]);
    }

    #[test]
    fn embeds_are_wikilinks_with_a_bang() {
        assert_eq!(
            run("![[photo.png|300]]"),
            vec![Inline::Embed {
                target: "photo.png".to_owned(),
                alias: Some("300".to_owned()),
                alt: None,
            }]
        );
    }

    #[test]
    fn malformed_wikilinks_stay_text() {
        assert_eq!(run("[[]]"), vec![text("[[]]")]);
        assert_eq!(run("[[a]b]]"), vec![text("[[a]b]]")]);
        assert_eq!(run("[[a\nb]]"), vec![text("[[a\nb]]")]);
        assert_eq!(run("[[ | x]]"), vec![text("[[ | x]]")]);
    }

    #[test]
    fn tags_need_a_word_start_and_a_letter() {
        assert_eq!(
            run("#process and #a/b"),
            vec![
                Inline::Tag("process".to_owned()),
                text(" and "),
                Inline::Tag("a/b".to_owned()),
            ]
        );
        assert_eq!(run("a#b"), vec![text("a#b")]);
        assert_eq!(run("#123"), vec![text("#123")]);
        assert_eq!(
            run("(#x)"),
            vec![text("("), Inline::Tag("x".to_owned()), text(")")]
        );
    }

    #[test]
    fn a_tag_after_a_formatting_mark_is_not_a_tag() {
        let mut out = Vec::new();
        scan("#tag", Some('*'), Style::default(), None, &mut out);
        assert_eq!(out, vec![text("#tag")]);
    }
}
