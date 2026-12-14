//! A plugin that does nothing useful. The host's tests build it for WebAssembly and run it,
//! so that the SDK and the host are tested against each other and not each against itself.

use otake_plugin_sdk::agents::{self, Agents};
use otake_plugin_sdk::connector::{self, Connector, Entry, Link, RemoteFolder, Stored, Upload};
use otake_plugin_sdk::host::{self, files, http, state};
use otake_plugin_sdk::processor::{self, Processor};
use otake_plugin_sdk::tools::{self, Tools};
use otake_plugin_sdk::views::{
    self, Action, Block, Context, Field, Figure, Outcome, Rendered, View, Views,
};
use otake_plugin_sdk::{
    export, json, serde_json, Agent, Describe, Error, Plugin, Result, Tool, Value,
};

#[derive(Default)]
pub struct Sample {
    calls: u64,
}

impl Plugin for Sample {
    fn describe(&mut self) -> Result<Describe> {
        Ok(Describe {
            tools: vec![
                Tool {
                    name: "count".to_owned(),
                    description: "How often this instance was called.".to_owned(),
                    schema: json!({"type": "object", "properties": {}}),
                    changes: false,
                },
                Tool {
                    name: "note".to_owned(),
                    description: "Write a file into a folder the workspace handed over.".to_owned(),
                    schema: json!({
                        "type": "object",
                        "required": ["path", "text"],
                        "properties": {"path": {"type": "string"}, "text": {"type": "string"}},
                    }),
                    changes: true,
                },
                Tool {
                    name: "recite".to_owned(),
                    description: "Say which files came with the request and how large each is."
                        .to_owned(),
                    schema: json!({"type": "object", "properties": {}}),
                    changes: false,
                },
            ],
            agents: vec![Agent {
                id: "helper".to_owned(),
                name: "Sample helper".to_owned(),
                description: "Says what came with a request.".to_owned(),
                instructions: "You recite what a request brought along, with the tool recite."
                    .to_owned(),
                tools: vec!["recite".to_owned()],
                suggestions: vec!["What did I attach?".to_owned()],
            }],
            processors: vec!["sample".to_owned()],
            views: vec![
                View {
                    id: "about".to_owned(),
                    title: "About the sample".to_owned(),
                    place: "settings".to_owned(),
                },
                View {
                    id: "board".to_owned(),
                    title: "Board".to_owned(),
                    place: "page".to_owned(),
                },
                View {
                    id: "glance".to_owned(),
                    title: "Sample at a glance".to_owned(),
                    place: "home".to_owned(),
                },
                View {
                    id: "line".to_owned(),
                    title: "Sample".to_owned(),
                    place: "status".to_owned(),
                },
                View {
                    id: "info".to_owned(),
                    title: "What the sample knows".to_owned(),
                    place: "file".to_owned(),
                },
            ],
        })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.calls += 1;
        if let Some(answer) = connector::dispatch(self, method, &params) {
            return answer;
        }
        if let Some(answer) = tools::dispatch(self, method, &params) {
            return answer;
        }
        if let Some(answer) = agents::dispatch(self, method, &params) {
            return answer;
        }
        if let Some(answer) = processor::dispatch(self, method, &params) {
            return answer;
        }
        if let Some(answer) = views::dispatch(self, method, &params) {
            return answer;
        }
        match method {
            "echo" => Ok(params),
            "count" => Ok(json!(self.calls)),
            // Hands a call on to the host as it is.
            "host" => host::call(
                params["method"].as_str().unwrap_or_default(),
                params["params"].clone(),
            ),
            // The typed side of the SDK: store, clock, a request, a file there and back.
            "tour" => {
                let url = params["url"].as_str().unwrap_or_default();
                let path = params["path"].as_str().unwrap_or_default();
                let visits = state::get::<u64>("visits")?.unwrap_or(0) + 1;
                state::set("visits", &visits)?;
                let answer = http::Request::get(url).header("x-sample", "tour").send()?;
                files::write(path, &[0xff, 0x00, 0x7f])?;
                let back = files::read(path)?;
                Ok(json!({
                    "visits": visits,
                    "clock": host::now() > 0,
                    "status": answer.status,
                    "body": answer.text(),
                    "file": back,
                    "listed": files::list(params["folder"].as_str().unwrap_or_default())?.len(),
                }))
            }
            "fail" => Err(Error::conflict("on purpose")),
            "panic" => panic!("on purpose"),
            "spin" => {
                let mut turns = 0u64;
                loop {
                    turns = turns.wrapping_add(1);
                    std::hint::black_box(turns);
                }
            }
            "hog" => {
                let mut kept = Vec::new();
                loop {
                    kept.push(vec![1u8; 1024 * 1024]);
                    std::hint::black_box(&kept);
                }
            }
            other => Err(Error::not_found(format!(
                "the sample has no method `{other}`"
            ))),
        }
    }
}

