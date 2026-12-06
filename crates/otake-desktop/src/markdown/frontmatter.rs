//! Front matter: the `---` block at the top of a note, read as the flat
//! key/value pairs that the reader shows as properties. The subset of YAML
//! is the one `web/src/lib/markdown/frontmatter.ts` reads.

/// One key of the front matter. `list` marks a sequence of values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub key: String,
    pub values: Vec<String>,
    pub list: bool,
}

/// The front matter of a note and the body after it.
pub struct Split<'a> {
    pub properties: Option<Vec<Property>>,
    pub body: &'a str,
    /// The number of lines before the body (the front matter and its delimiters).
    pub body_line: usize,
}

/// Separates a leading `---` block from the Markdown body.
pub fn split(content: &str) -> Split<'_> {
    let none = Split {
        properties: None,
        body: content,
        body_line: 0,
    };
    if !content.starts_with("---") {
        return none;
    }
    let lines: Vec<&str> = content.split('\n').collect();
    if lines[0].trim_end() != "---" {
        return none;
    }
    let Some(end) = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, line)| line.trim_end() == "---")
        .map(|(index, _)| index)
    else {
        return none;
    };
    let consumed: usize = lines[..=end].iter().map(|line| line.len() + 1).sum();
    Split {
        properties: Some(parse_subset(&lines[1..end])),
        body: &content[consumed.min(content.len())..],
        body_line: end + 1,
    }
}

/// Reads `key: value`, `key: [a, b]` and `- item` lines.
fn parse_subset(lines: &[&str]) -> Vec<Property> {
    let mut out: Vec<Property> = Vec::new();
    for raw in lines {
        if raw.trim().is_empty() || raw.trim_start().starts_with('#') {
            continue;
        }
        if let Some(item) = raw.trim_start().strip_prefix("- ") {
            if let Some(current) = out.last_mut() {
                current.values.push(unquote(item));
                current.list = true;
                continue;
            }
        }
        let Some((key, value)) = key_value(raw) else {
            continue;
        };
        let value = value.trim();
        let mut current = Property {
            key: key.trim().to_owned(),
            values: Vec::new(),
            list: false,
        };
        // `[[target]]` is a wikilink, not a bracket list.
        if value.starts_with('[') && value.ends_with(']') && !value.starts_with("[[") {
            current.list = true;
            current.values = value[1..value.len() - 1]
                .split(',')
                .map(unquote)
                .filter(|value| !value.is_empty())
                .collect();
        } else if !value.is_empty() {
            current.values.push(unquote(value));
        }
        out.push(current);
    }
    out
}

/// `^([^\s#][^:]*):(.*)$`: a key that starts with a visible, non-`#` character.
fn key_value(line: &str) -> Option<(&str, &str)> {
    let first = line.chars().next()?;
    if first.is_whitespace() || first == '#' {
        return None;
    }
    let colon = line.find(':')?;
    Some((&line[..colon], &line[colon + 1..]))
}

/// Removes one pair of matching quotes around a value.
fn unquote(value: &str) -> String {
    let value = value.trim();
    let quoted = value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')));
    if quoted {
        value[1..value.len() - 1].to_owned()
    } else {
        value.to_owned()
    }
}

/// The type a property is shown as, read from its key and its first value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyKind {
    Text,
    Date,
    List,
    Link,
    Number,
    Checkbox,
}

pub fn kind_of(property: &Property) -> PropertyKind {
    if property.key.eq_ignore_ascii_case("tags") || property.list {
        return PropertyKind::List;
    }
    let value = property.values.first().map_or("", String::as_str);
    if wiki_value(value).is_some() || is_url(value) {
        PropertyKind::Link
    } else if is_date(value) {
        PropertyKind::Date
    } else if value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false") {
        PropertyKind::Checkbox
    } else if is_number(value) {
        PropertyKind::Number
    } else {
        PropertyKind::Text
    }
}

/// `[[target]]` or `[[target|alias]]` as a whole value: its target and alias.
pub fn wiki_value(value: &str) -> Option<(String, Option<String>)> {
    let inner = value.trim().strip_prefix("[[")?.strip_suffix("]]")?;
    if inner.is_empty() || inner.contains(['[', ']', '\n']) {
        return None;
    }
    let (target, alias) = match inner.split_once('|') {
        Some((target, alias)) => (target.trim(), alias.trim()),
        None => (inner.trim(), ""),
    };
    if target.is_empty() {
        return None;
    }
    let alias = (!alias.is_empty()).then(|| alias.to_owned());
    Some((target.to_owned(), alias))
}

