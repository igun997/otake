//! The sign-in Otake runs for a plugin: OAuth 2.0 with an authorization code.
//!
//! The plugin's manifest names the provider's endpoints and scopes; the installation's admin
//! fills in the client id and secret of their own OAuth client, or, for a provider that
//! registers clients itself (`register`), Otake registers one at the first sign-in and uses
//! it without a secret, with PKCE. Otake sends the browser to
//! the provider, takes the code at its own address, trades it for tokens and keeps them with
//! the workspace. The plugin asks for requests with `auth` and never holds a token itself.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use base64::Engine as _;
use otake_core::{now_ms, Error, Result};
use otake_plugin::OAuth;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use crate::storage::lock;

const ACCOUNT: &str = "account.json";
const REGISTERED: &str = "client.json";
/// The path the provider sends the browser back to, below this Otake's address.
pub const CALLBACK: &str = "/api/plugins/oauth/callback";
/// A sign-in that was started is finished within this long, or started again.
const PENDING_MS: i64 = 10 * 60 * 1000;
/// An access token is refreshed this long before it runs out.
const MARGIN_MS: i64 = 60 * 1000;

/// Who is signed in for a plugin in a workspace, and the tokens. Kept in the workspace's
/// `.otake` folder, readable by the owner only; never answered by the API.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix milliseconds at which the access token runs out.
    pub expires: i64,
    /// What the plugin says the account is called.
    pub name: String,
    pub since: i64,
}

impl Account {
    pub fn load(dir: &Path) -> Option<Account> {
        let bytes = std::fs::read(dir.join(ACCOUNT)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let staged = dir.join(format!("{ACCOUNT}.tmp"));
        let bytes = serde_json::to_vec(self).map_err(|e| Error::internal(e.to_string()))?;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        std::io::Write::write_all(&mut options.open(&staged)?, &bytes)?;
        Ok(std::fs::rename(staged, dir.join(ACCOUNT))?)
    }

    pub fn forget(dir: &Path) {
        let _ = std::fs::remove_file(dir.join(ACCOUNT));
    }
}

/// The client Otake registered at a provider for a plugin in a workspace. Kept beside the
/// account, readable by the owner only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Registered {
    /// The redirect address it was registered with: another address needs another client.
    pub redirect: String,
    pub client_id: String,
    pub client_secret: String,
}

impl Registered {
    pub fn load(dir: &Path) -> Option<Registered> {
        let text = std::fs::read_to_string(dir.join(REGISTERED)).ok()?;
        serde_json::from_str(&text).ok()
    }

    fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let staged = dir.join(format!("{REGISTERED}.new"));
        std::fs::write(&staged, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(std::fs::rename(staged, dir.join(REGISTERED))?)
    }
}

