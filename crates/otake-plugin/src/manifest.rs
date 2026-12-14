//! The manifest of a plugin, `plugin.toml`: who it is, which Otake it runs on, what it asks
//! to be allowed, what it provides, and the sign-in and settings it needs. Nothing of a plugin
//! runs before its manifest was read and found sound.

use std::collections::{BTreeMap, BTreeSet};

use otake_core::{Error, Result};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

/// The version of the protocol between Otake and a plugin that this Otake speaks.
pub const API: u32 = 1;

/// How a plugin is run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A WebAssembly module in the sandbox.
    #[default]
    Wasm,
    /// A program of its own, with the rights of the person who runs Otake. Only for plugins
    /// an admin marked trusted.
    Native,
}

/// What a plugin asks to be allowed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    /// The hosts it may talk to: exact names, or `*.example.com` for every name below one.
    #[serde(default)]
    pub network: Vec<String>,
    /// The folders a workspace hands to it, and nothing else of the workspace.
    #[serde(default)]
    pub files: bool,
    /// The workspace's chat endpoint, asked with the workspace's key, which the plugin never
    /// holds: for a plugin that makes something with the model the workspace already pays for.
    #[serde(default)]
    pub model: bool,
}

impl Permissions {
    /// Whether `host` is one the plugin may talk to.
    pub fn allows_host(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.network
            .iter()
            .any(|allowed| match allowed.strip_prefix("*.") {
                Some(parent) => host
                    .strip_suffix(parent)
                    .is_some_and(|rest| rest.ends_with('.') && rest.len() > 1),
                None => *allowed == host,
            })
    }
}

/// The extension points a plugin fills.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provides {
    #[serde(default)]
    pub connector: bool,
    #[serde(default)]
    pub tools: bool,
    /// The file extensions it reads, lower case, without the dot.
    #[serde(default)]
    pub processors: Vec<String>,
    #[serde(default)]
    pub views: bool,
    /// It brings an agent of its own, which Otake runs with the workspace's chat model.
    #[serde(default)]
    pub agent: bool,
}

/// A sign-in that Otake runs for the plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Auth {
    #[serde(default)]
    pub oauth: Option<OAuth>,
}

/// The OAuth 2.0 authorization code flow of a provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuth {
    pub authorize: String,
    pub token: String,
    #[serde(default)]
    pub revoke: Option<String>,
    /// Where Otake registers a client of its own at the first sign-in (RFC 7591), for a
    /// provider that takes public clients with PKCE. With it the installation's admin has no
    /// OAuth client to make, and the manifest needs no `client_id` and `client_secret`.
    #[serde(default)]
    pub register: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Further parameters of the authorization request, such as `access_type = "offline"`.
    #[serde(default)]
    pub params: BTreeMap<String, String>,
}

/// A field the admin of the installation fills in once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    pub key: String,
    pub label: String,
    /// Kept as a secret: written, never read back by the API.
    #[serde(default)]
    pub secret: bool,
    #[serde(default)]
    pub hint: Option<String>,
}

/// What an installation agreed to when it installed a plugin. An update that asks for more
/// waits for a person.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub runtime: Kind,
    pub network: Vec<String>,
    pub files: bool,
    pub scopes: Vec<String>,
    /// It asks the workspace's chat endpoint. Absent in what was agreed to before 0.14.1.
    #[serde(default)]
    pub model: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: Version,
    #[serde(default)]
    pub description: String,
    /// `owner/repo` on GitHub: where its releases are.
    pub repository: String,
    pub api: u32,
    /// The Otake versions it runs on.
    pub otake: VersionReq,
    #[serde(default)]
    pub runtime: Kind,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub provides: Provides,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub settings: Vec<Setting>,
}

impl Manifest {
    /// Reads and checks a manifest. The error says what is wrong in words a plugin's author
    /// can act on.
    pub fn parse(text: &str) -> Result<Manifest> {
        let mut manifest: Manifest = toml::from_str(text)
            .map_err(|e| Error::invalid(format!("plugin.toml cannot be read: {}", e.message())))?;
        manifest.normalize();
        manifest.check()?;
        Ok(manifest)
    }