/// `^[a-z][a-z0-9+.-]*:\/\/\S+$`, case-insensitive.
pub fn is_url(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    let mut chars = scheme.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        && !rest.is_empty()
        && !rest.contains(char::is_whitespace)
}

/// `^\d{4}-\d{2}-\d{2}([T ][\d:.+Z-]*)?$`.
fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    let day = match bytes.get(..10) {
        Some(day) => day,
        None => return false,
    };
    let shape_ok = day.iter().enumerate().all(|(index, byte)| match index {
        4 | 7 => *byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    if !shape_ok {
        return false;
    }
    let rest = &bytes[10..];
    rest.is_empty()
        || (matches!(rest[0], b'T' | b' ')
            && rest[1..]
                .iter()
                .all(|b| b.is_ascii_digit() || matches!(b, b':' | b'.' | b'+' | b'Z' | b'-')))
}

/// `^[-+]?\d+(\.\d+)?$`.
fn is_number(value: &str) -> bool {
    let body = value.strip_prefix(['-', '+']).unwrap_or(value);
    let mut parts = body.splitn(2, '.');
    let whole = parts.next().unwrap_or("");
    let fraction = parts.next();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits(whole) && fraction.is_none_or(digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn property(key: &str, values: &[&str], list: bool) -> Property {
        Property {
            key: key.to_owned(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
            list,
        }
    }

    #[test]
    fn splits_the_block_from_the_body_and_counts_its_lines() {
        let split = split("---\nowner: Logistics\n---\n# Title\nBody\n");
        assert_eq!(split.body, "# Title\nBody\n");
        assert_eq!(split.body_line, 3);
        assert_eq!(
            split.properties,
            Some(vec![property("owner", &["Logistics"], false)])
        );
    }

    #[test]
    fn a_note_without_a_closed_block_has_no_properties() {
        let split = split("---\nowner: Logistics\n# Title\n");
        assert!(split.properties.is_none());
        assert_eq!(split.body, "---\nowner: Logistics\n# Title\n");
        assert_eq!(split.body_line, 0);
    }

    #[test]
    fn reads_bracket_lists_quotes_and_dash_items() {
        let split = split("---\ntags: [process, logistics]\nrelated: \"[[Returns policy]]\"\naliases:\n  - One\n  - 'Two'\n---\n");
        let properties = split.properties.expect("front matter");
        assert_eq!(
            properties,
            vec![
                property("tags", &["process", "logistics"], true),
                property("related", &["[[Returns policy]]"], false),
                property("aliases", &["One", "Two"], true),
            ]
        );
    }

    #[test]
    fn wiki_values_have_a_target_and_an_optional_alias() {
        assert_eq!(
            wiki_value("[[Returns policy]]"),
            Some(("Returns policy".to_owned(), None))
        );
        assert_eq!(
            wiki_value("[[Note | Shown]]"),
            Some(("Note".to_owned(), Some("Shown".to_owned())))
        );
        assert_eq!(wiki_value("[[]]"), None);
        assert_eq!(wiki_value("[[a]b]]"), None);
    }

    #[test]
    fn property_kinds_follow_the_web_rules() {
        let kind = |key: &str, value: &str| kind_of(&property(key, &[value], false));
        assert_eq!(kind("owner", "Logistics"), PropertyKind::Text);
        assert_eq!(kind("updated", "2026-12-01"), PropertyKind::Date);
        assert_eq!(kind("updated", "2026-12-01T10:30:00Z"), PropertyKind::Date);
        assert_eq!(kind("done", "TRUE"), PropertyKind::Checkbox);
        assert_eq!(kind("count", "-3.5"), PropertyKind::Number);
        assert_eq!(kind("site", "https://example.com/a"), PropertyKind::Link);
        assert_eq!(kind("related", "[[Note]]"), PropertyKind::Link);
        assert_eq!(kind("tags", "x"), PropertyKind::List);
        assert_eq!(kind("keys", "x"), PropertyKind::Text);
    }
}
