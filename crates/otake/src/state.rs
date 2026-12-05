//! What the server holds: its configuration, the open vault (at most one)
//! and the event channel the UI listens on.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use otake_core::adapter::{AdapterContext, AdapterFactory, BuiltinAdapter, KnowledgeAdapter};
use otake_core::app::AppStore;
use otake_core::session::{Event, Session};
use otake_core::settings::{AdapterKind, AdapterSettings};
use otake_core::vault::Vault;
use serde::Serialize;
use tokio::sync::{broadcast, RwLock};

use crate::http::ApiError;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The adapters this build knows. A new knowledge engine is one more arm here.
struct Adapters;

#[async_trait]
impl AdapterFactory for Adapters {
    async fn create(
        &self,
        settings: &AdapterSettings,
        ctx: &AdapterContext,
    ) -> Arc<dyn KnowledgeAdapter> {
        match settings.kind {
            AdapterKind::Uteke => otake_uteke::create(&settings.uteke, ctx).await,
            AdapterKind::Builtin => Arc::new(BuiltinAdapter::new()),
        }
    }

    fn store_id(&self, settings: &AdapterSettings, ctx: &AdapterContext) -> String {
        match settings.kind {
            AdapterKind::Uteke => otake_uteke::store_id(&settings.uteke, ctx),
            AdapterKind::Builtin => "builtin".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct VaultInfo {
    pub name: String,
    pub path: String,
}

pub struct AppState {
    /// The access token; every API call proves knowledge of it.
    pub token: String,
    /// The server was started for one vault: no picker, no folder browsing.
    pub vault_locked: bool,
    pub store: AppStore,
    pub events: broadcast::Sender<Event>,
    session: RwLock<Option<Arc<Session>>>,
    factory: Arc<dyn AdapterFactory>,
}

impl AppState {
    pub fn new(token: String, vault_locked: bool, store: AppStore) -> AppState {
        AppState {
            token,
            vault_locked,
            store,
            events: broadcast::channel(512).0,
            session: RwLock::new(None),
            factory: Arc::new(Adapters),
        }
    }

    /// The open vault, or the `no_vault` error.
    pub async fn session(&self) -> Result<Arc<Session>, ApiError> {
        self.session
            .read()
            .await
            .clone()
            .ok_or_else(ApiError::no_vault)
    }

    pub async fn vault_info(&self) -> Option<VaultInfo> {
        self.session.read().await.as_ref().map(|s| info(s.vault()))
    }

    /// Open `vault`, closing the one that was open.
    pub async fn open_vault(&self, vault: Vault) -> otake_core::Result<VaultInfo> {
        let mut slot = self.session.write().await;
        if let Some(old) = slot.take() {
            old.close().await;
        }
        let vault_info = info(&vault);
        let root = vault.root().to_path_buf();
        let session = Session::open(vault, self.factory.clone(), self.events.clone()).await?;
        if let Err(e) = self.store.touch(&vault_info.name, &root) {
            tracing::warn!("could not record the vault in the recent list: {e}");
        }
        *slot = Some(session);
        let _ = self.events.send(Event::Vault);
        Ok(vault_info)
    }

    pub async fn open_path(&self, path: &Path) -> otake_core::Result<VaultInfo> {
        self.open_vault(Vault::open(path)?).await
    }

    pub async fn close_vault(&self) {
        if let Some(old) = self.session.write().await.take() {
            old.close().await;
            let _ = self.events.send(Event::Vault);
        }
    }
}

fn info(vault: &Vault) -> VaultInfo {
    VaultInfo {
        name: vault.name().to_string(),
        path: vault.root().to_string_lossy().into_owned(),
    }
}
