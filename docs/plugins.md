# Plugins

A plugin adds something Otake does not do by itself: it keeps a folder in step with a store
outside (Google Drive, say), gives the workspace's agent tools, reads a kind of file Otake has
no reader for, or shows a view of its own. A plugin is a repository on GitHub. Otake installs
it from the repository's releases and keeps it up to date from there. A marketplace is a list
of plugins to choose from.

- [Using plugins](#using-plugins)
- [Marketplaces](#marketplaces)
- [What a plugin can and cannot do](#what-a-plugin-can-and-cannot-do)
- [Writing a plugin](#writing-a-plugin)
- [The manifest](#the-manifest)
- [The protocol](#the-protocol)
- [Testing a plugin](#testing-a-plugin)
- [Publishing](#publishing)

## Using plugins

**Install.** An admin opens **Settings, Plugin marketplace**. **Browse** shows the plugins of
the marketplaces with their icons; a plugin opens in full with its screenshots and what it
does. **Install** first shows what the plugin is allowed to do: the addresses it may reach,
whether it gets folders of a workspace, and the sign-in it needs. Nothing is installed before
you agree. A plugin that no marketplace lists is installed by the `owner/name` of its public
repository, under **Install a plugin that is not listed**. On the command line the same is
`otake plugin search` and `otake plugin install <id>`, or `otake plugin install owner/name`.

**Switch it on in a workspace.** A plugin does nothing in a workspace until it is switched on
there, under **Settings, Plugins**. A plugin with a sign-in gets a **Sign in** button; a
plugin that syncs gets **Link a folder**.

**Updates.** Once a day Otake looks for a newer release that runs on this Otake. A plugin from
Otake's own marketplace updates by itself; one from a marketplace you added, or from no
marketplace, shows the update and waits, unless you switch **Update by itself** on for it. An
update that asks for more than you agreed to always waits for a yes. The version that ran
before stays on disk: **Go back** runs it again, and the version you left is not installed
again by itself.

| Command | |
|---|---|
| `otake plugin list` | what is installed |
| `otake plugin search [words]` | what the marketplaces list, or what of it matches |
| `otake plugin install <id>` | install a listed plugin, after showing what it asks for (`--yes` to agree at once) |
| `otake plugin install owner/name` | the same for a repository, listed or not |
| `otake plugin marketplace list` | the marketplaces of this Otake |
| `otake plugin marketplace add owner/name [--token <token>]` | add one; the token is for a private one (or `OTAKE_MARKETPLACE_TOKEN`) |
| `otake plugin marketplace remove <id>` | take one away; what was installed from it stays |
| `otake plugin update <id>` | install the newer release, if there is one |
| `otake plugin back <id>` | run the version before again |
| `otake plugin remove <id>` | remove it |
| `otake plugin test <dir>` | for authors: see [Testing a plugin](#testing-a-plugin) |

## Marketplaces

A marketplace is a repository on GitHub that lists plugins: their names, icons, screenshots
and texts. Every Otake reads Otake's own,
[igun997/otake-marketplace](https://github.com/igun997/otake-marketplace). A plugin gets on
it by a pull request and is looked at before it is listed.

An admin adds others under **Settings, Plugin marketplace, Marketplaces**, by the
`owner/name` of the repository:

- A **public** marketplace needs nothing else.
- A **private** marketplace needs a GitHub token that can read it. The plugins it lists may
  live in private repositories too: their releases are read with the same token, so the token
  has to read those as well. A fine-grained token with read access to the contents of those
  repositories is enough.

The token is kept in `instance.toml` on the server, which only its owner can read. No answer
of the API carries it and it is not shown again. It is sent to `api.github.com` only, and only
for the marketplace itself and the repositories that marketplace lists. Icons and screenshots
reach the browser through the Otake server, and only as the pictures their bytes say they are.

What a marketplace says is not trusted beyond showing it. Every install checks the release
itself, whatever lists it: the files match their checksums, the manifest names the repository
and the tag, and you agree to what it asks. Removing a marketplace leaves what was installed
from it installed; a plugin from a private repository then finds no updates until its
marketplace is back.

To make a marketplace of your own, public or private, start from the
[template](https://github.com/igun997/otake-marketplace#a-marketplace-of-your-own).

## What a plugin can and cannot do

A plugin is a WebAssembly module that Otake runs in a sandbox. The module has no system
interface: no files, no network, no clock, no environment. Everything it does is a call to
Otake, and Otake checks each one:

- **Network**: only the hosts its manifest lists, only over https. A redirect to another host
  is refused. Otake sends the requests; a large file is streamed by Otake and never passes
  through the plugin.
- **Files**: only the folders a workspace handed to it or linked, through Otake's own file
  layer. What a plugin writes has its place in the file's history, with the plugin as its
  author, and what it deletes goes to the trash.
- **Sign-in**: Otake runs it and keeps the tokens. The plugin asks for a request "with the
  sign-in" and never holds a token. A secret setting (an API key) is put into requests the
  same way and is never read by the plugin.
- **Its own store**: small values per workspace.
- **Limits**: 256 MiB of memory, and 60 seconds of work between two calls to Otake. A plugin
  that exceeds them, or fails, is stopped and started again at the next call, after a pause
  that grows when it keeps failing.

A release is installed only when its `SHA256SUMS` vouches for its files, its manifest is sound
and names this repository and its own tag, it runs on this Otake, and its module loads in the
sandbox.

What the agent changes through a plugin goes through the plan, like its changes to files: a
tool that changes something becomes a line a person ticks and applies. What a plugin reaches is
outside the workspace, and a text the agent read there may have been written to steer it.

**Programs of their own.** A plugin that cannot be a module (it needs a device, or a library
of the system) can ship a program instead (`runtime = "native"`). It runs outside the sandbox
with the rights of whoever runs Otake, and Otake says so before installing it. Install one
only when you trust its author as you trust a program you install yourself.

## Writing a plugin

In Rust, with the SDK that is part of the Otake repository:

```toml
# Cargo.toml
[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
otake-plugin-sdk = { git = "https://github.com/igun997/otake", tag = "v0.8.0" }
```

```rust
use otake_plugin_sdk::tools::{self, Tools};
use otake_plugin_sdk::{export, host, json, Describe, Error, Plugin, Result, Tool, Value};

#[derive(Default)]
struct Weather;

impl Plugin for Weather {
    fn describe(&mut self) -> Result<Describe> {
        Ok(Describe {
            tools: vec![Tool {
                name: "forecast".to_owned(),
                description: "The weather forecast for a place.".to_owned(),
                schema: json!({"type": "object", "required": ["place"],
                               "properties": {"place": {"type": "string"}}}),
                changes: false,
            }],
            ..Describe::default()
        })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        if let Some(answer) = tools::dispatch(self, method, &params) {
            return answer;
        }
        Err(Error::not_found(format!("no method `{method}`")))
    }
}

impl Tools for Weather {
    fn call(&mut self, _name: &str, args: &Value) -> Result<String> {
        let place = host::http::encode(args["place"].as_str().unwrap_or_default());
        let answer = host::http::Request::get(format!("https://api.example.com/forecast?q={place}"))
            .header("x-api-key", "${secret.api_key}")   // put in by Otake, never read here
            .send()?;
        Ok(answer.text())
    }
}

export!(Weather);
```

```sh
cargo build --release --target wasm32-unknown-unknown
```

The SDK has one module per thing a plugin can be:

| Module | A plugin that | Implement |
|---|---|---|
| `connector` | keeps a folder of an outside store and a folder of a workspace in step | `Connector`: `browse`, `list`, `fetch`, `store`, `remove`, and `find` when folders have addresses |
| `tools` | gives the agent and MCP clients tools | `Tools`: `call`, `preview` |
| `processor` | reads the text of files Otake has no reader for | `Processor`: `text` |
| `views` | shows something in Otake | `Views`: `render`, `action` |
| `agents` | brings an agent of its own, which Otake runs | `Agents`: `brief` |
| `host` | | what a plugin asks of Otake: `http`, `model`, `files`, `state`, `setting`, `log`, `now` |

**Connectors** only list the store and move single files. Otake compares both sides with what
the last sync recorded and decides: a change on one side goes to the other, a file changed on
both sides keeps both versions, a deletion gives way to a change. A file renamed or moved on
one side is renamed on the other, not removed and made again: here Otake knows it by its
content, in the store by the `id` of its entry, which has to stay the same when the file is
renamed. A connector with `rename` keeps the store's file the file it was (its address, its
history, who it is shared with); without it Otake sends the file to its new path and removes
the old one. An entry has a `version`
that changes whenever its content does (a revision, an ETag, a hash) and, when the store knows
it, the content's `sha256`. An entry marked `read_only` is fetched and never sent back: an
export of something the store keeps in its own form. When the store will not give or take one
file, answer `Error::invalid`: that file is left out and the sync goes on. When the store
cannot answer now, answer `Error::unavailable`: the sync stops and is tried again.
A person chooses the folder to link from what `browse` answers, or pastes its address (a link
copied from the store's own app, or its id), which `find` turns into a folder. A place that
only holds folders, such as what others shared with the account, is answered with
`RemoteFolder::container`: it is opened and chosen from, and never linked itself.

**Tools** are named `<plugin id>_<tool>` for the agent, and are tools of the MCP server under
the same names: an MCP client lists and calls `google_drive_search` like any tool of Otake,
with `workspace` as one more argument. One that changes something declares `changes: true` and
gives a line for the plan in `preview` ("Share Report.docx with ana@example.com"); over MCP it
needs a connection that may write.

A plugin that syncs folders gets one more tool without writing it: `<plugin id>_sync` syncs the
folders linked through it now and answers how each stands ("Drive and Reports: in step"). The
agent runs it without a plan, since a sync is what the link was made for.

**Agents.** A plugin can bring an agent of its own: a name, instructions and the tools it works
with, declared in `describe`. Otake runs it with the workspace's chat model, so the plugin
holds no model key and writes no agent loop. A person chooses it in the Agent page, where it
has a thread of its own beside the workspace's agent.

```rust
fn describe(&self) -> Describe {
    Describe {
        tools: vec![/* render, speak, ... */],
        agents: vec![Agent {
            id: "director".into(),
            name: "Motion video".into(),
            description: "Makes a short video from a brief.".into(),
            instructions: "You make videos. Start a project, write the scenes, render.".into(),
            tools: vec!["project_new".into(), "render".into()],
            suggestions: vec!["A 15 second teaser of this week's notes".into()],
        }],
        ..Describe::default()
    }
}
```

- Its tools are the plugin's own that it names, and from Otake only the ones that read
  (`search`, `read`, `list`, `decode` and the like) and `show`, which gives the answer. It does
  not get the tools that change notes.
- A tool an agent names is that agent's alone: the workspace's agent and MCP clients are not
  given it. A tool with `changes: true` still joins the plan a person applies.
- A run does not see the runs before it. What the agent has to know of the plugin's state is
  what `Agents::brief` answers: Otake asks before every run and puts the text under the
  instructions.
- Files that came with the request are lent to every tool call of the run: `tools::attached()`
  lists them as `{path, file}`, and `file` (`@...`) is read with `host::files` during that call.
- In the web app a person can draw on a video or a picture of the agent's answer (**Mark
  up**): an area, an arrow or a line, each with a note. The agent gets a request like the one
  below, with the frame and the drawings on it attached as a picture. Points are fractions of
  the width and the height from the top left, so a tool of the plugin can find what is under
  them.

  ```text
  I drew on `Video/teaser/teaser-draft.mp4` at 12.40 s. Points are fractions of the width and the height from the top left.
  1. Area: (0.21,0.33) (0.52,0.31) (0.55,0.48) (0.20,0.47). Note: this text is cut off
  2. Arrow: from (0.20,0.80) to (0.70,0.40). Note: move the logo here
  The frame with the drawings on it is attached.
  ```
- A run that loses its connection to the model on the way goes on from where it stopped, up
  to three times.
- A run makes at most 200 model calls. An admin can give an agent a chat model of its own in
  Settings, Agent (`agent.models`), for a model that stays on a long job.
- The manifest says `agent = true` beside `tools = true`. A version that describes an agent
  without it is not installed.

A program of its own (`runtime = "native"`) has two more calls, since it works with the tools
of the machine: `host::files::locate(path)` answers where a handed file is on disk, and
`host::files::store(path, from)` takes a file the program wrote into the workspace, whatever
its size. It is started in the folder of its version with `PATH` and nothing else of Otake's
environment, and with `OTAKE_PLUGIN_DATA` (`native::data()` in the SDK): a folder of its own
for what it keeps between calls. That folder stays across updates, goes when the plugin is
removed, and is one for every workspace.

**Views** are data: a title, blocks (text, figures, bars, a table, files of the workspace, and
`media`: a video, a picture or a sound of the workspace, played in place),
fields and actions. Otake draws them in the web app and in the native app. A view names where
it shows: `settings`, `status`, `home`, `file` or `page`.

A view that shows work going on answers `refresh` (seconds, 2 to 60): the web app reads it
again that often while it is on screen. A video or a picture that was written again under its
old name is fetched again.

A `page` of a plugin that brings an agent has that agent beside it in the web app: the page on
one side, the talk with the agent on the other, and the composer goes to that agent. A video
or a picture on the page has **Mark up**, and the page is read again with every step of a run
of the agent. This is the place to look at what the agent made and have it corrected.

The official [Google Drive plugin](https://github.com/igun997/google-drive-otake) is a
complete example of a connector with a sign-in, tools and views.

## The manifest

`plugin.toml`, at the top of the repository and in every release:

```toml
id = "weather"                 # a-z, 0-9 and -: the plugin's name in addresses and folders
name = "Weather"
version = "0.1.0"              # equal to the release tag without its v
description = "Forecasts for the places your notes mention."
repository = "you/weather-otake"
api = 1                        # the protocol version
otake = ">=0.8.0"              # the Otake versions it runs on
runtime = "wasm"               # or "native"

[permissions]
network = ["api.example.com"]  # exact hosts, or "*.example.com"
files = false                  # true: folders a workspace hands to it
model = false                  # true: it asks the chat endpoint of a workspace, with the workspace's key

[provides]
connector = false
tools = true
processors = []                # file extensions it reads
views = false
agent = false                  # true: it brings an agent, which needs tools = true

[[settings]]                   # what the admin of the installation fills in once
key = "api_key"
label = "API key"
secret = true                  # written, put into requests as ${secret.api_key}, never read back
```

A sign-in that Otake runs (OAuth 2.0 with an authorization code and PKCE):

```toml
[auth.oauth]
authorize = "https://accounts.example.com/authorize"
token = "https://api.example.com/oauth/token"       # its host has to be in permissions.network
revoke = "https://api.example.com/oauth/revoke"     # optional
scopes = ["files"]
params = { access_type = "offline" }                # further parameters of the authorize request

[[settings]]                   # required with auth.oauth: the installation's own OAuth client
key = "client_id"
label = "OAuth client id"

[[settings]]
key = "client_secret"
label = "OAuth client secret"
secret = true
```

The provider sends the browser back to `<address of the Otake>/api/plugins/oauth/callback`.
A request made with `.auth()` carries the access token, which Otake renews.

A provider that registers clients itself (RFC 7591, as the sign-in of an MCP server does) needs
no client from the admin. Name its registration address and leave out the two settings: Otake
registers a client of its own at the first sign-in and uses it without a secret, with PKCE.

```toml
[auth.oauth]
authorize = "https://example.com/oauth/authorize"
token = "https://example.com/oauth/token"
register = "https://example.com/oauth/register"     # its host has to be in permissions.network
params = { resource = "https://example.com/mcp" }   # a `resource` is sent with the token requests too
```

## The protocol

A plugin in another language implements this directly. Messages are JSON. A call is
`{"method": string, "params": object}`; its answer is `{"ok": value}` or
`{"error": {"code": string, "message": string}}`, with `code` one of `invalid`, `not_found`,
`conflict`, `unauthorized`, `unavailable`, `internal`.

A module is built for `wasm32-unknown-unknown`, exports its `memory` and three functions, and
imports one:

| | |
|---|---|
| export `otake_alloc(len: i32) -> i32` | a buffer of `len` bytes, owned by the caller |
| export `otake_free(ptr: i32, len: i32)` | takes back a buffer `otake_call` returned |
| export `otake_call(ptr: i32, len: i32) -> i64` | one call of Otake: the request is in the buffer, which is the plugin's now; the answer's pointer is in the high half of the result, its length in the low half |
| import `otake.host_call(ptr: i32, len: i32) -> i64` | one call to the host, answered the same way in a buffer from `otake_alloc` |

A program of its own (`runtime = "native"`) speaks the same calls as JSON-RPC 2.0, one message
per line, on its standard input and output; a failure's class is in `error.data.code`.

What Otake calls:

| Method | Params | Answer |
|---|---|---|
| `describe` | | `{tools, views, processors, agents}`; an agent is `{id, name, description, instructions, tools, suggestions}` |
| `connector.browse` | `{parent?}` | `{folders: [{id, name, container?}]}` |
| `connector.find` | `{address}` | `{folder: {id, name, container?}}`: the folder a pasted link or id names. Optional: a plugin without it answers `invalid`. Asked for by Otake 0.9.0 and later |
| `connector.list` | `{link}` | `{entries: [{id, path, version, sha256?, size, modified, read_only}]}` |
| `connector.fetch` | `{link, entry, to}` | fetches the entry into the file `to` with `http.download` |
| `connector.store` | `{link, upload: {path, from, size, id?, base?}}` | `{id, version}`; `conflict` when the store holds another version than `base` |
| `connector.remove` | `{link, entry}` | |
| `connector.rename` | `{link, entry, to}` | `{id, version}`: the entry has the path `to` and is still the same file; `conflict` when the store holds another version than the entry's. Optional: a plugin without it answers `not_found`, and Otake sends the file and removes the old one. Asked for by Otake 0.11.0 and later |
| `tool.call`, `tool.preview` | `{name, args, attached?}` | `{text}`. `attached`: the files that came with the request of an agent of the plugin, `[{path, file}]`, where `file` is the `@name` to read it by during this call |
| `agent.brief` | `{agent}` | `{text}`: what stands in the plugin now, put under the agent's instructions before each run. Asked for by Otake 0.14.0 and later |
| `process.file` | `{file, name, extension, size}` | `{text}` |
| `view.render` | `{view, path?}` | `{title, blocks, fields, actions}` |
| `view.action` | `{view, action, values, path?}` | `{message?, view?}` |
| `auth.account` | | `{name}`: who is signed in, asked once after a sign-in |

`link` is `{id, folder, remote: {id, name}}`.

What a plugin calls:

| Method | Params | Answer |
|---|---|---|
| `log` | `{message}` | |
| `time.now` | | milliseconds since 1970 |
| `settings.get` | `{key}` | the setting, or null. A secret is refused |
| `state.get`, `state.set`, `state.delete` | `{key, value?}` | values of up to 1 MiB |
| `http.request` | `{method, url, headers?, body? or body_base64?, auth?}` | `{status, headers, body or body_base64}`, bodies up to 8 MiB each way |
| `model.request` | `{path, body}` | `{status, body or body_base64}`: posts the JSON `body` to `path` below the workspace's chat endpoint (`/images/generations`), with the workspace's key, which the plugin never holds. A body without `model` gets the workspace's. Needs `permissions.model`. From Otake 0.14.1 |
| `http.download` | `{request, to}` | `{status, headers, size, sha256}`; nothing is written unless the status is 2xx |
| `http.upload` | `{request, from, range?}` | `{status, headers, body, sent}` |
| `files.list`, `files.stat`, `files.read`, `files.write`, `files.remove` | `{folder}` or `{path, text? or base64?, range?}` | a file of up to 8 MiB is read or written whole |
| `files.folders` | | `{folders}`: the folders the workspace handed to the plugin; `""` is the whole workspace. From Otake 0.14.0 |
| `files.locate` | `{path}` | `{file}`: where the file is on the machine. Only for `runtime = "native"` |
| `files.store` | `{path, from}` | takes the file at the absolute path `from` into the workspace at `path`, whatever its size. Only for `runtime = "native"` |

`to`, `from` and `path` are a path in a folder the plugin was handed, or `@name`: a file Otake
handed over for this one call.

## Testing a plugin

```sh
otake plugin test dist --fixtures tests
```

`dist` holds `plugin.toml` and `plugin.wasm`. The command checks the plugin as installing
checks it, then runs every fixture in `tests`. The plugin runs in the real sandbox with the
real host; only the network is replaced by the answers the fixture records, so nothing leaves
the machine and no account is needed.

```json
{
  "name": "lists a folder",
  "settings": {"api_key": "k"},
  "state": {"cursor": "100"},
  "files": {"Notes/a.md": "in the workspace before"},
  "lent": {"down": "", "up": "content of a file handed over as @up"},
  "http": [
    {"request": {"method": "GET", "url": "https://api.example.com/files", "headers": {"authorization": "Bearer test-token"}},
     "response": {"status": 200, "body": {"files": []}}}
  ],
  "calls": [
    {"method": "connector.list", "params": {"link": {"id": "l1", "folder": "Drive", "remote": {"id": "F1", "name": "Team"}}},
     "answer": {"entries": []}},
    {"method": "connector.store", "params": {}, "error": "invalid"}
  ],
  "after": {"files": {"Notes/a.md": "after"}, "lent": {"down": "what was downloaded"}, "state": {"cursor": "101"}}
}
```

- `http`: each recorded answer is given once, to the first request with that method and
  address (and that `body` and those `headers`, when the fixture names them). A request nothing
  was recorded for, and a recorded answer nobody asked for, fail the fixture.
- `calls`: `answer` has to be held by the plugin's answer (every key named, lists item by
  item); `error` is the class the call has to fail with. A plugin's `unauthorized` reaches Otake
  as `unavailable`.
- A request with the sign-in carries `Bearer test-token`.

In CI, one action builds the module, runs the fixtures in the lowest Otake release the manifest
names and in the newest one, and on a tag `v<version>` publishes the release:

```yaml
permissions:
  contents: write
jobs:
  plugin:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: igun997/otake/actions/plugin@main
```

Two switches for trying a plugin against services on your own machine, read by `otake` when it
starts: `OTAKE_PLUGIN_LOOPBACK=1` lets plugins reach `http://127.0.0.1` and `localhost`
without TLS, and `OTAKE_PLUGIN_PROVIDER=http://127.0.0.1:9000` sends every plugin's sign-in to
that address instead of its provider. `OTAKE_PLUGINS_URL` names a server that answers as GitHub
does, to install from.

## Publishing

1. The repository is on GitHub and has the topic `otake-plugin`. It is public, unless the
   plugin is only for a private marketplace.
2. A release tagged `v<version>` carries `plugin.toml`, `plugin.wasm` (or one program per
   platform for a native plugin: `plugin-x86_64-linux`, `plugin-aarch64-macos`,
   `plugin-x86_64-windows.exe`) and `SHA256SUMS` over them. The action above does this.
3. Anyone can install a public one by `owner/name`. To have it listed for every Otake, with
   its icon and screenshots, open a pull request at
   [igun997/otake-marketplace](https://github.com/igun997/otake-marketplace#list-your-plugin):
   a folder with a `listing.json`, an icon and screenshots. The list takes the version from
   your newest release by itself, so a new release needs no new pull request.

A release that needs a newer Otake is not offered to an older one: its users keep the last
release that runs for them and are offered the new one after they update Otake.
