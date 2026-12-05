//! Plain text matching: the built-in adapter's search, the fallback while a
//! real adapter is not ready, and snippets for hits that come without one.

const SNIPPET_BEFORE: usize = 60;
const SNIPPET_AFTER: usize = 160;

/// Lowercased words of a query.
pub fn terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

/// Score a document against `terms` (all must appear in the title or the
/// content). Title matches weigh more; `None` when a term is missing.
pub fn score(terms: &[String], title: &str, content: &str) -> Option<f32> {
    if terms.is_empty() {
        return None;
    }
    let title = title.to_lowercase();
    let content = content.to_lowercase();
    let mut total = 0.0f32;
    for term in terms {
        let in_title = title.matches(term.as_str()).count();
        let in_content = content.matches(term.as_str()).count();
        if in_title + in_content == 0 {
            return None;
        }
        total += in_title as f32 * 5.0 + (in_content as f32).min(20.0);
    }
    // Squash into 0..1 so scores look like the adapters' relevance scores.
    Some(total / (total + 10.0))
}

/// A stretch of `content` around the first term that occurs in it, on one
/// line of whitespace; the start of the content when none does.
pub fn snippet(terms: &[String], content: &str) -> String {
    let lower = content.to_lowercase();
    // Lowercasing can change byte lengths; fall back to the start then.
    let hit = terms
        .iter()
        .filter_map(|t| lower.find(t.as_str()))
        .min()
        .filter(|_| lower.len() == content.len())
        .unwrap_or(0);
    let mut start = hit.saturating_sub(SNIPPET_BEFORE);
    while !content.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (hit + SNIPPET_AFTER).min(content.len());
    while !content.is_char_boundary(end) {
        end += 1;
    }
    let body = content[start..end]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match (start > 0, end < content.len()) {
        (true, true) => format!("…{body}…"),
        (true, false) => format!("…{body}"),
        (false, true) => format!("{body}…"),
        (false, false) => body,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_terms_required_title_weighs_more() {
        let t = terms("Deploy staging");
        assert!(score(&t, "x", "we deploy to production").is_none());
        let body = score(&t, "x", "deploy to staging").unwrap();
        let title = score(&t, "Deploy staging", "nothing").unwrap();
        assert!(title > body);
        assert!(score(&[], "a", "b").is_none());
    }

    #[test]
    fn snippet_surrounds_hit_on_char_boundaries() {
        let content = format!("{}needle ünïcödé {}", "é".repeat(200), "z".repeat(400));
        let s = snippet(&terms("needle"), &content);
        assert!(s.contains("needle") && s.starts_with('…') && s.ends_with('…'));
        assert_eq!(snippet(&terms("absent"), "short text"), "short text");
    }
}
