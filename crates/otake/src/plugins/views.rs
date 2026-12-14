//! Views: what a plugin shows in Otake, as data both clients draw with the parts they have.
//!
//! A view is a title, blocks (the agent's: text, figures, bars, a table, files), fields a
//! person fills in, and actions. What a plugin sends is checked here against the limits the
//! clients draw by; it never sends markup or script.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::{Extension, Json};
use otake_core::session::Session;
use otake_core::{paths, Error};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::agent::blocks::{self, cut, Block};
use crate::http::{Api, ApiError, App, Ws};
use crate::state::{AppState, Caller};

const TITLE_MAX: usize = 120;
const LABEL_MAX: usize = 80;
const HINT_MAX: usize = 300;
const VALUE_MAX: usize = 2000;
const FIELDS_MAX: usize = 20;
const ACTIONS_MAX: usize = 8;
const OPTIONS_MAX: usize = 50;
const MESSAGE_MAX: usize = 300;
/// How soon and how late a view may ask to be read again, in seconds.
const REFRESH_MIN: u64 = 2;
const REFRESH_MAX: u64 = 60;
/// Where a view may show.
const PLACES: [&str; 5] = ["settings", "status", "home", "file", "page"];
const KINDS: [&str; 5] = ["text", "secret", "select", "toggle", "folder"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

/// Something a person fills in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub key: String,
    pub label: String,
    /// `text`, `secret`, `select`, `toggle` or `folder`.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub value: Value,
    #[serde(default)]
    pub options: Vec<Choice>,
    #[serde(default)]
    pub hint: Option<String>,
}

/// Something a person can have the plugin do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub confirm: Option<String>,
    #[serde(default)]
    pub primary: bool,
}

/// A view as it shows now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rendered {
    pub title: String,
    pub blocks: Vec<Block>,
    pub fields: Vec<Field>,
    pub actions: Vec<Action>,
    /// The view wants to be read again after this many seconds while it is on screen: it
    /// shows work that goes on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh: Option<u32>,
}

/// A name a plugin gave to a view, a field or an action: short and plain.
fn sound(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 40
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// Whether a declared view is one the clients can place.
pub(super) fn placeable(view: &otake_plugin::protocol::View) -> bool {
    sound(&view.id) && PLACES.contains(&view.place.as_str())
}

/// Checks what a plugin answered for a view and cuts it to what the clients draw.
fn checked(answer: &Value) -> Result<Rendered, Error> {
    let wrong =
        |what: String| Error::unavailable(format!("the plugin's view is not right: {what}"));
    let blocks = match answer.get("blocks") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) if list.is_empty() => Vec::new(),
        Some(given) => blocks::parse(given).map_err(wrong)?,
    };
    let mut fields: Vec<Field> = match answer.get("fields") {
        None | Some(Value::Null) => Vec::new(),
        Some(given) => serde_json::from_value(given.clone()).map_err(|e| wrong(e.to_string()))?,
    };
    let mut actions: Vec<Action> = match answer.get("actions") {
        None | Some(Value::Null) => Vec::new(),
        Some(given) => serde_json::from_value(given.clone()).map_err(|e| wrong(e.to_string()))?,
    };
    if fields.len() > FIELDS_MAX || actions.len() > ACTIONS_MAX {
        return Err(wrong(format!(
            "a view has at most {FIELDS_MAX} fields and {ACTIONS_MAX} actions"
        )));
    }
    for field in &mut fields {
        if field.kind.is_empty() {
            field.kind = "text".to_owned();
        }
        if !sound(&field.key) || !KINDS.contains(&field.kind.as_str()) {
            return Err(wrong(format!("the field `{}`", field.key)));
        }
        field.label = cut(field.label.trim(), LABEL_MAX);
        field.hint = field.hint.take().map(|hint| cut(hint.trim(), HINT_MAX));
        field.value = match (&field.kind[..], &field.value) {
            ("toggle", Value::Bool(on)) => Value::Bool(*on),
            ("toggle", _) => Value::Bool(false),
            // A secret is written and never shown: the plugin says only whether there is one.
            ("secret", _) => Value::String(String::new()),
            (_, Value::String(text)) => Value::String(cut(text, VALUE_MAX)),
            _ => Value::String(String::new()),
        };
        field.options.truncate(OPTIONS_MAX);
        for option in &mut field.options {
            option.label = cut(option.label.trim(), LABEL_MAX);
        }
    }
    for action in &mut actions {
        if !sound(&action.id) {
            return Err(wrong(format!("the action `{}`", action.id)));
        }
        action.label = cut(action.label.trim(), LABEL_MAX);
        action.confirm = action
            .confirm
            .take()
            .map(|confirm| cut(confirm.trim(), HINT_MAX))
            .filter(|confirm| !confirm.is_empty());
    }
    Ok(Rendered {
        title: cut(
            answer["title"].as_str().unwrap_or_default().trim(),
            TITLE_MAX,
        ),
        blocks,
        fields,
        actions,
        refresh: answer["refresh"]
            .as_u64()
            .map(|seconds| seconds.clamp(REFRESH_MIN, REFRESH_MAX) as u32),
    })
}

