//! The part of Markdown a knowledge base needs to understand: front matter
//! (`title`, `tags`, `aliases`), headings, `#tags`, wikilinks and relative
//! links. Rendering is the UI's job.

use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    /// 1-based.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawLink {
    /// As written, without the alias: `Note`, `folder/Note#Heading`, `pic.png`.
    pub target: String,
    /// The file part of `target` (before `#`), percent-decoded for Markdown links.
    pub path: String,
    pub display: Option<String>,
    pub embed: bool,
    /// `[[...]]` rather than `[text](url)`.
    pub wiki: bool,
    /// 1-based.
    pub line: usize,
    /// The line the link sits on, trimmed.
    pub context: String,
    /// Bytes of the file part in the source, as written.
    pub span: Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedNote {
    pub title: Option<String>,
    /// Without `#`, in order of first appearance, no duplicates.
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub headings: Vec<Heading>,
    pub links: Vec<RawLink>,
    /// Tables written in GFM form, outside code.
    pub tables: usize,
    /// Scalar front matter values by lowercased key (`type`, `status`, ...), the first item of a list.
    pub properties: BTreeMap<String, String>,
}

const CONTEXT_MAX: usize = 240;

pub fn parse(src: &str) -> ParsedNote {
    let mut note = ParsedNote::default();
    let (body_start, first_line) = front_matter(src, &mut note);

    let mut fence: Option<(char, usize)> = None;
    let mut offset = body_start;
    let mut previous = "";
    for (line_no, raw) in (first_line..).zip(src[body_start..].split_inclusive('\n')) {
        let line = raw.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_start();
        let fence_run = fence_marker(trimmed);
        match (fence, fence_run) {
            (None, Some(marker)) => fence = Some(marker),
            (Some((ch, len)), Some((c, l))) if c == ch && l >= len => fence = None,
            (Some(_), _) => {}
            (None, None) => {
                if let Some(heading) = heading(trimmed, line_no) {
                    note.headings.push(heading);
                }
                // A table's delimiter row sits under its header row, which has pipes too.
                if previous.contains('|') && is_table_delimiter(trimmed) {
                    note.tables += 1;
                }
                scan_line(line, line_no, offset, &mut note);
            }
        }
        previous = if fence.is_none() { line } else { "" };
        offset += raw.len();
    }
    note
}

/// The byte offset where the body starts and its 1-based line number.
fn front_matter(src: &str, note: &mut ParsedNote) -> (usize, usize) {
    let Some(rest) = src
        .strip_prefix("---\n")
        .or_else(|| src.strip_prefix("---\r\n"))
    else {
        return (0, 1);
    };
    let head = src.len() - rest.len();
    let mut offset = head;
    let mut lines = 1;
    let mut block: Vec<&str> = Vec::new();
    let mut closed = false;
    for raw in rest.split_inclusive('\n') {
        offset += raw.len();
        lines += 1;
        let line = raw.trim_end_matches(['\n', '\r']);
        if line == "---" || line == "..." {
            closed = true;
            break;
        }
        block.push(line);
    }
    if !closed {
        return (0, 1);
    }

    let mut i = 0;
    while i < block.len() {
        let line = block[i];
        i += 1;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.starts_with([' ', '\t', '-', '#']) {
            continue;
        }
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        let mut items: Vec<String> = Vec::new();
        if value.is_empty() {
            while i < block.len() {
                let Some(item) = block[i].trim_start().strip_prefix('-') else {
                    break;
                };
                items.push(unquote(item.trim()).to_string());
                i += 1;
            }
        } else if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            items.extend(inner.split(',').map(|s| unquote(s.trim()).to_string()));
        } else {
            items.push(unquote(value).to_string());
        }
        match key.as_str() {
            "title" => note.title = items.into_iter().next().filter(|t| !t.is_empty()),
            "tags" | "tag" => {
                for item in items {
                    for tag in item.split([',', ' ']) {
                        push_tag(&mut note.tags, tag.trim().trim_start_matches('#'));
                    }
                }
            }
            "aliases" | "alias" => {
                note.aliases
                    .extend(items.into_iter().filter(|a| !a.is_empty()));
            }
            _ => {
                if let Some(first) = items.into_iter().next().filter(|v| !v.is_empty()) {
                    note.properties.insert(key.clone(), first);
                }
            }
        }
    }
    (offset, lines + 1)
}