impl Tools for Sample {
    fn call(&mut self, name: &str, args: &Value) -> Result<String> {
        match name {
            "count" => Ok(format!("Called {} times.", self.calls)),
            "note" => {
                let path = args["path"].as_str().unwrap_or_default();
                files::write(path, args["text"].as_str().unwrap_or_default().as_bytes())?;
                Ok(format!("Wrote {path}."))
            }
            "recite" => {
                let mut lines = Vec::new();
                for attached in tools::attached() {
                    let size = files::stat(&attached.file)?.map_or(0, |info| info.size);
                    lines.push(format!("{} has {size} bytes.", attached.path));
                }
                Ok(match lines.is_empty() {
                    true => "Nothing came with the request.".to_owned(),
                    false => lines.join(" "),
                })
            }
            other => Err(Error::not_found(format!(
                "the sample has no tool `{other}`"
            ))),
        }
    }

    fn preview(&mut self, name: &str, args: &Value) -> Result<String> {
        Ok(match name {
            "note" => format!("Write {}", args["path"].as_str().unwrap_or_default()),
            other => other.to_owned(),
        })
    }
}

impl Agents for Sample {
    fn brief(&mut self, agent: &str) -> Result<String> {
        Ok(format!(
            "The sample's {agent} was asked after {} calls.",
            self.calls
        ))
    }
}

impl Views for Sample {
    fn render(&mut self, view: &str, context: &Context) -> Result<Rendered> {
        let text = |title: &str, text: String| Rendered {
            title: title.to_owned(),
            blocks: vec![Block::Text { text }],
            ..Rendered::default()
        };
        match view {
            "glance" => Ok(Rendered {
                title: "Sample at a glance".to_owned(),
                blocks: vec![Block::Stats {
                    items: vec![Figure {
                        label: "Calls".to_owned(),
                        value: self.calls.to_string(),
                        note: Some("since this instance started".to_owned()),
                    }],
                }],
                ..Rendered::default()
            }),
            "line" => Ok(text(
                "Sample",
                format!("Sample: called {} times.", self.calls),
            )),
            "info" => Ok(text(
                "What the sample knows",
                format!("This is {}.", context.path.as_deref().unwrap_or("no file")),
            )),
            "about" => Ok(Rendered {
                title: "About the sample".to_owned(),
                blocks: vec![Block::Text {
                    text: format!("Called {} times.", self.calls),
                }],
                fields: vec![Field::new(
                    "text",
                    "greeting",
                    "Greeting",
                    state::get::<String>("greeting")?.unwrap_or_default(),
                )],
                actions: vec![Action {
                    id: "save".to_owned(),
                    label: "Save".to_owned(),
                    confirm: None,
                    primary: true,
                }],
                refresh: None,
            }),
            "board" => {
                let mut blocks = vec![Block::Stats {
                    items: vec![Figure {
                        label: "Calls".to_owned(),
                        value: self.calls.to_string(),
                        note: None,
                    }],
                }];
                // The first video or picture of the folders it was handed, played on the page.
                let handed = files::folders().unwrap_or_default();
                let shown = handed
                    .iter()
                    .filter_map(|folder| files::list(folder).ok())
                    .flatten()
                    .find(|file| {
                        let path = file.path.to_ascii_lowercase();
                        !file.folder
                            && [".mp4", ".png", ".jpg"]
                                .iter()
                                .any(|end| path.ends_with(end))
                    });
                if let Some(file) = shown {
                    blocks.push(Block::Media { path: file.path });
                }
                Ok(Rendered {
                    title: "Board".to_owned(),
                    blocks,
                    fields: Vec::new(),
                    actions: vec![Action {
                        id: "clear".to_owned(),
                        label: "Clear".to_owned(),
                        confirm: Some("Clear the greeting?".to_owned()),
                        primary: false,
                    }],
                    refresh: None,
                })
            }
            other => Err(Error::not_found(format!(
                "the sample has no view `{other}`"
            ))),
        }
    }

    fn action(&mut self, view: &str, action: &str, context: &Context) -> Result<Outcome> {
        match (view, action) {
            ("about", "save") => {
                state::set("greeting", &context.text("greeting"))?;
                Ok(Outcome {
                    message: Some("Saved.".to_owned()),
                    view: Some(self.render(view, context)?),
                })
            }
            ("board", "clear") => {
                state::delete("greeting")?;
                Ok(Outcome {
                    message: Some("Cleared.".to_owned()),
                    view: None,
                })
            }
            _ => Err(Error::not_found(format!("{view} has no action `{action}`"))),
        }
    }
}