/// The view `view` of `plugin` in the workspace, when the plugin declares it.
async fn declared(
    state: &AppState,
    session: &Arc<Session>,
    plugin: &str,
    view: &str,
) -> Result<(Arc<super::Live>, otake_plugin::protocol::View), Error> {
    let live = state.plugins.live(state, session, plugin)?;
    let found = live
        .describe()
        .await?
        .views
        .iter()
        .find(|declared| declared.id == view && placeable(declared))
        .cloned()
        .ok_or_else(|| Error::not_found(format!("{} has no view `{view}`", live.manifest.name)))?;
    Ok((live, found))
}

fn names(params: &BTreeMap<String, String>, name: &str) -> String {
    params.get(name).cloned().unwrap_or_default()
}

/// The file a view is about, when it is about one.
fn about(path: Option<&str>) -> Result<Option<String>, Error> {
    path.filter(|path| !path.is_empty())
        .map(paths::normalize_entry)
        .transpose()
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct RenderQuery {
    /// The file a `file` view is about.
    path: Option<String>,
}

/// `GET /api/w/{id}/plugins/{plugin}/views/{view}`: the view as it shows now.
pub(super) async fn render(
    State(state): App,
    Ws(session): Ws,
    Path(params): Path<BTreeMap<String, String>>,
    Query(query): Query<RenderQuery>,
) -> Api {
    let view = names(&params, "view");
    let (live, _) = declared(&state, &session, &names(&params, "plugin"), &view).await?;
    let answer = live
        .call(
            "view.render",
            json!({"view": view, "path": about(query.path.as_deref())?, "values": {}}),
        )
        .await?;
    Ok(Json(json!(checked(&answer)?)))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct ActionBody {
    /// What the fields hold, by key.
    values: BTreeMap<String, Value>,
    path: Option<String>,
}

/// `POST /api/w/{id}/plugins/{plugin}/views/{view}/actions/{action}`: has the plugin do
/// something. A view that shows with the plugin's settings is an admin's to act on.
pub(super) async fn act(
    State(state): App,
    Ws(session): Ws,
    Extension(caller): Extension<Caller>,
    Path(params): Path<BTreeMap<String, String>>,
    body: Option<Json<ActionBody>>,
) -> Api {
    let view = names(&params, "view");
    let (live, declared) = declared(&state, &session, &names(&params, "plugin"), &view).await?;
    if declared.place == "settings" && !caller.admin() {
        return Err(ApiError::forbidden("this needs an admin token"));
    }
    let body = body.map(|Json(body)| body).unwrap_or_default();
    let answer = live
        .call(
            "view.action",
            json!({
                "view": view,
                "action": names(&params, "action"),
                "path": about(body.path.as_deref())?,
                "values": body.values,
            }),
        )
        .await?;
    let message = answer["message"]
        .as_str()
        .map(|message| cut(message.trim(), MESSAGE_MAX))
        .filter(|message| !message.is_empty());
    let shown = match answer.get("view") {
        None | Some(Value::Null) => None,
        Some(view) => Some(checked(view)?),
    };
    Ok(Json(json!({"message": message, "view": shown})))
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode};

    use super::*;
    use crate::uploads::testing::{call, As};

    /// A plugin's view is data that Otake checks: it is drawn from what the plugin answers,
    /// an action hands the plugin what the fields hold, and a view among the settings is an
    /// admin's to act on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_view_is_data_and_its_actions_go_to_the_plugin() {
        let root = tempfile::tempdir().expect("a folder");
        let (state, workspace, device) = crate::state::testing::served(root.path()).await;
        crate::plugins::testing::with_sample(&state, &workspace, &[], |manifest| manifest).await;
        let (_, admin) = state
            .instance()
            .add_token("admin", crate::instance::Role::Admin, None)
            .expect("an admin token");
        let (admin, device) = (As::Token(admin), As::Token(device));
        let app = crate::http::router(state.clone());
        let views = format!("/api/w/{workspace}/plugins/sample/views");

        // What the plugin declares shows with the plugin.
        let listed = call(
            &app,
            &device,
            Method::GET,
            &format!("/api/w/{workspace}/plugins"),
            None,
        )
        .await;
        let declared: Vec<(&str, &str)> = listed.body["plugins"][0]["views"]
            .as_array()
            .expect("the views")
            .iter()
            .map(|view| {
                (
                    view["id"].as_str().unwrap_or_default(),
                    view["place"].as_str().unwrap_or_default(),
                )
            })
            .collect();
        assert_eq!(
            declared,
            [
                ("about", "settings"),
                ("board", "page"),
                ("glance", "home"),
                ("line", "status"),
                ("info", "file"),
            ]
        );

        let shown = call(&app, &device, Method::GET, &format!("{views}/about"), None).await;
        assert_eq!(shown.status, StatusCode::OK, "{}", shown.body);
        assert_eq!(shown.body["title"], "About the sample");
        assert_eq!(shown.body["blocks"][0]["type"], "text");
        assert_eq!(shown.body["fields"][0]["key"], "greeting");
        assert_eq!(shown.body["fields"][0]["value"], "");
        assert_eq!(
            shown.body["actions"][0],
            json!({"id": "save", "label": "Save", "confirm": null, "primary": true})
        );

        // Among the settings: an admin's to change.
        let save = json!({"values": {"greeting": "salam"}});
        let refused = call(
            &app,
            &device,
            Method::POST,
            &format!("{views}/about/actions/save"),
            Some(save.clone()),
        )
        .await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN);
        let saved = call(
            &app,
            &admin,
            Method::POST,
            &format!("{views}/about/actions/save"),
            Some(save),
        )
        .await;
        assert_eq!(saved.status, StatusCode::OK, "{}", saved.body);
        assert_eq!(saved.body["message"], "Saved.");
        assert_eq!(saved.body["view"]["fields"][0]["value"], "salam");
        let again = call(&app, &device, Method::GET, &format!("{views}/about"), None).await;
        assert_eq!(again.body["fields"][0]["value"], "salam");

        // A page is anyone's who may change the workspace.
        let board = call(&app, &device, Method::GET, &format!("{views}/board"), None).await;
        assert_eq!(board.body["blocks"][0]["type"], "stats");
        let cleared = call(
            &app,
            &device,
            Method::POST,
            &format!("{views}/board/actions/clear"),
            None,
        )
        .await;
        assert_eq!(cleared.status, StatusCode::OK, "{}", cleared.body);
        assert_eq!(cleared.body["message"], "Cleared.");

        let unknown = call(
            &app,
            &device,
            Method::GET,
            &format!("{views}/nothing"),
            None,
        )
        .await;
        assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    }
}
