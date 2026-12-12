//! The vault of each workspace: the user names, passwords and keys its agent may use without
//! ever reading them.
//!
//! A secret has a name, the fields it holds (a user name and a password, or one key), the
//! sites it may be typed into, and whether the agent may use it without asking. The agent
//! names a secret and a field; Otake types the value into the page. No answer of the API,
//! no tool result and no log carries a value.
//!
//! The values are sealed with a key that lives beside `instance.toml` (`vault/key`, readable
//! by its owner only), one file of sealed secrets per workspace next to it. A copy of the
//! secrets without the key reads nothing. Whoever can read the key file reads them all: this
//! keeps secrets out of backups of the data and out of the workspace's own files, not away
//! from the account Otake runs as.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use std::sync::Arc;

use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use base64::Engine as _;
use otake_core::{now_ms, sites, Error, Result};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305, NONCE_LEN};
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::{Deserialize, Serialize};

const KEY_FILE: &str = "key";
const KEY_LEN: usize = 32;
/// Secrets one workspace may keep.
const MOST: usize = 200;
const NAME_MAX: usize = 60;
const NOTE_MAX: usize = 300;
const VALUE_MAX: usize = 4000;
const SITES_MAX: usize = 20;
/// The fields a secret may hold.
pub const FIELDS: [&str; 3] = ["username", "password", "value"];

/// Whether the agent may use a secret by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Use {
    /// A person says yes each time a run wants it.
    #[default]
    Ask,
    /// Any run of the workspace's agent may use it on its sites.
    Free,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Sealed {
    nonce: String,
    data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    id: String,
    name: String,
    #[serde(default)]
    note: String,
    sites: Vec<String>,
    #[serde(default)]
    agents: Use,
    fields: BTreeMap<String, Sealed>,
    created: i64,
    updated: i64,
    #[serde(default)]
    used: Option<i64>,
}

/// What is shown of a secret: everything but its values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Secret {
    pub id: String,
    pub name: String,
    pub note: String,
    /// The hosts it may be typed into: exact names, or `*.example.com`.
    pub sites: Vec<String>,
    pub agents: Use,
    /// The fields that hold a value.
    pub fields: Vec<String>,
    pub created: i64,
    pub updated: i64,
    /// When the agent last used it.
    pub used: Option<i64>,
}

impl Kept {
    fn shown(&self) -> Secret {
        Secret {
            id: self.id.clone(),
            name: self.name.clone(),
            note: self.note.clone(),
            sites: self.sites.clone(),
            agents: self.agents,
            fields: self.fields.keys().cloned().collect(),
            created: self.created,
            updated: self.updated,
            used: self.used,
        }
    }
}

/// What a person writes to make or change a secret. A field given as `None` stays as it is;
/// one given as `""` is removed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub name: Option<String>,
    pub note: Option<String>,
    pub sites: Option<Vec<String>>,
    pub agents: Option<Use>,
    pub fields: BTreeMap<String, Option<String>>,
}

/// The vaults of this installation.
pub struct Vault {
    dir: PathBuf,
    /// One writer at a time: a file is read, changed and written whole.
    writing: Mutex<()>,
}

fn short(text: &str, most: usize, what: &str) -> Result<String> {
    let text = text.trim();
    if text.chars().count() > most {
        return Err(Error::Invalid(format!(
            "{what} is longer than {most} characters"
        )));
    }
    Ok(text.to_owned())
}

impl Vault {
    /// The vaults kept in `dir` (the folder `vault` beside the installation's configuration).
    pub fn new(dir: PathBuf) -> Vault {
        Vault {
            dir,
            writing: Mutex::default(),
        }
    }

    fn file(&self, workspace: &str) -> PathBuf {
        self.dir.join(format!("{workspace}.json"))
    }

