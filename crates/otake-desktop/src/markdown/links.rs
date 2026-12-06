//! Link targets as the web reads them: vault-relative paths, `Note#Heading`
//! targets and percent-encoded Markdown addresses.

/// True for a vault-relative link: no scheme, not absolute, not a fragment.
pub fn is_relative_link(href: &str) -> bool {
    !href.is_empty() && !href.starts_with('/') && !href.starts_with('#') && !has_scheme(href)
}

/// `^[a-z][a-z0-9+.-]*:` without the regex.
fn has_scheme(href: &str) -> bool {
    let mut bytes = href.bytes();
    if !matches!(bytes.next(), Some(first) if first.is_ascii_alphabetic()) {
        return false;
    }
    for byte in bytes {
        if byte == b':' {
            return true;
        }
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-')) {
            return false;
        }
    }
    false
}

/// Characters that `encodeURI` never escapes, so `decodeURI` keeps their
/// escapes too.
const RESERVED: &[u8] = b";/?:@&=+$,#";

/// `decodeURI`: escapes decode to their characters, except the reserved
/// ones. A malformed escape leaves the value as it is.
pub fn safe_decode(value: &str) -> String {
    if !value.contains('%') {
        return value.to_owned();
    }
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        let byte = bytes
            .get(at + 1..at + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        let Some(byte) = byte else {
            return value.to_owned();
        };
        if RESERVED.contains(&byte) {
            out.extend_from_slice(&bytes[at..at + 3]);
        } else {
            out.push(byte);
        }
        at += 3;
    }
    String::from_utf8(out).unwrap_or_else(|_| value.to_owned())
}

/// The note part of a link target: `Note#Heading` gives `Note`, and
/// `#Heading` gives the empty string (the current note).
pub fn link_base(target: &str) -> &str {
    let base = target.split('#').next().unwrap_or(target);
    base.trim()
}

/// The text of a wikilink: its alias, or its target with `#` shown as ` > `.
pub fn wiki_label(target: &str, alias: Option<&str>) -> String {
    match alias {
        Some(alias) => alias.to_owned(),
        None => target.replacen('#', " > ", 1),
    }
}

/// The last part of a path, with its folder removed.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The title of a note: its file name without `.md`.
pub fn note_title(path: &str) -> &str {
    let name = file_name(path);
    match name.len().checked_sub(3) {
        Some(cut) if name.is_char_boundary(cut) && name[cut..].eq_ignore_ascii_case(".md") => {
            &name[..cut]
        }
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_links_have_no_scheme_and_are_not_absolute_or_fragments() {
        assert!(is_relative_link("Returns policy.md"));
        assert!(is_relative_link("notes/a.md"));
        assert!(!is_relative_link("https://example.com"));
        assert!(!is_relative_link("mailto:someone@example.com"));
        assert!(!is_relative_link("/abs/path"));
        assert!(!is_relative_link("#heading"));
        assert!(!is_relative_link(""));
    }

    #[test]
    fn safe_decode_keeps_reserved_escapes() {
        assert_eq!(safe_decode("Returns%20policy.md"), "Returns policy.md");
        assert_eq!(safe_decode("a%23b"), "a%23b");
        assert_eq!(safe_decode("100%"), "100%");
        assert_eq!(safe_decode("caf%C3%A9.md"), "café.md");
    }

    #[test]
    fn link_base_drops_the_heading() {
        assert_eq!(link_base("Order to delivery#Rollout"), "Order to delivery");
        assert_eq!(link_base("#Rollout"), "");
        assert_eq!(link_base(" Note "), "Note");
    }

    #[test]
    fn wiki_label_shows_heading_as_breadcrumb() {
        assert_eq!(wiki_label("Note", None), "Note");
        assert_eq!(wiki_label("Note#Part", None), "Note > Part");
        assert_eq!(wiki_label("Note", Some("Alias")), "Alias");
    }

    #[test]
    fn note_title_drops_folder_and_extension() {
        assert_eq!(
            note_title("Processes/Order to delivery.md"),
            "Order to delivery"
        );
        assert_eq!(note_title("Image.PNG"), "Image.PNG");
    }
}
