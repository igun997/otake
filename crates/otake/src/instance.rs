//! `instance.toml`: the settings of one Otake installation that belong to no
//! workspace. The server's address and workspace root, its access tokens
//! (only their hashes), the model endpoints it fixes for every workspace, the
//! defaults new workspaces start from, and the servers it is linked to.

use std::io::Write;
use std::path::{Path, PathBuf};

use otake_core::{Error, Result};
use serde::{Deserialize, Serialize};

const FILE_NAME: &str = "instance.toml";
const MIN_SECRET_LEN: usize = 16;
const GENERATED_SECRET_LEN: usize = 48;
const ID_LEN: usize = 12;
const MAX_NAME_LEN: usize = 40;
/// A token's use is written to the file at most this often; between writes
/// the stored `last_used` is the time of the last write, not of the last use.
const USE_SAVE_INTERVAL_MS: i64 = 60 * 60 * 1000;
/// How long an access token given to an OAuth client works before the client
/// must trade its refresh token for a new one.
pub const ACCESS_LIFETIME_MS: i64 = 60 * 60 * 1000;
/// A connection whose refresh token went unused this long is gone.
const REFRESH_LIFETIME_MS: i64 = 90 * 24 * 60 * 60 * 1000;

/// What a caller may do, least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Read and search.
    Read,
    /// Also change notes and files, and create workspaces.
    Write,
    /// Also settings, tokens and installs.
    Admin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Device,
    ReadOnly,
}

impl Role {
    pub fn access(self) -> Access {
        match self {
            Role::Admin => Access::Admin,
            Role::Device => Access::Write,
            Role::ReadOnly => Access::Read,
        }
    }

    pub fn of(access: Access) -> Role {
        match access {
            Access::Admin => Role::Admin,
            Access::Write => Role::Device,
            Access::Read => Role::ReadOnly,
        }
    }
}

/// What makes a token a connection an app obtained through OAuth: it expires
/// and is renewed with a refresh token.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grant {
    /// SHA-256 hex of the client id the connection was given to.
    pub client: String,
    /// SHA-256 hex of the refresh token.
    pub refresh: String,
    /// When the access token stops working.
    pub expires: i64,
    /// When the refresh token stops working.
    pub refresh_expires: i64,
}