/// Registers a client of this Otake at the provider (RFC 7591) and keeps it in `dir`: a
/// public client that signs in with a code and PKCE and is sent back to `redirect`.
pub async fn register(
    oauth: &OAuth,
    base: Option<&str>,
    redirect: &str,
    dir: &Path,
) -> Result<Registered> {
    let Some(address) = &oauth.register else {
        return Err(Error::internal("the plugin's sign-in registers no client"));
    };
    let response = http()?
        .post(reached(base, address))
        .json(&serde_json::json!({
            "client_name": "Otake",
            "redirect_uris": [redirect],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        }))
        .send()
        .await
        .map_err(|e| Error::unavailable(format!("could not reach the sign-in service: {e}")))?;
    let status = response.status();
    let said: serde_json::Value = response.json().await.unwrap_or_default();
    let Some(id) = said["client_id"].as_str().filter(|id| !id.is_empty()) else {
        let reason = said["error_description"]
            .as_str()
            .or_else(|| said["error"].as_str())
            .unwrap_or("no reason given");
        return Err(Error::unavailable(format!(
            "the sign-in service did not register Otake ({status}): {reason}"
        )));
    };
    let registered = Registered {
        redirect: redirect.to_owned(),
        client_id: id.to_owned(),
        client_secret: said["client_secret"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    };
    registered.save(dir)?;
    Ok(registered)
}

/// An address of the provider as it is reached: tests and plugin authors stand a service of
/// their own in its place.
fn reached(base: Option<&str>, address: &str) -> String {
    match (base, url::Url::parse(address)) {
        (Some(base), Ok(url)) => format!("{base}{}", url.path()),
        _ => address.to_owned(),
    }
}

/// The OAuth client of an installation and the provider it talks to.
#[derive(Clone)]
pub struct Client {
    pub oauth: OAuth,
    pub id: String,
    pub secret: String,
    /// Tests put a provider of their own in place of the manifest's hosts.
    pub base: Option<String>,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<i64>,
}

impl Client {
    /// The client of a plugin, when its manifest has a sign-in and there is a client to sign
    /// in with: the one the admin filled in, or the one Otake registered at a provider that
    /// registers clients itself.
    pub fn of(
        oauth: Option<&OAuth>,
        settings: &std::collections::BTreeMap<String, String>,
        registered: Option<Registered>,
        base: Option<String>,
    ) -> Option<Client> {
        let oauth = oauth?.clone();
        let filled = |key: &str| settings.get(key).filter(|value| !value.is_empty()).cloned();
        let (id, secret) = match (filled("client_id"), filled("client_secret")) {
            (Some(id), Some(secret)) => (id, secret),
            // A public client an admin made by hand at such a provider.
            (Some(id), None) if oauth.register.is_some() => (id, String::new()),
            _ if oauth.register.is_some() => {
                let registered = registered?;
                (registered.client_id, registered.client_secret)
            }
            _ => return None,
        };
        Some(Client {
            oauth,
            id,
            secret,
            base,
        })
    }

    /// An endpoint of the provider as it is reached.
    fn endpoint(&self, address: &str) -> String {
        reached(self.base.as_deref(), address)
    }

    /// Where the browser goes to sign in.
    pub fn authorize_url(&self, redirect: &str, state: &str, verifier: &str) -> Result<String> {
        let mut url = url::Url::parse(&self.endpoint(&self.oauth.authorize))
            .map_err(|_| Error::internal("the sign-in address of the plugin is not a URL"))?;
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(sha2::Sha256::digest(verifier.as_bytes()));
        {
            let mut query = url.query_pairs_mut();
            // The plugin's own parameters first: what Otake sets is not theirs to replace.
            for (key, value) in &self.oauth.params {
                query.append_pair(key, value);
            }
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", &self.id)
                .append_pair("redirect_uri", redirect)
                .append_pair("scope", &self.oauth.scopes.join(" "))
                .append_pair("state", state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
        }
        Ok(url.into())
    }

    async fn token(&self, form: &[(&str, &str)]) -> Result<Tokens> {
        // A public client has no secret to send. A provider that asks which resource the
        // tokens are for (RFC 8707) is told here as in the authorization request.
        let mut form: Vec<(&str, &str)> = form
            .iter()
            .copied()
            .filter(|(key, value)| *key != "client_secret" || !value.is_empty())
            .collect();
        if let Some(resource) = self.oauth.params.get("resource") {
            form.push(("resource", resource));
        }
        let response = http()?
            .post(self.endpoint(&self.oauth.token))
            .form(&form)
            .send()
            .await
            .map_err(|e| Error::unavailable(format!("could not reach the sign-in service: {e}")))?;
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            // Providers answer `{"error": ..., "error_description": ...}`.
            let said: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let reason = said["error_description"]
                .as_str()
                .or_else(|| said["error"].as_str())
                .unwrap_or("no reason given");
            return Err(if said["error"] == "invalid_grant" {
                Error::conflict(format!("the sign-in is no longer accepted: {reason}"))
            } else {
                Error::unavailable(format!("the sign-in service answered {status}: {reason}"))
            });
        }
        serde_json::from_str(&body).map_err(|_| {
            Error::unavailable("the sign-in service answered something that is not tokens")
        })
    }

    /// Trades the code the provider sent back for tokens.
    pub async fn redeem(&self, code: &str, redirect: &str, verifier: &str) -> Result<Account> {
        let tokens = self
            .token(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", redirect),
                ("client_id", &self.id),
                ("client_secret", &self.secret),
                ("code_verifier", verifier),
            ])
            .await?;
        let now = now_ms();
        Ok(Account {
            access_token: tokens.access_token,
            refresh_token: tokens.refresh_token.unwrap_or_default(),
            expires: now + tokens.expires_in.unwrap_or(3600) * 1000,
            name: String::new(),
            since: now,
        })
    }

    /// The access token of the account kept in `dir`, refreshed when it is about to run out.
    pub async fn access_token(&self, dir: &Path) -> Result<String> {
        let Some(mut account) = Account::load(dir) else {
            return Err(Error::unavailable("nobody is signed in for this plugin"));
        };
        if account.expires - now_ms() > MARGIN_MS {
            return Ok(account.access_token);
        }
        if account.refresh_token.is_empty() {
            return Err(Error::unavailable(
                "the sign-in ran out and cannot be renewed: sign in again",
            ));
        }
        let renewed = self
            .token(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &account.refresh_token),
                ("client_id", &self.id),
                ("client_secret", &self.secret),
            ])
            .await;
        let tokens = match renewed {
            Ok(tokens) => tokens,
            // Taken back at the provider, or run out: the account is of no use any more.
            Err(Error::Conflict(reason)) => {
                Account::forget(dir);
                return Err(Error::unavailable(format!("{reason}. Sign in again.")));
            }
            Err(e) => return Err(e),
        };
        account.access_token = tokens.access_token;
        account.expires = now_ms() + tokens.expires_in.unwrap_or(3600) * 1000;
        // Some providers hand out a new refresh token each time.
        if let Some(refresh) = tokens.refresh_token.filter(|token| !token.is_empty()) {
            account.refresh_token = refresh;
        }
        account.save(dir)?;
        Ok(account.access_token)
    }

    /// Takes the sign-in back at the provider, as far as the provider lets it.
    pub async fn revoke(&self, account: &Account) {
        let Some(revoke) = &self.oauth.revoke else {
            return;
        };
        let token = if account.refresh_token.is_empty() {
            &account.access_token
        } else {
            &account.refresh_token
        };
        let Ok(http) = http() else { return };
        // A public client says which client it is; one with a secret is not asked.
        let mut form = vec![("token", token.as_str())];
        if self.secret.is_empty() {
            form.push(("client_id", self.id.as_str()));
        }
        let sent = http.post(self.endpoint(revoke)).form(&form).send().await;
        if let Err(e) = sent {
            tracing::debug!("the sign-in could not be taken back at the provider: {e}");
        }
    }
}