fn unquote(s: &str) -> &str {
    let s = s.trim();
    for q in ['"', '\''] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return &s[1..s.len() - 1];
        }
    }
    s
}

fn push_tag(tags: &mut Vec<String>, tag: &str) {
    let tag = tag.trim_matches('/');
    if is_tag(tag) && !tags.iter().any(|t| t == tag) {
        tags.push(tag.to_string());
    }
}

fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

fn is_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.chars().all(is_tag_char)
        && tag.chars().any(|c| !c.is_numeric() && c != '/')
}

/// `|---|:--:|`: a GFM table delimiter row.
fn is_table_delimiter(trimmed: &str) -> bool {
    trimmed.contains('|')
        && trimmed.contains('-')
        && trimmed
            .chars()
            .all(|c| matches!(c, '|' | ':' | '-' | ' ' | '\t'))
}

fn fence_marker(trimmed: &str) -> Option<(char, usize)> {
    let ch = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = trimmed.chars().take_while(|c| *c == ch).count();
    (len >= 3).then_some((ch, len))
}

fn heading(trimmed: &str, line: usize) -> Option<Heading> {
    let level = trimmed.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let text = trimmed[level..].strip_prefix([' ', '\t'])?;
    let text = text.trim().trim_end_matches('#').trim();
    (!text.is_empty()).then(|| Heading {
        level: level as u8,
        text: text.to_string(),
        line,
    })
}

/// The line a link stands on, as readable text.
fn context_of(line: &str) -> String {
    let line = crate::search::tidy(line, &[]);
    if line.len() <= CONTEXT_MAX {
        return line;
    }
    let mut end = CONTEXT_MAX;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &line[..end])
}

/// Links and tags of one line outside code fences. Slices only at ASCII
/// delimiters, so every index is a char boundary.
fn scan_line(line: &str, line_no: usize, offset: usize, note: &mut ParsedNote) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'`' => {
                let run = bytes[i..].iter().take_while(|b| **b == b'`').count();
                let fence = "`".repeat(run);
                i += run;
                if let Some(close) = line[i..].find(&fence) {
                    i += close + run;
                }
            }
            b'\\' => i += 2,
            b'[' if bytes.get(i + 1) == Some(&b'[') => {
                let Some(close) = line[i + 2..].find("]]") else {
                    i += 2;
                    continue;
                };
                let inner_start = i + 2;
                let inner = &line[inner_start..inner_start + close];
                let embed = i > 0 && bytes[i - 1] == b'!';
                if !inner.contains("[[") {
                    wiki_link(inner, inner_start, embed, line, line_no, offset, note);
                }
                i = inner_start + close + 2;
            }
            b'[' => {
                let embed = i > 0 && bytes[i - 1] == b'!';
                match markdown_link(line, i) {
                    Some((url_start, url_end, end)) => {
                        let text = &line[i + 1..url_start - 2];
                        md_link(text, url_start, url_end, embed, line, line_no, offset, note);
                        i = end;
                    }
                    None => i += 1,
                }
            }
            b'#' if i == 0 || bytes[i - 1].is_ascii_whitespace() => {
                let tag: String = line[i + 1..]
                    .chars()
                    .take_while(|c| is_tag_char(*c))
                    .collect();
                i += 1 + tag.len();
                push_tag(&mut note.tags, &tag);
            }
            _ => i += 1,
        }
    }
}

fn wiki_link(
    inner: &str,
    inner_start: usize,
    embed: bool,
    line: &str,
    line_no: usize,
    offset: usize,
    note: &mut ParsedNote,
) {
    let (target, display) = match inner.split_once('|') {
        Some((t, d)) => (t, Some(d.trim().to_string()).filter(|d| !d.is_empty())),
        None => (inner, None),
    };
    let file = target.split('#').next().unwrap_or("");
    let lead = file.len() - file.trim_start().len();
    let path = file.trim();
    if path.is_empty() {
        return;
    }
    let start = offset + inner_start + lead;
    note.links.push(RawLink {
        target: target.trim().to_string(),
        path: path.to_string(),
        display,
        embed,
        wiki: true,
        line: line_no,
        context: context_of(line),
        span: start..start + path.len(),
    });
}

/// For `[text](url)` starting at `open`: the byte range of `url` and the end
/// of the whole link.
fn markdown_link(line: &str, open: usize) -> Option<(usize, usize, usize)> {
    let close = open + 1 + line[open + 1..].find(']')?;
    if line.as_bytes().get(close + 1) != Some(&b'(') {
        return None;
    }
    let url_start = close + 2;
    let url_end = url_start + line[url_start..].find(')')?;
    Some((url_start, url_end, url_end + 1))
}