    /// The key every value is sealed with, made the first time it is needed.
    fn key(&self) -> Result<LessSafeKey> {
        let path = self.dir.join(KEY_FILE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut bytes = vec![0u8; KEY_LEN];
                SystemRandom::new()
                    .fill(&mut bytes)
                    .map_err(|_| Error::Internal("no random bytes for the vault's key".into()))?;
                std::fs::create_dir_all(&self.dir)?;
                write_private(&path, &bytes)?;
                bytes
            }
            Err(e) => return Err(e.into()),
        };
        let unbound = UnboundKey::new(&CHACHA20_POLY1305, &bytes).map_err(|_| {
            Error::Internal(format!(
                "{} is not a key of the vault: it has to be {KEY_LEN} bytes",
                path.display()
            ))
        })?;
        Ok(LessSafeKey::new(unbound))
    }

    fn read(&self, workspace: &str) -> Result<Vec<Kept>> {
        match std::fs::read(self.file(workspace)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| {
                Error::Internal(format!("the vault of this workspace is damaged: {e}"))
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn write(&self, workspace: &str, secrets: &[Kept]) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.file(workspace);
        let tmp = path.with_extension("json.tmp");
        let _ = std::fs::remove_file(&tmp);
        let bytes = serde_json::to_vec_pretty(secrets)
            .map_err(|e| Error::Internal(format!("the vault could not be written: {e}")))?;
        write_private(&tmp, &bytes)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// The secrets of a workspace, by name.
    pub fn list(&self, workspace: &str) -> Result<Vec<Secret>> {
        let mut secrets: Vec<Secret> = self.read(workspace)?.iter().map(Kept::shown).collect();
        secrets.sort_by_key(|secret| secret.name.to_lowercase());
        Ok(secrets)
    }

    /// The secret a name or an id stands for.
    pub fn find(&self, workspace: &str, name: &str) -> Result<Secret> {
        let wanted = name.trim().to_lowercase();
        self.read(workspace)?
            .iter()
            .find(|kept| kept.id == wanted || kept.name.to_lowercase() == wanted)
            .map(Kept::shown)
            .ok_or_else(|| Error::NotFound(format!("the vault has no secret named `{name}`")))
    }

    /// Makes a secret, or changes the one `id` names.
    pub fn save(&self, workspace: &str, id: Option<&str>, draft: Draft) -> Result<Secret> {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut secrets = self.read(workspace)?;
        let now = now_ms();
        let index = match id {
            Some(id) => secrets
                .iter()
                .position(|kept| kept.id == id)
                .ok_or_else(|| Error::NotFound("the vault has no such secret".into()))?,
            None => {
                if secrets.len() >= MOST {
                    return Err(Error::Conflict(format!(
                        "the vault holds {MOST} secrets: remove one first"
                    )));
                }
                secrets.push(Kept {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    name: String::new(),
                    note: String::new(),
                    sites: Vec::new(),
                    agents: Use::Ask,
                    fields: BTreeMap::new(),
                    created: now,
                    updated: now,
                    used: None,
                });
                secrets.len() - 1
            }
        };

        if let Some(name) = &draft.name {
            secrets[index].name = short(name, NAME_MAX, "the name")?;
        }
        let name = secrets[index].name.clone();
        if name.is_empty() {
            return Err(Error::Invalid("a secret needs a name".into()));
        }
        if secrets
            .iter()
            .enumerate()
            .any(|(other, kept)| other != index && kept.name.eq_ignore_ascii_case(&name))
        {
            return Err(Error::Conflict(format!(
                "the vault has a secret named `{name}` already"
            )));
        }
        if let Some(note) = &draft.note {
            secrets[index].note = short(note, NOTE_MAX, "the note")?;
        }
        if let Some(given) = &draft.sites {
            if given.len() > SITES_MAX {
                return Err(Error::Invalid(format!(
                    "a secret has at most {SITES_MAX} sites"
                )));
            }
            secrets[index].sites = sites::clean_all(given)?;
        }
        if secrets[index].sites.is_empty() {
            return Err(Error::Invalid(
                "name at least one site the secret may be typed into: it is used nowhere else"
                    .into(),
            ));
        }
        if let Some(agents) = draft.agents {
            secrets[index].agents = agents;
        }
        let key = self.key()?;
        let secret_id = secrets[index].id.clone();
        for (field, value) in &draft.fields {
            if !FIELDS.contains(&field.as_str()) {
                return Err(Error::Invalid(format!(
                    "a secret has the fields {}: `{field}` is not one",
                    FIELDS.join(", ")
                )));
            }
            match value.as_deref() {
                None => {}
                Some("") => {
                    secrets[index].fields.remove(field);
                }
                Some(value) => {
                    if value.len() > VALUE_MAX {
                        return Err(Error::Invalid(format!(
                            "a value is at most {VALUE_MAX} bytes"
                        )));
                    }
                    let sealed = seal(&key, workspace, &secret_id, field, value)?;
                    secrets[index].fields.insert(field.clone(), sealed);
                }
            }
        }
        if secrets[index].fields.is_empty() {
            return Err(Error::Invalid(
                "a secret holds a user name and a password, or a key: fill in at least one".into(),
            ));
        }
        secrets[index].updated = now;
        let shown = secrets[index].shown();
        self.write(workspace, &secrets)?;
        Ok(shown)
    }

    pub fn remove(&self, workspace: &str, id: &str) -> Result<()> {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut secrets = self.read(workspace)?;
        let before = secrets.len();
        secrets.retain(|kept| kept.id != id);
        if secrets.len() == before {
            return Err(Error::NotFound("the vault has no such secret".into()));
        }
        self.write(workspace, &secrets)
    }

    /// The value of a field, to be typed into a page of `host`. Refused for a host that is
    /// not one of the secret's sites: a page elsewhere never gets it, whatever asked.
    pub fn reveal(&self, workspace: &str, id: &str, field: &str, host: &str) -> Result<String> {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        let mut secrets = self.read(workspace)?;
        let kept = secrets
            .iter_mut()
            .find(|kept| kept.id == id)
            .ok_or_else(|| Error::NotFound("the vault has no such secret".into()))?;
        if !sites::allows(&kept.sites, host) {
            return Err(Error::Invalid(format!(
                "`{}` may be typed into {} only, and this page is on {host}",
                kept.name,
                kept.sites.join(", ")
            )));
        }
        let sealed = kept
            .fields
            .get(field)
            .ok_or_else(|| Error::NotFound(format!("`{}` has no {field}", kept.name)))?;
        let value = open(&self.key()?, workspace, id, field, sealed)?;
        kept.used = Some(now_ms());
        self.write(workspace, &secrets)?;
        Ok(value)
    }
}

// ----- the API (an admin) ------------------------------------------------------

use crate::http::{Admin, Api, App, Ws};
use crate::state::AppState;

pub(crate) fn workspace_routes() -> Router<Arc<AppState>> {
    Router::new()
        .route("/vault", get(secrets_get).post(secret_post))
        .route("/vault/{secret}", put(secret_put).delete(secret_delete))
}

/// `GET /vault`: the secrets of the workspace, without their values.
async fn secrets_get(State(state): App, Ws(session): Ws, _: Admin) -> Api<Json<Vec<Secret>>> {
    Ok(Json(state.vault.list(&session.id())?))
}

/// `POST /vault`: a new secret. Its values are written and never answered.
async fn secret_post(
    State(state): App,
    Ws(session): Ws,
    _: Admin,
    Json(draft): Json<Draft>,
) -> Api<(StatusCode, Json<Secret>)> {
    let made = state.vault.save(&session.id(), None, draft)?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// `PUT /vault/{secret}`: what is named changes; a field that is not named keeps its value.
async fn secret_put(
    State(state): App,
    Ws(session): Ws,
    _: Admin,
    UrlPath((_, secret)): UrlPath<(String, String)>,
    Json(draft): Json<Draft>,
) -> Api<Json<Secret>> {
    Ok(Json(state.vault.save(
        &session.id(),
        Some(&secret),
        draft,
    )?))
}

async fn secret_delete(
    State(state): App,
    Ws(session): Ws,
    _: Admin,
    UrlPath((_, secret)): UrlPath<(String, String)>,
) -> Api<StatusCode> {
    state.vault.remove(&session.id(), &secret)?;
    Ok(StatusCode::NO_CONTENT)
}

/// What a value is bound to: sealed for one field of one secret of one workspace, it opens
/// nowhere else.
fn bound(workspace: &str, id: &str, field: &str) -> Vec<u8> {
    format!("otake-vault\n{workspace}\n{id}\n{field}").into_bytes()
}

fn seal(key: &LessSafeKey, workspace: &str, id: &str, field: &str, value: &str) -> Result<Sealed> {
    let mut nonce = [0u8; NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| Error::Internal("no random bytes to seal a secret with".into()))?;
    let mut data = value.as_bytes().to_vec();
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::from(bound(workspace, id, field)),
        &mut data,
    )
    .map_err(|_| Error::Internal("the secret could not be sealed".into()))?;
    let b64 = base64::engine::general_purpose::STANDARD;
    Ok(Sealed {
        nonce: b64.encode(nonce),
        data: b64.encode(data),
    })
}

fn open(
    key: &LessSafeKey,
    workspace: &str,
    id: &str,
    field: &str,
    sealed: &Sealed,
) -> Result<String> {
    let damaged = || {
        Error::Internal(
            "a secret of the vault cannot be opened: its file or the vault's key was changed"
                .into(),
        )
    };
    let b64 = base64::engine::general_purpose::STANDARD;
    let nonce: [u8; NONCE_LEN] = b64
        .decode(&sealed.nonce)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(damaged)?;
    let mut data = b64.decode(&sealed.data).map_err(|_| damaged())?;
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(bound(workspace, id, field)),
            &mut data,
        )
        .map_err(|_| damaged())?;
    String::from_utf8(plain.to_vec()).map_err(|_| damaged())
}

/// Writes a new file that only its owner can read.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(name: &str, sites: &[&str]) -> Draft {
        Draft {
            name: Some(name.to_owned()),
            sites: Some(sites.iter().map(|site| (*site).to_owned()).collect()),
            fields: BTreeMap::from([
                ("username".to_owned(), Some("budi".to_owned())),
                ("password".to_owned(), Some("rahasia-123".to_owned())),
            ]),
            ..Draft::default()
        }
    }

    /// A secret is kept sealed, shown without its values, and opened only for a page of one
    /// of its sites.
    #[test]
    fn a_secret_is_sealed_and_opens_only_for_its_sites() {
        let dir = tempfile::tempdir().expect("a folder");
        let vault = Vault::new(dir.path().join("vault"));
        let made = vault
            .save(
                "w1",
                None,
                login(
                    "Epicor",
                    &["https://Epicor.Example.com/login", "*.erp.example.com"],
                ),
            )
            .expect("saved");
        assert_eq!(made.sites, ["epicor.example.com", "*.erp.example.com"]);
        assert_eq!(made.fields, ["password", "username"]);
        assert_eq!(made.agents, Use::Ask);

        // Nothing on disk and nothing shown holds a value.
        let on_disk = std::fs::read_to_string(dir.path().join("vault/w1.json")).expect("a file");
        assert!(!on_disk.contains("rahasia-123") && !on_disk.contains("budi"));
        let shown = serde_json::to_string(&vault.list("w1").expect("listed")).expect("json");
        assert!(!shown.contains("rahasia-123") && !shown.contains("budi"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for file in ["vault/key", "vault/w1.json"] {
                let mode = std::fs::metadata(dir.path().join(file))
                    .expect("there")
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o600, "{file}");
            }
        }

        let password = |host: &str| vault.reveal("w1", &made.id, "password", host);
        assert_eq!(
            password("epicor.example.com").expect("its site"),
            "rahasia-123"
        );
        assert_eq!(
            password("eu.erp.example.com").expect("below the pattern"),
            "rahasia-123"
        );
        for elsewhere in [
            "evil.example.net",
            "erp.example.com",
            "epicor.example.com.evil.net",
        ] {
            let refused = password(elsewhere);
            assert!(
                matches!(refused, Err(Error::Invalid(_))),
                "{elsewhere}: {refused:?}"
            );
        }
        assert!(vault.find("w1", "epicor").expect("by name").used.is_some());
        // Another workspace has another vault.
        assert!(vault.list("w2").expect("listed").is_empty());
        assert!(vault
            .reveal("w2", &made.id, "password", "epicor.example.com")
            .is_err());
    }

    /// A change keeps the fields it does not name, an empty one is removed, and a secret
    /// without a site, a field or a name of its own is refused.
    #[test]
    fn a_change_keeps_what_it_does_not_name() {
        let dir = tempfile::tempdir().expect("a folder");
        let vault = Vault::new(dir.path().join("vault"));
        let made = vault
            .save("w1", None, login("Epicor", &["epicor.example.com"]))
            .expect("saved");

        let changed = vault
            .save(
                "w1",
                Some(&made.id),
                Draft {
                    agents: Some(Use::Free),
                    fields: BTreeMap::from([
                        ("password".to_owned(), Some("baru-456".to_owned())),
                        ("username".to_owned(), None),
                    ]),
                    ..Draft::default()
                },
            )
            .expect("changed");
        assert_eq!(changed.agents, Use::Free);
        let field = |name: &str| vault.reveal("w1", &made.id, name, "epicor.example.com");
        assert_eq!(field("password").expect("the new one"), "baru-456");
        assert_eq!(field("username").expect("kept"), "budi");

        let no_site = vault.save("w1", None, login("Another", &[]));
        assert!(matches!(no_site, Err(Error::Invalid(_))), "{no_site:?}");
        let everything = vault.save("w1", None, login("Another", &["*.com"]));
        assert!(
            matches!(everything, Err(Error::Invalid(_))),
            "{everything:?}"
        );
        let twice = vault.save("w1", None, login("epicor", &["a.example.com"]));
        assert!(matches!(twice, Err(Error::Conflict(_))), "{twice:?}");
        let emptied = vault.save(
            "w1",
            Some(&made.id),
            Draft {
                fields: BTreeMap::from([
                    ("password".to_owned(), Some(String::new())),
                    ("username".to_owned(), Some(String::new())),
                ]),
                ..Draft::default()
            },
        );
        assert!(matches!(emptied, Err(Error::Invalid(_))), "{emptied:?}");
        // A refused change changed nothing.
        assert_eq!(field("password").expect("still there"), "baru-456");

        // A value sealed for one field does not open as another.
        let path = dir.path().join("vault/w1.json");
        let mut kept: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).expect("a file")).expect("json");
        let password = kept[0]["fields"]["password"].clone();
        kept[0]["fields"]["username"] = password;
        std::fs::write(&path, serde_json::to_vec(&kept).expect("json")).expect("written");
        assert!(matches!(field("username"), Err(Error::Internal(_))));

        vault.remove("w1", &made.id).expect("removed");
        assert!(vault.list("w1").expect("listed").is_empty());
    }
}