fn http() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| Error::internal(format!("cannot start the network: {e}")))
}

/// A sign-in the browser has not come back from yet.
#[derive(Clone)]
pub struct Started {
    pub workspace: String,
    pub plugin: String,
    pub redirect: String,
    pub verifier: String,
    at: i64,
}

/// The sign-ins under way, by the `state` the provider hands back.
#[derive(Default)]
pub struct Pending {
    started: Mutex<HashMap<String, Started>>,
}

impl Pending {
    /// Notes a sign-in and answers its `state` and its PKCE verifier.
    pub fn start(&self, workspace: &str, plugin: &str, redirect: &str) -> (String, String) {
        let secret = || {
            format!(
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            )
        };
        let (state, verifier) = (secret(), secret());
        let now = now_ms();
        let mut started = lock(&self.started);
        started.retain(|_, pending| now - pending.at < PENDING_MS);
        started.insert(
            state.clone(),
            Started {
                workspace: workspace.to_owned(),
                plugin: plugin.to_owned(),
                redirect: redirect.to_owned(),
                verifier: verifier.clone(),
                at: now,
            },
        );
        (state, verifier)
    }

    /// The sign-in `state` belongs to. It is taken out: a state works once.
    pub fn finish(&self, state: &str) -> Option<Started> {
        let pending = lock(&self.started).remove(state)?;
        (now_ms() - pending.at < PENDING_MS).then_some(pending)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::sync::Arc;

    use axum::extract::{Form, State};
    use serde_json::{json, Value};

    use super::*;

    type Seen = Arc<Mutex<Vec<Value>>>;

    /// A sign-in service that registers clients itself and takes them without a secret.
    async fn provider() -> (String, Seen) {
        let seen = Seen::default();
        let app = axum::Router::new()
            .route(
                "/register",
                axum::routing::post(
                    |State(seen): State<Seen>, axum::Json(asked): axum::Json<Value>| async move {
                        lock(&seen).push(asked);
                        axum::Json(json!({"client_id": "made-here"}))
                    },
                ),
            )
            .route(
                "/token",
                axum::routing::post(
                    |State(seen): State<Seen>, Form(form): Form<HashMap<String, String>>| async move {
                        lock(&seen).push(json!(form));
                        axum::Json(json!({"access_token": "at", "refresh_token": "rt"}))
                    },
                ),
            )
            .with_state(seen.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let address = listener.local_addr().expect("its address");
        tokio::spawn(async move { axum::serve(listener, app).await });
        (format!("http://{address}"), seen)
    }

    /// A provider that registers clients itself: Otake registers one, keeps it, and signs in
    /// with it as a public client, telling which resource the tokens are for.
    #[tokio::test]
    async fn a_client_is_registered_and_signs_in_without_a_secret() {
        let (service, seen) = provider().await;
        let dir = tempfile::tempdir().expect("a folder");
        let oauth = OAuth {
            authorize: "https://id.example.com/authorize".into(),
            token: "https://id.example.com/token".into(),
            revoke: None,
            register: Some("https://id.example.com/register".into()),
            scopes: Vec::new(),
            params: BTreeMap::from([(
                "resource".to_owned(),
                "https://id.example.com/mcp".to_owned(),
            )]),
        };
        let nothing = BTreeMap::new();
        let client =
            |registered| Client::of(Some(&oauth), &nothing, registered, Some(service.clone()));
        assert!(client(None).is_none(), "no client before one is registered");

        let redirect = "https://otake.example.com/api/plugins/oauth/callback";
        let registered = register(&oauth, Some(&service), redirect, dir.path())
            .await
            .expect("registered");
        assert_eq!(registered.client_id, "made-here");
        assert_eq!(Registered::load(dir.path()), Some(registered.clone()));
        let asked = lock(&seen)[0].clone();
        assert_eq!(asked["redirect_uris"], json!([redirect]));
        assert_eq!(asked["token_endpoint_auth_method"], "none");

        let client = client(Some(registered)).expect("a client");
        let url = client
            .authorize_url(redirect, "state", "verifier")
            .expect("an address");
        assert!(url.contains("client_id=made-here"), "{url}");
        let account = client
            .redeem("the-code", redirect, "verifier")
            .await
            .expect("signed in");
        assert_eq!(account.access_token, "at");
        let form = lock(&seen)[1].clone();
        assert_eq!(form["client_id"], "made-here");
        assert_eq!(form["code_verifier"], "verifier");
        assert_eq!(form["resource"], "https://id.example.com/mcp");
        assert!(form.get("client_secret").is_none(), "{form}");
    }
}