    fn normalize(&mut self) {
        for host in &mut self.permissions.network {
            *host = host.trim().to_ascii_lowercase();
        }
        for extension in &mut self.provides.processors {
            *extension = extension
                .trim()
                .trim_start_matches('.')
                .to_ascii_lowercase();
        }
    }

    fn check(&self) -> Result<()> {
        if !valid_id(&self.id) {
            return Err(Error::invalid(
                "the id of a plugin is 1 to 40 of a-z, 0-9 and -, and starts and ends with a letter or a digit",
            ));
        }
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 60 || name != self.name {
            return Err(Error::invalid("the name of a plugin is 1 to 60 characters"));
        }
        if !valid_repository(&self.repository) {
            return Err(Error::invalid(
                "repository is `owner/name`, the plugin's public repository on GitHub",
            ));
        }
        if self.api != API {
            return Err(Error::invalid(format!(
                "this plugin speaks plugin api {}; this Otake speaks {API}",
                self.api
            )));
        }
        for host in &self.permissions.network {
            if !valid_host(host) {
                return Err(Error::invalid(format!(
                    "`{host}` is not a host: permissions.network takes names such as `api.example.com` or `*.example.com`"
                )));
            }
        }
        for extension in &self.provides.processors {
            let sound = !extension.is_empty()
                && extension.len() <= 12
                && extension
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
            if !sound {
                return Err(Error::invalid(format!(
                    "`{extension}` is not a file extension: provides.processors takes names such as `xlsx`"
                )));
            }
        }
        let mut keys = BTreeSet::new();
        for setting in &self.settings {
            let sound = !setting.key.is_empty()
                && setting.key.len() <= 40
                && setting
                    .key
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
            if !sound || setting.label.trim().is_empty() {
                return Err(Error::invalid(
                    "a setting has a key of a-z, 0-9 and _ and a label",
                ));
            }
            if !keys.insert(setting.key.as_str()) {
                return Err(Error::invalid(format!(
                    "the setting `{}` is there twice",
                    setting.key
                )));
            }
        }
        if let Some(oauth) = &self.auth.oauth {
            // The installation brings its own OAuth client: these two are where it goes.
            let client = |key: &str, secret: bool| {
                self.settings
                    .iter()
                    .any(|setting| setting.key == key && setting.secret == secret)
            };
            // A provider that registers clients itself needs neither.
            if oauth.register.is_none()
                && (!client("client_id", false) || !client("client_secret", true))
            {
                return Err(Error::invalid(
                    "a plugin with auth.oauth declares the settings `client_id` and `client_secret`, the second one secret",
                ));
            }
            let mut endpoints = vec![("authorize", &oauth.authorize), ("token", &oauth.token)];
            if let Some(revoke) = &oauth.revoke {
                endpoints.push(("revoke", revoke));
            }
            if let Some(register) = &oauth.register {
                endpoints.push(("register", register));
            }
            for (name, address) in endpoints {
                let url = url::Url::parse(address)
                    .ok()
                    .filter(|u| u.scheme() == "https");
                let Some(host) = url.as_ref().and_then(url::Url::host_str) else {
                    return Err(Error::invalid(format!(
                        "auth.oauth.{name} is not an https address"
                    )));
                };
                // The browser goes to `authorize`; the host itself only calls the other two.
                if name != "authorize" && !self.permissions.allows_host(host) {
                    return Err(Error::invalid(format!(
                        "auth.oauth.{name} is on {host}, which permissions.network does not list"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Whether the plugin runs on this version of Otake.
    pub fn fits(&self, otake: &Version) -> bool {
        // A pre-release of a version counts as that version: a requirement of `>=0.8.0` is
        // met by a build of 0.8.0 that is not released yet.
        let released = Version::new(otake.major, otake.minor, otake.patch);
        self.otake.matches(&released)
    }

    /// What installing this version means agreeing to.
    pub fn approval(&self) -> Approval {
        Approval {
            runtime: self.runtime,
            network: self.permissions.network.clone(),
            files: self.permissions.files,
            scopes: self
                .auth
                .oauth
                .as_ref()
                .map(|oauth| oauth.scopes.clone())
                .unwrap_or_default(),
            model: self.permissions.model,
        }
    }

    /// Whether this version asks for something `approved` did not agree to: another way of
    /// running, a host it could not reach, the workspace's files or its model, or a wider
    /// sign-in.
    pub fn asks_more_than(&self, approved: &Approval) -> bool {
        let before = Permissions {
            network: approved.network.clone(),
            files: approved.files,
            model: approved.model,
        };
        let wanted = self.approval();
        (wanted.runtime == Kind::Native && approved.runtime != Kind::Native)
            || (wanted.files && !approved.files)
            || (wanted.model && !approved.model)
            || wanted.network.iter().any(|host| !covered(host, &before))
            || wanted
                .scopes
                .iter()
                .any(|scope| !approved.scopes.contains(scope))
    }
}

/// Whether what `host` (a name or a `*.` pattern) reaches was already reachable.
fn covered(host: &str, before: &Permissions) -> bool {
    match host.strip_prefix("*.") {
        // A pattern is covered only by itself or by a pattern above it.
        Some(parent) => before.network.iter().any(|allowed| {
            allowed
                .strip_prefix("*.")
                .is_some_and(|above| parent == above || parent.ends_with(&format!(".{above}")))
        }),
        None => before.allows_host(host),
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    let edge = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 40
        && edge(bytes[0])
        && edge(bytes[bytes.len() - 1])
        && bytes.iter().all(|&b| edge(b) || b == b'-')
}

fn valid_repository(repository: &str) -> bool {
    let part = |text: &str| {
        !text.is_empty()
            && text.len() <= 100
            && !text.starts_with('.')
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    repository
        .split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// A host name, or `*.` and a host name of at least two labels. No scheme, port or path, and
/// no pattern that would match everything.
fn valid_host(host: &str) -> bool {
    let name = host.strip_prefix("*.").unwrap_or(host);
    let labels: Vec<&str> = name.split('.').collect();
    let label = |text: &&str| {
        !text.is_empty()
            && text.len() <= 63
            && !text.starts_with('-')
            && !text.ends_with('-')
            && text
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    name.len() <= 253 && labels.len() >= 2 && labels.iter().all(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRIVE: &str = r#"
        id = "google-drive"
        name = "Google Drive"
        version = "0.1.0"
        description = "Keeps a Drive folder and a workspace folder in step."
        repository = "igun997/google-drive-otake"
        api = 1
        otake = ">=0.8.0"

        [permissions]
        network = ["www.googleapis.com", "oauth2.googleapis.com", "*.googleusercontent.com"]
        files = true

        [provides]
        connector = true
        tools = true
        processors = [".XLSX"]

        [auth.oauth]
        authorize = "https://accounts.google.com/o/oauth2/v2/auth"
        token = "https://oauth2.googleapis.com/token"
        revoke = "https://oauth2.googleapis.com/revoke"
        scopes = ["https://www.googleapis.com/auth/drive"]
        params = { access_type = "offline", prompt = "consent" }

        [[settings]]
        key = "client_id"
        label = "OAuth client id"

        [[settings]]
        key = "client_secret"
        label = "OAuth client secret"
        secret = true
    "#;

    #[test]
    fn a_full_manifest_is_read() {
        let manifest = Manifest::parse(DRIVE).expect("a sound manifest");
        assert_eq!(manifest.id, "google-drive");
        assert_eq!(manifest.runtime, Kind::Wasm);
        assert_eq!(manifest.provides.processors, ["xlsx"]);
        assert!(manifest.settings[1].secret);
        assert_eq!(
            manifest.auth.oauth.expect("a sign-in").params["access_type"],
            "offline"
        );
    }

    #[test]
    fn hosts_match_exactly_or_below_a_pattern() {
        let manifest = Manifest::parse(DRIVE).expect("a sound manifest");
        let allowed = &manifest.permissions;
        assert!(allowed.allows_host("www.googleapis.com"));
        assert!(allowed.allows_host("WWW.GoogleApis.com"));
        assert!(allowed.allows_host("doc-0k.googleusercontent.com"));
        assert!(allowed.allows_host("a.b.googleusercontent.com"));
        // Not the bare parent, not a name that only ends alike, not another host.
        assert!(!allowed.allows_host("googleusercontent.com"));
        assert!(!allowed.allows_host("evilgoogleusercontent.com"));
        assert!(!allowed.allows_host("googleapis.com"));
        assert!(!allowed.allows_host("www.googleapis.com.evil.example"));
    }

    #[test]
    fn what_is_wrong_is_said() {
        let broken = |from: &str, to: &str| {
            Manifest::parse(&DRIVE.replace(from, to))
                .expect_err("refused")
                .to_string()
        };
        assert!(
            broken(r#"id = "google-drive""#, r#"id = "Google Drive""#).contains("id of a plugin")
        );
        assert!(broken("api = 1", "api = 2").contains("plugin api 2"));
        assert!(broken(
            r#""www.googleapis.com", "#,
            r#""https://www.googleapis.com/", "#
        )
        .contains("is not a host"));
        assert!(broken(r#""www.googleapis.com", "#, r#""*", "#).contains("is not a host"));
        assert!(broken(r#""www.googleapis.com", "#, r#""*.com", "#).contains("is not a host"));
        assert!(broken(
            "https://oauth2.googleapis.com/token",
            "http://oauth2.googleapis.com/token"
        )
        .contains("not an https address"));
        assert!(broken(
            "https://oauth2.googleapis.com/token",
            "https://tokens.example.com/token"
        )
        .contains("permissions.network does not list"));
        assert!(broken(r#"key = "client_secret""#, r#"key = "client_id""#).contains("twice"));
        assert!(broken(r#"key = "client_secret""#, r#"key = "other""#)
            .contains("declares the settings `client_id` and `client_secret`"));
        // A provider that registers clients itself: the installation brings no client.
        let registers = DRIVE
            .replace(
                r#"revoke = "https://oauth2.googleapis.com/revoke""#,
                r#"register = "https://oauth2.googleapis.com/register""#,
            )
            .replace(r#"key = "client_secret""#, r#"key = "other""#);
        let manifest = Manifest::parse(&registers).expect("a sound manifest");
        assert_eq!(
            manifest.auth.oauth.and_then(|oauth| oauth.register),
            Some("https://oauth2.googleapis.com/register".to_owned())
        );
        assert!(broken(
            r#"repository = "igun997/google-drive-otake""#,
            r#"repository = "https://github.com/x/y""#
        )
        .contains("owner/name"));
    }

    #[test]
    fn a_plugin_fits_the_versions_it_names_and_their_builds() {
        let manifest = Manifest::parse(DRIVE).expect("a sound manifest");
        assert!(manifest.fits(&Version::parse("0.8.0").unwrap()));
        assert!(manifest.fits(&Version::parse("0.8.0-dev").unwrap()));
        assert!(manifest.fits(&Version::parse("1.2.3").unwrap()));
        assert!(!manifest.fits(&Version::parse("0.7.1").unwrap()));
    }

    #[test]
    fn an_update_that_asks_for_more_is_noticed() {
        let installed = Manifest::parse(DRIVE).expect("a sound manifest");
        let approved = installed.approval();
        assert!(!installed.asks_more_than(&approved));

        let with = |from: &str, to: &str| Manifest::parse(&DRIVE.replace(from, to)).expect("sound");
        // Fewer hosts, or a host below an approved pattern: nothing new.
        assert!(!with(r#""www.googleapis.com", "#, "").asks_more_than(&approved));
        assert!(!with(
            r#""www.googleapis.com", "#,
            r#""lh3.googleusercontent.com", "#
        )
        .asks_more_than(&approved));
        // Another host, a wider pattern, a wider sign-in, another way of running.
        assert!(with(
            r#""www.googleapis.com", "#,
            r#""www.googleapis.com", "example.com", "#
        )
        .asks_more_than(&approved));
        assert!(
            with(r#""www.googleapis.com", "#, r#""*.googleapis.com", "#).asks_more_than(&approved)
        );
        assert!(with(
            r#"scopes = ["https://www.googleapis.com/auth/drive"]"#,
            r#"scopes = ["https://www.googleapis.com/auth/drive", "https://mail.google.com/"]"#
        )
        .asks_more_than(&approved));
        assert!(with("api = 1", "api = 1\nruntime = \"native\"").asks_more_than(&approved));
        // The chat model of the workspace, which was not agreed to.
        assert!(with("files = true", "files = true\nmodel = true").asks_more_than(&approved));
        // What had no files before and wants them now.
        let without_files = Approval {
            files: false,
            ..approved
        };
        assert!(installed.asks_more_than(&without_files));
    }
}
