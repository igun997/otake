//! The browser the agent of a workspace uses: a headless one, started for a run and gone with
//! it. `engine` finds and starts the program, `cdp` talks to it, `page` is what the agent's
//! tools work with.

mod cdp;
pub mod engine;
pub mod page;

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};

pub use engine::BrowserSection;
pub use page::{Page, Rules, Seen};

use crate::http::{Admin, Api, ApiError, App};
use crate::state::{AppEvent, AppState};

pub(crate) fn routes() -> Router<Arc<AppState>> {
    Router::new().route("/api/browser", get(browser_get).put(browser_put))
}

async fn shown(state: &AppState) -> Value {
    let config = state.instance().file().browser.clone();
    let found = engine::probe(&config).await;
    json!({
        "engine": if config.chrome() { "chrome" } else { "obscura" },
        "path": config.path,
        "private_network": config.private_network,
        "found": found,
    })
}

/// `GET /api/browser`: which browser the agents use, and whether it was found.
async fn browser_get(State(state): App, _: Admin) -> Json<Value> {
    Json(shown(&state).await)
}

#[derive(Deserialize)]
struct Change {
    engine: Option<String>,
    path: Option<String>,
    private_network: Option<bool>,
}

/// `PUT /api/browser`: what is named changes. The next run uses it.
async fn browser_put(State(state): App, _: Admin, Json(change): Json<Change>) -> Api {
    {
        let mut instance = state.instance();
        let config = &mut instance.file_mut().browser;
        if let Some(engine) = change.engine {
            config.engine = match engine.trim().to_ascii_lowercase().as_str() {
                "" | "obscura" => String::new(),
                "chrome" => "chrome".to_owned(),
                other => {
                    return Err(ApiError::invalid(format!(
                        "`{other}` is not a browser Otake drives: choose obscura or chrome"
                    )))
                }
            };
        }
        if let Some(path) = change.path {
            config.path = path.trim().to_owned();
        }
        if let Some(private_network) = change.private_network {
            config.private_network = private_network;
        }
        instance.save()?;
    }
    state.notify(AppEvent::Requirements);
    Ok(Json(shown(&state).await))
}
