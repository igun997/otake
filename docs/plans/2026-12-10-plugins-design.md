# Plugins: design

Decided with the owner on 2026-12-10. Otake gets plugins that the community writes and
publishes, that update over the air, and that change what Otake does. The first official one is
the Google Drive connector, in [google-drive-otake](https://github.com/igun997/google-drive-otake).

## Decisions

1. **Sandbox by default.** A plugin is a WebAssembly module run inside Otake with no rights of
   its own. A plugin as a native program is possible only when an admin marks it trusted.
2. **Five extension points**, all in the first version: connectors, sign-in and credentials,
   tools for the agent, file processors, views.
3. **Google sign-in uses the installation's own OAuth client** (the admin pastes a client id
   and secret). An official Otake client can be added later without changing a plugin.
4. **What the agent changes through a plugin goes through the plan**, as its changes to files
   do: a tool that changes something becomes a line a person ticks and applies.
5. **A workspace linked to an Otake server runs its connectors on the server only.**
6. **In a shared workspace the account a connector is signed in with serves all members.** Only
   the workspace's admins sign it in and out.
7. **Reading docx and pptx is part of Otake's core**, not of a plugin.
8. **Files native to Google (Docs, Sheets, Slides) come one way**, from Drive to Otake, as
   exports. Every other file syncs both ways.
9. **Plugins live in public GitHub repositories**, are found by the topic `otake-plugin`, and
   are tested against the Otake versions they claim by an official GitHub Action.

## What a plugin is

A public GitHub repository whose releases carry:

- `plugin.toml`, the manifest;
- `plugin.wasm` (or, for a trusted native plugin, one program per platform:
  `plugin-x86_64-linux`, `plugin-aarch64-macos`, ...);
- `SHA256SUMS`.

```toml
id = "google-drive"            # [a-z0-9-], unique, the name of its folder
name = "Google Drive"
version = "0.1.0"              # semver, equal to the release tag without the v
description = "Keeps a Drive folder and a workspace folder in step, both ways."
repository = "igun997/google-drive-otake"
api = 1                        # the version of the protocol below
otake = ">=0.8.0"              # the Otake versions it runs on (a semver requirement)
runtime = "wasm"               # or "native"

[permissions]
network = ["www.googleapis.com", "oauth2.googleapis.com"]   # exact hosts, or "*.example.com"
files = true                   # the folders a workspace hands to it, nothing else

[provides]
connector = true
tools = true
processors = ["xlsx"]          # file extensions it reads
views = true

[auth.oauth]                   # optional: a sign-in Otake runs for it
authorize = "https://accounts.google.com/o/oauth2/v2/auth"
token = "https://oauth2.googleapis.com/token"
revoke = "https://oauth2.googleapis.com/revoke"
scopes = ["https://www.googleapis.com/auth/drive"]
params = { access_type = "offline", prompt = "consent" }

[[settings]]                   # what the admin of the installation fills in once
key = "client_id"
label = "OAuth client id"
[[settings]]
key = "client_secret"
label = "OAuth client secret"
secret = true
```

## Where things are kept

- `<data dir>/plugins/<id>/<version>/` holds a release as downloaded and checked.
  `<data dir>/plugins/<id>/installed.json` says which version runs, which one ran before (for
  the way back), whether it is trusted, whether it updates by itself, and the permissions that
  were approved.
- The installation's settings of a plugin (the fields of `[[settings]]`) are in the instance
  file, secrets as the instance's other secrets.
- `<workspace>/.otake/plugins/<id>/` holds what the plugin keeps for that workspace:
  `plugin.json` (whether it is on, the folders handed to it, its links), `state.json` (its
  own small store), `link-<id>.json` (what the last sync of a link recorded) and
  `account.json` (the sign-in, mode 0600). Secrets are never answered by the API.

## Runtime

One protocol, two transports.