/// A connection just made or renewed, with the two secrets its app gets.
#[derive(Debug)]
pub struct Issued {
    pub entry: TokenEntry,
    pub access: String,
    pub refresh: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenEntry {
    /// 12 hex digits.
    pub id: String,
    pub name: String,
    pub role: Role,
    /// SHA-256 hex of the secret; the secret itself is never stored.
    pub hash: String,
    pub created: i64,
    #[serde(default)]
    pub last_used: Option<i64>,
    /// Set for a connection made through OAuth, absent for a token made by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<Grant>,
}

impl TokenEntry {
    /// False once an OAuth access token has expired.
    pub fn live(&self, now_ms: i64) -> bool {
        self.oauth
            .as_ref()
            .is_none_or(|grant| now_ms < grant.expires)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSection {
    pub host: String,
    pub port: u16,
    /// The folder the workspaces of this server live in; empty until set up.
    pub root: String,
    /// The address people and apps reach this server at, e.g.
    /// `https://notes.example.com`. Empty: taken from each request.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub public_url: String,
}

impl Default for ServerSection {
    fn default() -> Self {
        ServerSection {
            host: "127.0.0.1".into(),
            port: 7878,
            root: String::new(),
            public_url: String::new(),
        }
    }
}

/// A model endpoint. Empty fields are not fixed by the instance.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelSection {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionEntry {
    /// 12 hex digits.
    pub id: String,
    pub name: String,
    pub url: String,
    pub token: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceFile {
    pub server: ServerSection,
    pub tokens: Vec<TokenEntry>,
    pub llm: ModelSection,
    pub stt: ModelSection,
    /// Empty means the default whisper model.
    pub whisper_model: String,
    /// A workspace-settings-shaped table that new workspaces start from.
    pub defaults: toml::Table,
    pub connections: Vec<ConnectionEntry>,
    /// Signs the client ids this server hands to OAuth apps. Made on first use.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub oauth_key: String,
}

#[derive(Debug)]
pub struct Instance {
    path: PathBuf,
    file: InstanceFile,
}

impl Instance {
    pub fn default_path() -> Result<PathBuf> {
        let dir = dirs::config_dir()
            .ok_or_else(|| Error::internal("this user has no configuration folder"))?;
        Ok(dir.join("otake").join(FILE_NAME))
    }

    /// A missing file is an empty configuration. A file that does not parse is
    /// an error: saving over it would silently drop what it holds.
    pub fn load(path: &Path) -> Result<Instance> {
        let file = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str::<InstanceFile>(&text)
                .map_err(|e| Error::invalid(format!("{}: {e}", path.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => InstanceFile::default(),
            Err(e) => return Err(e.into()),
        };
        Ok(Instance {
            path: path.to_path_buf(),
            file,
        })
    }

    /// Writes through a temporary file and a rename, so an interrupted save
    /// leaves the previous file intact. The file holds token hashes and
    /// endpoint keys, so it is readable by its owner only.
    pub fn save(&self) -> Result<()> {
        let text =
            toml::to_string_pretty(&self.file).map_err(|e| Error::internal(e.to_string()))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp_name = self.path.as_os_str().to_owned();
        tmp_name.push(".tmp");
        let tmp = PathBuf::from(tmp_name);
        // A leftover temporary file could carry other permissions; start fresh.
        let _ = std::fs::remove_file(&tmp);
        {
            let mut file = create_private(&tmp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file(&self) -> &InstanceFile {
        &self.file
    }

    pub fn file_mut(&mut self) -> &mut InstanceFile {
        &mut self.file
    }

    /// Whether an admin token made by hand exists. A connection an app made
    /// does not count: it expires.
    pub fn has_admin(&self) -> bool {
        self.file.tokens.iter().any(lasting_admin)
    }

    /// Adds a token and returns it with its secret. The secret is not stored,
    /// so the caller must show it now.
    pub fn add_token(
        &mut self,
        name: &str,
        role: Role,
        secret: Option<&str>,
    ) -> Result<(TokenEntry, String)> {
        let name = check_name(name, "token")?;
        if self.file.tokens.iter().any(|t| same_name(&t.name, &name)) {
            return Err(Error::Conflict(format!(
                "a token named {name} already exists"
            )));
        }
        let secret = match secret {
            Some(given) if given.chars().count() < MIN_SECRET_LEN => {
                return Err(Error::invalid(format!(
                    "a token secret is at least {MIN_SECRET_LEN} characters"
                )));
            }
            Some(given) => given.to_string(),
            None => generate_secret(),
        };
        let entry = TokenEntry {
            id: new_id(),
            name,
            role,
            hash: hash_secret(&secret),
            created: otake_core::now_ms(),
            last_used: None,
            oauth: None,
        };
        self.file.tokens.push(entry.clone());
        Ok((entry, secret))
    }

    /// Adds the connection of an OAuth app that was just allowed in, under the
    /// app's name (numbered when the name is taken).
    pub fn add_grant(&mut self, app: &str, client_id: &str, role: Role, now_ms: i64) -> Issued {
        self.file
            .tokens
            .retain(|t| t.oauth.as_ref().is_none_or(|g| now_ms < g.refresh_expires));
        let (access, refresh) = (generate_secret(), generate_secret());
        let entry = TokenEntry {
            id: new_id(),
            name: self.free_name(app),
            role,
            hash: hash_secret(&access),
            created: now_ms,
            last_used: None,
            oauth: Some(Grant {
                client: hash_secret(client_id),
                refresh: hash_secret(&refresh),
                expires: now_ms + ACCESS_LIFETIME_MS,
                refresh_expires: now_ms + REFRESH_LIFETIME_MS,
            }),
        };
        self.file.tokens.push(entry.clone());
        Issued {
            entry,
            access,
            refresh,
        }
    }

    /// Trades a refresh token for a new pair; the old pair stops working.
    /// `None` when the refresh token is unknown, expired or another app's.
    pub fn refresh_grant(&mut self, refresh: &str, client_id: &str, now_ms: i64) -> Option<Issued> {
        let (digest, client) = (hash_secret(refresh), hash_secret(client_id));
        let mut found = None;
        for (index, entry) in self.file.tokens.iter().enumerate() {
            let matches = entry.oauth.as_ref().is_some_and(|grant| {
                constant_time_eq(grant.refresh.as_bytes(), digest.as_bytes())
                    && grant.client == client
                    && now_ms < grant.refresh_expires
            });
            if matches && found.is_none() {
                found = Some(index);
            }
        }
        let entry = self.file.tokens.get_mut(found?)?;
        let (access, refresh) = (generate_secret(), generate_secret());
        entry.hash = hash_secret(&access);
        entry.oauth = Some(Grant {
            client,
            refresh: hash_secret(&refresh),
            expires: now_ms + ACCESS_LIFETIME_MS,
            refresh_expires: now_ms + REFRESH_LIFETIME_MS,
        });
        Some(Issued {
            entry: entry.clone(),
            access,
            refresh,
        })
    }

    /// The key that signs OAuth client ids, and whether this call made it (the
    /// file then needs saving).
    pub fn oauth_key(&mut self) -> (String, bool) {
        let made = self.file.oauth_key.is_empty();
        if made {
            self.file.oauth_key = generate_secret();
        }
        (self.file.oauth_key.clone(), made)
    }

    /// `name` cut to fit, or with the first number that makes it unique.
    fn free_name(&self, name: &str) -> String {
        let base: String = name.trim().chars().take(MAX_NAME_LEN - 4).collect();
        let base = if base.trim().is_empty() {
            "App".to_string()
        } else {
            base.trim().to_string()
        };
        let taken = |name: &str| self.file.tokens.iter().any(|t| same_name(&t.name, name));
        if !taken(&base) {
            return base;
        }
        (2u32..)
            .map(|n| format!("{base} {n}"))
            .find(|candidate| !taken(candidate))
            .unwrap_or(base)
    }

    /// Removes a token by id or name. The last admin token stays, so the
    /// instance can always be administered.
    pub fn revoke_token(&mut self, id_or_name: &str) -> Result<TokenEntry> {
        let key = id_or_name.trim();
        let index = self
            .file
            .tokens
            .iter()
            .position(|t| t.id == key || same_name(&t.name, key))
            .ok_or_else(|| Error::not_found(format!("no token {key}")))?;
        let is_admin = self.file.tokens.get(index).is_some_and(lasting_admin);
        let admins = self.file.tokens.iter().filter(|t| lasting_admin(t)).count();
        if is_admin && admins <= 1 {
            return Err(Error::Conflict(
                "the last admin token cannot be removed".into(),
            ));
        }
        Ok(self.file.tokens.remove(index))
    }

    /// The token whose hash is `secret`'s, unless it has expired. Every stored
    /// hash is compared, so the time taken does not show which token matched.
    pub fn verify(&self, secret: &str) -> Option<&TokenEntry> {
        let digest = hash_secret(secret);
        let mut found = None;
        for entry in &self.file.tokens {
            if constant_time_eq(entry.hash.as_bytes(), digest.as_bytes()) && found.is_none() {
                found = Some(entry);
            }
        }
        found.filter(|entry| entry.live(otake_core::now_ms()))
    }

    /// Returns true when the file should be saved now: the token has not been
    /// written as used within the last hour.
    pub fn mark_used(&mut self, id: &str, now_ms: i64) -> bool {
        let Some(token) = self.file.tokens.iter_mut().find(|t| t.id == id) else {
            return false;
        };
        let due = match token.last_used {
            None => true,
            Some(last) => now_ms.saturating_sub(last) >= USE_SAVE_INTERVAL_MS,
        };
        if due {
            token.last_used = Some(now_ms);
        }
        due
    }

    pub fn add_connection(
        &mut self,
        name: &str,
        url: &str,
        token: &str,
    ) -> Result<ConnectionEntry> {
        let name = check_name(name, "connection")?;
        let token = token.trim();
        if token.is_empty() {
            return Err(Error::invalid(
                "a connection needs the token of that server",
            ));
        }
        let entry = ConnectionEntry {
            id: new_id(),
            name,
            url: normalize_url(url)?,
            token: token.to_string(),
        };
        self.file.connections.push(entry.clone());
        Ok(entry)
    }

    pub fn remove_connection(&mut self, id: &str) -> Result<ConnectionEntry> {
        let index = self
            .file
            .connections
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| Error::not_found(format!("no connection {id}")))?;
        Ok(self.file.connections.remove(index))
    }

    pub fn connection(&self, id: &str) -> Option<&ConnectionEntry> {
        self.file.connections.iter().find(|c| c.id == id)
    }
}

/// SHA-256 hex of a token secret: what the file stores instead of the secret.
pub fn hash_secret(secret: &str) -> String {
    otake_core::sha256_hex(secret.as_bytes())
}

/// Trims a server address and checks it is an http(s) URL with a host. The
/// stored form has no trailing slash.
pub fn normalize_url(url: &str) -> Result<String> {
    let url = url.trim().trim_end_matches('/');
    let lower = url.to_ascii_lowercase();
    let scheme_len = if lower.starts_with("https://") {
        8
    } else if lower.starts_with("http://") {
        7
    } else {
        return Err(Error::invalid(
            "a server address is http:// or https:// followed by its host",
        ));
    };
    match url.get(scheme_len..) {
        Some(rest) if !rest.is_empty() && !rest.starts_with('/') => Ok(url.to_string()),
        _ => Err(Error::invalid(
            "a server address is http:// or https:// followed by its host",
        )),
    }
}

/// An admin token made by hand.
fn lasting_admin(token: &TokenEntry) -> bool {
    token.role == Role::Admin && token.oauth.is_none()
}

fn check_name(name: &str, what: &str) -> Result<String> {
    let name = name.trim();
    let len = name.chars().count();
    if (1..=MAX_NAME_LEN).contains(&len) {
        Ok(name.to_string())
    } else {
        Err(Error::invalid(format!(
            "a {what} name is 1 to {MAX_NAME_LEN} characters"
        )))
    }
}

/// Names are unique regardless of case.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn new_id() -> String {
    let mut id = uuid::Uuid::new_v4().simple().to_string();
    id.truncate(ID_LEN);
    id
}

fn generate_secret() -> String {
    let mut secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    secret.truncate(GENERATED_SECRET_LEN);
    secret
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Creates a new file that only the owner can read. Permissions are set at
/// creation, so the secret never sits in a file other users can open.
fn create_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::{Instance, InstanceFile};
    use std::path::PathBuf;

    /// A fresh folder under the system temp directory. The test removes it.
    pub fn scratch_dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("otake-test-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An instance with nothing in it and no file behind it.
    pub fn empty_instance() -> Instance {
        Instance {
            path: PathBuf::new(),
            file: InstanceFile::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{empty_instance, scratch_dir};
    use super::*;

    #[test]
    fn file_round_trips_through_toml() {
        let dir = scratch_dir();
        let path = dir.join("instance.toml");
        assert!(Instance::load(&path).unwrap().file().tokens.is_empty());

        let mut instance = Instance::load(&path).unwrap();
        instance.add_token("laptop", Role::Device, None).unwrap();
        instance
            .add_token("owner", Role::Admin, Some("0123456789abcdef"))
            .unwrap();
        instance
            .add_connection("office", "https://otake.example/", "remote-token")
            .unwrap();
        instance.file_mut().server.port = 8080;
        instance.file_mut().whisper_model = "tiny".into();
        instance.file_mut().llm.model = "gpt-4o-mini".into();
        instance
            .file_mut()
            .defaults
            .insert("setup_done".into(), toml::Value::Boolean(true));
        instance.save().unwrap();

        let loaded = Instance::load(&path).unwrap();
        assert_eq!(
            toml::to_string(instance.file()).unwrap(),
            toml::to_string(loaded.file()).unwrap()
        );
        assert_eq!(loaded.file().server.port, 8080);
        assert_eq!(loaded.file().tokens.len(), 2);
        assert_eq!(loaded.file().connections[0].url, "https://otake.example");
        assert_eq!(loaded.file().defaults["setup_done"].as_bool(), Some(true));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_does_not_parse_is_an_error_naming_it() {
        let dir = scratch_dir();
        let path = dir.join("instance.toml");
        std::fs::write(&path, "server = [").unwrap();
        let err = Instance::load(&path).unwrap_err();
        assert!(matches!(&err, Error::Invalid(m) if m.contains("instance.toml")));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "server = [");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tokens_verify_and_refuse_bad_input() {
        let mut instance = empty_instance();
        let (admin, _) = instance
            .add_token("owner", Role::Admin, Some("correct horse battery"))
            .unwrap();
        assert!(instance
            .verify("correct horse battery")
            .is_some_and(|t| t.id == admin.id));
        assert!(instance.verify("correct horse batter").is_none());

        assert!(matches!(
            instance.add_token("short", Role::Device, Some("too short")),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            instance.add_token("OWNER", Role::Device, None),
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            instance.add_token("   ", Role::Device, None),
            Err(Error::Invalid(_))
        ));

        // The last admin token cannot go, by id or by name.
        assert!(matches!(
            instance.revoke_token("owner"),
            Err(Error::Conflict(_))
        ));
        let (backup, _) = instance.add_token("backup", Role::Admin, None).unwrap();
        instance.revoke_token(&admin.id).unwrap();
        assert!(matches!(
            instance.revoke_token(&backup.name),
            Err(Error::Conflict(_))
        ));

        let (device, secret) = instance.add_token("laptop", Role::Device, None).unwrap();
        assert_eq!(secret.len(), GENERATED_SECRET_LEN);
        assert!(instance.verify(&secret).is_some_and(|t| t.id == device.id));
        assert_eq!(instance.revoke_token("LAPTOP").unwrap().id, device.id);
        assert!(instance.verify(&secret).is_none());
        assert!(matches!(
            instance.revoke_token("laptop"),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn an_app_connection_expires_renews_and_never_is_the_last_admin() {
        let mut instance = empty_instance();
        instance.add_token("owner", Role::Admin, None).unwrap();
        let now = otake_core::now_ms();
        let first = instance.add_grant("Claude", "client-1", Role::Admin, now);
        assert_eq!(first.entry.name, "Claude");
        assert_eq!(
            instance
                .add_grant("claude", "client-1", Role::ReadOnly, now)
                .entry
                .name,
            "claude 2"
        );
        assert!(instance
            .verify(&first.access)
            .is_some_and(|t| t.role == Role::Admin));
        // A refresh token is no access token.
        assert!(instance.verify(&first.refresh).is_none());

        // Another app cannot use the refresh token; its owner can, once.
        assert!(instance
            .refresh_grant(&first.refresh, "client-2", now)
            .is_none());
        let second = instance
            .refresh_grant(&first.refresh, "client-1", now)
            .unwrap();
        assert_eq!(second.entry.id, first.entry.id);
        assert!(instance.verify(&first.access).is_none());
        assert!(instance.verify(&second.access).is_some());
        assert!(instance
            .refresh_grant(&first.refresh, "client-1", now)
            .is_none());

        // The owner's token stays the last admin whatever apps were given.
        assert!(matches!(
            instance.revoke_token("owner"),
            Err(Error::Conflict(_))
        ));
        instance.revoke_token("Claude").unwrap();
        assert!(instance.verify(&second.access).is_none());

        // Past its hour the access token is refused; past its 90 days the
        // connection is dropped when the next one is made.
        let old = instance.add_grant(
            "Old",
            "client-3",
            Role::Device,
            now - ACCESS_LIFETIME_MS - 1,
        );
        assert!(instance.verify(&old.access).is_none());
        assert!(instance
            .refresh_grant(&old.refresh, "client-3", now)
            .is_some());
        let ancient = instance.add_grant(
            "Ancient",
            "client-4",
            Role::Device,
            now - REFRESH_LIFETIME_MS - 1,
        );
        assert!(instance
            .refresh_grant(&ancient.refresh, "client-4", now)
            .is_none());
        instance.add_grant("New", "client-5", Role::Device, now);
        assert!(!instance.file().tokens.iter().any(|t| t.name == "Ancient"));
    }

    #[test]
    fn a_use_is_written_at_most_once_an_hour() {
        let mut instance = empty_instance();
        let (token, _) = instance.add_token("laptop", Role::Device, None).unwrap();
        let now = 10_000_000;
        assert!(instance.mark_used(&token.id, now));
        assert!(!instance.mark_used(&token.id, now + 60_000));
        assert!(instance.mark_used(&token.id, now + USE_SAVE_INTERVAL_MS));
        assert!(!instance.mark_used("unknown", now));
    }

    #[test]
    fn connection_urls_are_normalised() {
        assert_eq!(
            normalize_url(" https://otake.example/ ").unwrap(),
            "https://otake.example"
        );
        assert_eq!(
            normalize_url("http://127.0.0.1:7878//").unwrap(),
            "http://127.0.0.1:7878"
        );
        assert!(normalize_url("ftp://otake.example").is_err());
        assert!(normalize_url("otake.example").is_err());
        assert!(normalize_url("https://").is_err());
        assert!(normalize_url("https:///path").is_err());

        let mut instance = empty_instance();
        let entry = instance
            .add_connection("office", "https://otake.example/", "remote-token")
            .unwrap();
        assert_eq!(entry.url, "https://otake.example");
        assert!(instance.connection(&entry.id).is_some());
        assert!(instance
            .add_connection("office", "https://x.example", " ")
            .is_err());
        instance.remove_connection(&entry.id).unwrap();
        assert!(instance.connection(&entry.id).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_saved_file_is_private_to_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch_dir();
        let path = dir.join("instance.toml");
        let mut instance = Instance::load(&path).unwrap();
        instance.add_token("owner", Role::Admin, None).unwrap();
        instance.save().unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        // A second save replaces the file and keeps it private.
        instance.save().unwrap();
        assert_eq!(mode(&path), 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