#[allow(clippy::too_many_arguments)]
fn md_link(
    text: &str,
    url_start: usize,
    url_end: usize,
    embed: bool,
    line: &str,
    line_no: usize,
    offset: usize,
    note: &mut ParsedNote,
) {
    let raw = &line[url_start..url_end];
    let lead = raw.len() - raw.trim_start().len();
    let mut url = raw.trim();
    let mut start = url_start + lead;
    if let Some(inner) = url.strip_prefix('<').and_then(|u| u.split('>').next()) {
        url = inner;
        start += 1;
    } else if let Some(space) = url.find([' ', '\t']) {
        url = &url[..space];
    }
    let file = url.split('#').next().unwrap_or("");
    if file.is_empty() || url.contains("://") || has_scheme(url) {
        return;
    }
    note.links.push(RawLink {
        target: percent_decode(url),
        path: percent_decode(file),
        display: Some(text.to_string()).filter(|t| !t.is_empty()),
        embed,
        wiki: false,
        line: line_no,
        context: context_of(line),
        span: offset + start..offset + start + file.len(),
    });
}

fn has_scheme(url: &str) -> bool {
    ["mailto:", "tel:", "data:", "javascript:", "obsidian:"]
        .iter()
        .any(|s| {
            url.get(..s.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(s))
        })
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let Some(byte) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Encode what a Markdown link destination cannot contain as-is.
pub fn encode_link_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '%' => out.push_str("%25"),
            '#' => out.push_str("%23"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_tags_title_aliases() {
        let note = parse("---\ntitle: \"My Note\"\ntags: [alpha, '#beta']\naliases:\n  - One\n  - Two\n---\n# H\n");
        assert_eq!(note.title.as_deref(), Some("My Note"));
        assert_eq!(note.tags, ["alpha", "beta"]);
        assert_eq!(note.aliases, ["One", "Two"]);
        assert_eq!(
            note.headings,
            [Heading {
                level: 1,
                text: "H".into(),
                line: 8
            }]
        );
    }

    #[test]
    fn unclosed_front_matter_is_body() {
        let note = parse("---\ntags: [a]\n# Real heading\n");
        assert!(note.tags.is_empty());
        assert_eq!(note.headings.len(), 1);
    }

    #[test]
    fn wikilinks_embeds_and_spans() {
        let src =
            "See [[Target Note|shown]] and ![[img/pic one.png]] and [[Other#Part]].\n[[#local]]";
        let note = parse(src);
        assert_eq!(note.links.len(), 3);
        let a = &note.links[0];
        assert_eq!(
            (a.path.as_str(), a.display.as_deref(), a.embed),
            ("Target Note", Some("shown"), false)
        );
        assert_eq!(&src[a.span.clone()], "Target Note");
        let b = &note.links[1];
        assert!(b.embed);
        assert_eq!(&src[b.span.clone()], "img/pic one.png");
        let c = &note.links[2];
        assert_eq!(
            (c.target.as_str(), c.path.as_str()),
            ("Other#Part", "Other")
        );
    }

    #[test]
    fn markdown_links_relative_only() {
        let src =
            "[a](notes/My%20Note.md#x) ![p](pic.png \"t\") [web](https://x.y) [m](mailto:a@b.c)";
        let note = parse(src);
        assert_eq!(note.links.len(), 2);
        assert_eq!(note.links[0].path, "notes/My Note.md");
        assert_eq!(&src[note.links[0].span.clone()], "notes/My%20Note.md");
        assert!(!note.links[0].wiki);
        assert!(note.links[1].embed);
        assert_eq!(note.links[1].path, "pic.png");
    }

    #[test]
    fn tags_skip_code_headings_and_numbers() {
        let note = parse("# Title #not\ntext #real and #nested/tag, `#code` #123\n```\n#fenced [[no]]\n```\nmid#word #ünï\n");
        assert_eq!(note.tags, ["not", "real", "nested/tag", "ünï"]);
        assert!(note.links.is_empty());
    }

    #[test]
    fn link_path_roundtrip() {
        assert_eq!(
            percent_decode(&encode_link_path("a b/(c)#1%.md")),
            "a b/(c)#1%.md"
        );
        assert_eq!(percent_decode("100%"), "100%");
    }
}