- **Sandboxed**: the module is compiled for `wasm32-unknown-unknown`, so it has no system
  interface at all: no files, no network, no clock, no environment. Everything it can do is a
  call to the host. Otake runs it with wasmtime, with a limit on memory (256 MiB) and on the
  time of one call (60 s, by epoch interruption). One instance per plugin and workspace,
  started when first needed and dropped after a while without calls. A trap or a timeout ends
  the instance; the next call starts a new one, with a pause that grows after repeated
  failures.
- **Trusted native**: a child process speaking the same messages as JSON-RPC 2.0, one per line,
  over its standard input and output. Its permissions are not enforced and the UI says so.

Messages are JSON. A call is `{"method": string, "params": object}` and its answer is
`{"ok": value}` or `{"error": {"code": string, "message": string}}`. Error codes are those of
the HTTP API: `invalid`, `not_found`, `conflict`, `unauthorized`, `unavailable`, `internal`.

The module exports `otake_alloc(len) -> ptr`, `otake_free(ptr, len)` and
`otake_call(ptr, len) -> u64` (the answer's pointer in the high half, its length in the low
half), and imports `otake.host_call(ptr, len) -> u64` with the same convention. The SDK hides
this.

### What the host does for a plugin

| Method | What | Needs |
|---|---|---|
| `log` | one line in Otake's log, with the plugin's id | |
| `time.now` | milliseconds since 1970 | |
| `state.get`, `state.set`, `state.delete` | its own store for the workspace, values up to 1 MiB | |
| `settings.get` | a field of `[[settings]]` | |
| `http.request` | a request with a body of up to 8 MiB each way, answered whole. `auth: true` adds the sign-in's access token, refreshed by the host | `network` |
| `http.download` | the body of a request streamed into a file of a granted folder | `network`, `files` |
| `http.upload` | a file of a granted folder streamed as the body of a request; `range` sends a part of it, for uploads in parts | `network`, `files` |
| `files.list`, `files.stat`, `files.read`, `files.write`, `files.remove` | inside the granted folders, through the workspace's own file layer (history, trash, index, events) | `files` |

A host outside `permissions.network`, a path outside a granted folder and plain `http://` are
refused. Redirects are followed only to permitted hosts. The plugin never sees the refresh
token.

### What a plugin answers

- `describe` → `{tools: Tool[], views: View[], processors: string[]}`, asked once when the
  instance starts.
- Connector: `connector.browse {parent?}` (folders to choose from), `connector.list {link}` →
  `{entries: [{id, path, version, sha256?, size, modified, read_only?}]}` (the whole content of
  the link; the plugin keeps a cursor in its state so that it asks the store for changes
  only), `connector.fetch {link, id, to}`, `connector.store {link, path, from, id?, base?}` →
  `{id, version}`, `connector.remove {link, id, base}`.
- Tools: `tool.call {name, args}` → `{text}` or `{blocks}`. A tool is declared with `name`,
  `description`, `schema` (JSON Schema of its arguments) and `changes: bool`.
- Processors: `process.file {path, extension}` → `{text, description?}`.
- Views: `view.render {view, values?}` → `{title, blocks, fields, actions}` and
  `view.action {view, action, values}` → `{message?, render?}`. Blocks are the agent's
  (`text`, `stats`, `bars`, `table`, `sources`); fields are `text`, `secret`, `select`,
  `toggle`, `folder`; an action that changes something says `confirm`.
- `auth.account` → `{name}`: who is signed in, shown beside Sign out.

## Extension points

**Connectors.** A link joins one folder of a workspace to one folder of the outside store. The
sync engine that links a workspace to an Otake server does the work: it is given a remote that
is the plugin instead of a server, compares three ways against the base of the last sync, keeps
both versions of a file changed on both sides (`Name (conflict Google Drive 2026-12-10
14.05).md`), sends deletions to the trash of each side, retries when offline, and reports its
state like the server link. For that the engine learns three things: a remote is a trait; the
base remembers a pair per path (this side's hash, the remote's version), because a store's
version is not a SHA-256; and a link covers a folder, so several links run beside each other
and beside the link to a server. An entry marked `read_only` is fetched and never sent.