/// Reads files of the kind `sample`: their text in capitals. One that says "unreadable" is.
impl Processor for Sample {
    fn text(&mut self, file: &processor::File) -> Result<String> {
        let content = String::from_utf8_lossy(&file.read()?).into_owned();
        if content == "unreadable" {
            return Err(Error::invalid("this file cannot be read"));
        }
        Ok(format!(
            "{}\n\n(read by the sample: {})",
            content.to_uppercase(),
            file.name
        ))
    }
}

/// A connector to a small store over HTTP that the tests run: the id of the linked folder is
/// the store's address.
impl Connector for Sample {
    fn browse(&mut self, parent: Option<&str>) -> Result<Vec<RemoteFolder>> {
        // The store's address is the folder's id: a setting names it, for trying the sample
        // against a store on one's own machine.
        let store = host::setting("store")
            .ok()
            .flatten()
            .unwrap_or_else(|| "root".to_owned());
        Ok(match parent {
            // A place that only holds folders, as a store with shared folders has one.
            None => vec![
                RemoteFolder::new(store, "Bucket"),
                RemoteFolder::container("shared", "Shared with me"),
            ],
            Some("shared") => vec![RemoteFolder::new(store, "Bucket, as shared")],
            Some(_) => Vec::new(),
        })
    }

    fn find(&mut self, address: &str) -> Result<RemoteFolder> {
        // The sample's store is its address.
        if address.starts_with("http://") || address.starts_with("https://") {
            return Ok(RemoteFolder::new(address.trim_end_matches('/'), "Bucket"));
        }
        Err(Error::not_found(format!(
            "the sample knows no store at `{address}`"
        )))
    }

    fn list(&mut self, link: &Link) -> Result<Vec<Entry>> {
        let answer = http::Request::get(format!("{}/list", link.remote.id)).send()?;
        let mut listed: Value = answer.json()?;
        serde_json::from_value(listed["entries"].take())
            .map_err(|e| Error::unavailable(format!("the store lists something else: {e}")))
    }

    fn fetch(&mut self, link: &Link, entry: &Entry, to: &str) -> Result<()> {
        let address = format!("{}/file?path={}", link.remote.id, http::encode(&entry.path));
        let fetched = http::Request::get(address).download(to)?;
        match fetched.status {
            200 => Ok(()),
            404 => Err(Error::not_found("the store has no such file any more")),
            other => Err(Error::unavailable(format!("the store answered {other}"))),
        }
    }

    fn store(&mut self, link: &Link, upload: &Upload) -> Result<Stored> {
        let address = format!(
            "{}/file?path={}&base={}",
            link.remote.id,
            http::encode(&upload.path),
            http::encode(upload.base.as_deref().unwrap_or_default()),
        );
        let sent = http::Request::new("PUT", address).upload(&upload.from)?;
        match sent.status {
            200 => sent.json(),
            400 => Err(Error::invalid("the store does not take this file")),
            409 => Err(Error::conflict("the store holds another version by now")),
            other => Err(Error::unavailable(format!("the store answered {other}"))),
        }
    }

    fn remove(&mut self, link: &Link, entry: &Entry) -> Result<()> {
        let address = format!("{}/file?path={}", link.remote.id, http::encode(&entry.path));
        match http::Request::new("DELETE", address).send()?.status {
            200 | 204 | 404 => Ok(()),
            other => Err(Error::unavailable(format!("the store answered {other}"))),
        }
    }

    fn rename(&mut self, link: &Link, entry: &Entry, to: &str) -> Result<Stored> {
        let address = format!(
            "{}/move?path={}&to={}&base={}",
            link.remote.id,
            http::encode(&entry.path),
            http::encode(to),
            http::encode(&entry.version),
        );
        let moved = http::Request::new("POST", address).send()?;
        match moved.status {
            200 => moved.json(),
            400 => Err(Error::invalid("the store does not take this name")),
            404 => Err(Error::not_found("the store has no such file any more")),
            409 => Err(Error::conflict("the store holds another version by now")),
            other => Err(Error::unavailable(format!("the store answered {other}"))),
        }
    }
}

export!(Sample);

/// The sample as a program of its own, for the tests of plugins that are.
#[cfg(not(target_arch = "wasm32"))]
pub fn serve_native() {
    otake_plugin_sdk::native::serve::<Sample>();
}
