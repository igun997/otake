//! Sites as people name them in settings: a host name, or `*.example.com` for every host
//! below one.

use crate::{Error, Result};

/// A site in the form it is kept in: lower case, no scheme, port or path. A whole address
/// pasted from a browser is taken for its host.
pub fn clean(site: &str) -> Result<String> {
    let site = site.trim().to_ascii_lowercase();
    let site = site
        .strip_prefix("https://")
        .or_else(|| site.strip_prefix("http://"))
        .unwrap_or(&site);
    let site = site.split(['/', ':']).next().unwrap_or_default();
    let name = site.strip_prefix("*.").unwrap_or(site);
    let label = |text: &&str| {
        !text.is_empty()
            && text.len() <= 63
            && !text.starts_with('-')
            && !text.ends_with('-')
            && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    let labels: Vec<&str> = name.split('.').collect();
    // A pattern needs two labels after the star: `*.com` would be every company there is.
    let enough = !site.starts_with("*.") || labels.len() >= 2;
    if name.is_empty() || name.len() > 253 || !enough || !labels.iter().all(label) {
        return Err(Error::invalid(format!(
            "`{site}` is not a site: write a host name such as app.example.com, or *.example.com for every host below it"
        )));
    }
    Ok(site.to_owned())
}

/// A list of sites, each cleaned, without blanks and repeats.
pub fn clean_all(sites: &[String]) -> Result<Vec<String>> {
    let mut cleaned = Vec::new();
    for site in sites.iter().filter(|site| !site.trim().is_empty()) {
        let site = clean(site)?;
        if !cleaned.contains(&site) {
            cleaned.push(site);
        }
    }
    Ok(cleaned)
}

/// Whether `host` is one of `sites`.
pub fn allows(sites: &[String], host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    sites.iter().any(|site| match site.strip_prefix("*.") {
        Some(parent) => host
            .strip_suffix(parent)
            .is_some_and(|rest| rest.ends_with('.') && rest.len() > 1),
        None => *site == host,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_a_host_or_every_host_below_one() {
        assert_eq!(
            clean(" https://App.Example.com:8443/login ").expect("a host"),
            "app.example.com"
        );
        assert_eq!(clean("*.example.com").expect("a pattern"), "*.example.com");
        assert_eq!(clean("intranet").expect("one label"), "intranet");
        for bad in ["", "*", "*.com", "a b.com", "-a.com", "exa_mple.com"] {
            assert!(clean(bad).is_err(), "{bad}");
        }
        let sites = clean_all(&[
            "A.example.com".into(),
            " ".into(),
            "a.example.com".into(),
            "*.b.example.com".into(),
        ])
        .expect("cleaned");
        assert_eq!(sites, ["a.example.com", "*.b.example.com"]);
        assert!(allows(&sites, "A.example.com") && allows(&sites, "x.y.b.example.com"));
        assert!(!allows(&sites, "b.example.com") && !allows(&sites, "a.example.com.evil.net"));
        assert!(!allows(&sites, "evilb.example.com"));
    }
}