**Sign-in and credentials.** The manifest declares the fields and the OAuth endpoints. Otake
runs the flow: on a server the provider returns to `<public url>/api/plugins/<id>/oauth`, in
the app on a machine to a loopback address. The refresh token is a secret of the workspace; the
host refreshes the access token and adds it to requests that ask for it. Sign out revokes the
token at the provider and forgets it.

**Tools for the agent.** Declared tools join the agent's tools and the MCP server's, for
callers who may use the plugin in that workspace. A tool with `changes: true` is never run by
the model: it becomes a plan item and runs on Apply, as the caller of Apply. A read-only token
gets no such tools.

**File processors.** A plugin that lists an extension is asked for the text of such files in
the same pipeline as the built-in readers, with the same job and stages on home, and its answer
is kept by content hash. One processor per extension per workspace, chosen in settings.

**Views.** Data only, drawn by both UIs with the parts they have. A plugin can have a settings
page, a line of status, a card on home, entries in a file's menu and a page in the sidebar. No
HTML, CSS or script of its own.

## Install, update, trust

- Settings, Plugins lists what is installed and what the official list offers
  (`plugins/index.json` in the Otake repository: reviewed plugins and their repositories). A
  plugin outside the list installs by `owner/repo` with a warning that nobody reviewed it.
- Only public repositories. On a server only an admin installs; in the app on a machine, its
  owner. The permissions are shown before installing and have to be approved.
- A plugin is installed once per installation, then switched on and signed in per workspace.
- Updates: checked daily and on request, from the repository's latest release that the running
  Otake satisfies. The download is checked against `SHA256SUMS`, the new version is loaded and
  asked to `describe`; only then it replaces the running one, which stays on disk as the way
  back. A version that fails to load is dropped and the old one keeps running. A release that
  asks for more permissions waits for approval. Automatic updates are on for listed plugins and
  off for the others.
- A native plugin has to be marked trusted by an admin when it is installed, and is shown as
  running outside the sandbox.

## The GitHub Action

`igun997/otake/actions/plugin@v1`, used by every plugin repository:

- builds the module, checks the manifest;
- downloads the lowest Otake the manifest claims and the latest one, and runs
  `otake plugin test <dir>` with each: the module is loaded in the real runtime, `describe` is
  checked against the manifest, and each extension point's contract is exercised against a
  recorded outside store the repository provides (`tests/*.json`: requests and their answers);
- fails when a claimed version does not pass;
- on a tag: builds, writes `SHA256SUMS`, publishes the release that updates read.

## Build order

1. `otake-plugin`: manifest, protocol, the sandbox runtime and the host's methods;
   `otake-plugin-sdk` for writing plugins in Rust; a sample plugin; tests.
2. Install, permissions, update and the way back; the API and `otake plugin` commands.
3. Sign-in and credentials.
4. Connectors: the sync engine takes a remote, a pair in the base, a folder per link.
5. Tools for the agent and for MCP.
6. docx and pptx in the core; processors.
7. Views, and Settings, Plugins, in the web app and the native app.
8. Trusted native plugins.
9. The GitHub Action and `otake plugin test`.
10. The Google Drive connector, tested with a real account; documentation; release.

## Testing

- The runtime: a sample module built for the tests exercises every host method, the limits
  (memory, time, body size), the refusals (host, path, scheme) and recovery after a trap.
- Install and update: against a local server with GitHub's paths, as Otake's own update is
  tested: a good release, a wrong checksum, a version that needs a newer Otake, a module that
  fails to load, more permissions.
- Connectors: the sync engine's existing tests run against an Otake server and against a
  remote in memory; the cases of `decide` are extended for versions that are not hashes.
- The Google Drive connector: recorded requests in its repository, and by hand with a real
  account before each release.
