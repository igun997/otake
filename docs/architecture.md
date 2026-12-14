# Architecture

```mermaid
flowchart LR
  UI[Web UI<br/>Svelte + CodeMirror] -- HTTP + SSE --> S[otake<br/>axum server]
  Agent[Agents] -- MCP: HTTP or stdio --> S
  Script[Scripts] -- HTTP API --> S
  S --> Sess[Session per workspace<br/>otake-core]
  Sess --> V[(Workspace folder<br/>notes + attachments)]
  Sess --> A{{KnowledgeAdapter}}
  A --> U[uteke-serve<br/>managed or external]
  A --> B[built-in keyword index]
  Sess --> M[Media pipeline]
  M -- OpenAI-compatible API --> LLM[Chat model]
  M --> W[whisper.cpp + Silero VAD]
  M --> D[sherpa-onnx<br/>speaker diarization]
  M --> F[ffmpeg / ffprobe]
  Sess <-- sync routes --> R[Another Otake<br/>otake serve]
```

## Crates

| Crate | Role |
|---|---|
| `otake-core` | Workspace files, Markdown parsing (links, tags, headings), link index and resolver, settings, the adapter contract and the built-in adapter, the media pipeline, the OpenAI-compatible client, whisper.cpp and speaker diarization (install and run), meeting minutes, the sync engine, and `Session`, which ties them together for one workspace |
| `otake-uteke` | The uteke adapter: HTTP client, managed `uteke-serve` process, version probe, release download |
| `otake` | The server and command line, as a library and a binary: CLI, HTTP API, MCP server, tokens and the instance configuration, requirement installs, embedded web UI. `state.rs` holds the open workspaces and maps an adapter name to its implementation; a new engine is one more arm there. `plugins/` is what a workspace does with plugins: the host a plugin sees, sign-in, links and their sync, tools, readers, views |
| `otake-plugin` | The plugin host, apart from any workspace: the manifest, the WebAssembly sandbox (wasmtime) and the program transport, the calls a plugin makes checked against what it was allowed (`HostCalls`), and the store that installs and updates from releases |
| `otake-plugin-sdk` | What a plugin is written with, in Rust: the messages, the memory handover, and a module per thing a plugin can be. `otake-plugin-sample` is a plugin built with it, which the host's tests build for the sandbox and run |

| `otake-desktop` | The native app (GPUI Kit). It links `otake` and hosts it in its own process (`otake::cli::host`), then talks to it over the same HTTP API and event stream as the web UI, through a typed client (`api.rs`). Models (`app.rs`, `workspace.rs`, `docs.rs`) hold what the window shows; `shell/` is the frame, `views/` the tabs, `dialogs/` and `panels/` the rest; `ui/` has the shared parts and `theme.rs` the same color tokens as `web/src/styles/theme.css` |

`web/` is the web UI. `scripts/build-web.sh` builds it into `web/dist`, which the binary embeds
at compile time.

## Desktop

There are two ways to have Otake in a window, and both are the same server on loopback plus a
window.

`otake-desktop` is the native app. It starts the server inside its own process, waits for its
address and the token of the run, and draws the UI itself: no browser, no web view. Because it
only speaks the HTTP API, nothing in the server knows which UI is in front of it, and the two
UIs cannot drift apart in behaviour without a visible difference in the API. Audio and video are
decoded by ffmpeg (fed through a loopback relay so that the token never appears in a command
line) and PDFs are drawn by a Rust renderer. With a command (`serve`, `mcp`, ...) or with
`--no-open` or `--browser` it behaves as `otake` does, which is why the AppImage needs only
this one binary.

A server's members, mail and storage are settings of that server, and the native app has no
window onto another machine. Its Settings reach them through a connection it already keeps: the
local server passes a short list of admin calls on to the connected server with the connection's
token (`/api/connections/{id}/server/...`), so the token stays in one place and the UI still
speaks only to its own server.

`otake` without a command opens the web UI in a browser window: `window.rs` starts an installed
Chromium-family browser in app mode (`--app=<url>`) with a profile of its own, so that browser
process lives exactly as long as the window; when it ends, the server stops and takes the
managed engine with it. Without such a browser (or with `--browser`) the default browser opens
and the server runs until it is stopped. `scripts/package-linux.sh` wraps the native app into an AppImage and both binaries into a
tarball.

One Otake runs per user. The running one writes `run.json` (its address and the token of its
run, mode 0600) next to the instance file; a second start, or `otake mcp`, finds it there and
joins it instead of running a second engine and watcher over the same folders. The workspaces
that were open are opened again at start, so linked ones keep syncing.

`index.html` carries the splash (the mark drawn in, inline CSS) so it shows before the UI's
code arrives; `boot.js` applies the saved theme before the first paint. The animation plays
once per tab and not at all with reduced motion.

## What lives where

- **Workspace folder**: notes and attachments, nothing else. Hidden entries are ignored.
- **`<workspace>/.otake/`**: `config.toml` (settings, including secrets and the link to a
  server; mode 0600), `state.json` (which document was sent with which content, content
  hashes), `derived/<sha256>.json` (PDF text, model output, transcripts with their speakers,
  keyed by file content), `transcripts/` (what whisper heard, so that speakers and summaries
  can be redone without transcribing again), `sync.json` (the hashes at the last sync and the
  conflict copies written), `hashes.json`, `trash/`, `tmp/`, and `uteke/` (the managed engine's
  store).
- **`~/.config/otake/instance.toml`**: the installation: server address and workspace root,
  token hashes, model endpoints fixed for every workspace, the defaults a new workspace starts
  from, the servers this instance connects to (with their tokens), and on a server the mail
  settings, the accounts with their memberships, and pending invitations (mode 0600).
  `app.json` (desktop) and `server.json` (server) next to it list the registered workspaces.
- **`~/.local/share/otake/`**: the downloaded uteke release and its embedding model,
  `whisper/` (the built `whisper-cli` and the models), `diarization/` (sherpa-onnx and its two
  models), and `window/`, the browser profile of the desktop window.

## The index loop

1. A change arrives: an API write, or the file watcher (debounced) for edits made by other
   programs.
2. `Session::rescan` walks the folder, re-parses notes whose size or mtime changed, swaps in a
   new link index, and emits `tree`, `file` and `meta` events.
3. The sync worker plans one document per file and compares its signature with what was sent:
   - note: the file's text;
   - PDF, Word, PowerPoint and Excel (`.xlsx`), CSV and `.txt`: their extracted text (when
     enabled). A workbook reads as one table per sheet;
   - image, audio, video: the model's text when there is one, else a reference text listing
     the notes that embed it. In advanced mode a missing text queues the file for the model;
   - anything else: a reference text.
4. Changed documents are upserted, vanished ones removed. An adapter that is not ready makes
   the worker try again every few seconds; nothing is lost.

Search goes to the adapter. While it is not ready, a plain scan of the notes answers and the
result is marked `degraded`.

## Media, advanced mode

| Kind | Sent to the model |
|---|---|
| Image | The file as an `image_url` data URL (PNG, JPEG, WebP, GIF directly; other formats and oversized files converted by ffmpeg) |
| Audio | Transcribed by the configured speech to text: `local` (whisper.cpp, with Silero VAD skipping silence, and optionally the speakers told apart), `remote` (`POST /audio/transcriptions` of an endpoint of its own, in 20-minute pieces) or `chat` (an `input_audio` part to the chat model). With a chat model, a summary and keywords are put in front of the transcript |
| Video | `frames` strategy: N evenly spaced frames plus the audio track (as audio input, or transcribed first). If the model refuses audio, the frames are sent alone and the text says so. `video_url` strategy: the whole file as a `video_url` part, for servers that accept it |

The answer is stored under the file's content hash: moving or renaming a file never costs a
second model call. A failure is stored too and retried when the model settings change or on
request. `OTAKE_LLM_BASE_URL`, `OTAKE_LLM_API_KEY` and `OTAKE_LLM_MODEL` override the stored
settings, so a server needs no key on disk. A key is bound to its endpoint: neither the stored
key nor the environment's is sent to a URL it was not configured with.

A chat request that fails in passing (gateway errors, 429, an answer without text) is sent up
to three times. Answers are read as a stream, so a long answer is not cut by a proxy's idle
timeout. The agent's model calls are streamed for the same reason: a document it writes is one
long tool call. A server that answers a streamed request in one piece is asked the plain way
from then on.

## Recordings

1. ffmpeg converts the file to 16 kHz mono WAV.
2. `whisper-cli` transcribes it into timed segments; with VAD on, silence never reaches the
   model. The segments are kept under the content hash.
3. With `stt.speakers`, sherpa-onnx (pyannote segmentation, TitaNet voice prints, clustering)
   answers who speaks when. Each segment goes to the speaker who talks through most of it; a
   voice heard for a moment only is folded into the speaker around it. Speakers are numbered
   by first speech. The tool keeps all voice prints of a speaker close to one another, which
   over hours splits one person into many: a recording longer than 15 minutes is told apart
   in windows of about 10 minutes, and one more run over a few clear stretches of every
   window's voices decides which of them are the same person.
4. The stored text holds placeholders (`{{S1}}`), replaced by names when it is read: naming a
   voice never rewrites the transcript, and search and minutes pick the names up.

The summary above a long transcript is written from stretches spread over the whole
recording, not from its beginning.

Minutes: a long transcript is cut at paragraph breaks into parts; the facts of each part
(topics, decisions, action items, risks, requirements, flows, who is who) are extracted in parallel, and the
minutes are written from the extracts with a fixed structure. Nothing is added that the
recording does not say; missing owners and dates are written as not stated.

## Sync

The linking side does all the work; a server only answers `sync/manifest`, `sync/file` and
`sync/derived`. A pass compares three hashes per file: here, there, and at the last sync. A
change on one side goes to the other; a change on both sides keeps this side's file and writes
the server's next to it as a conflict copy; a deletion loses against a change. Uploads and
deletions carry the hash the sender believes is there, and the server refuses them (409) when
it is not, so two clients cannot overwrite each other. Downloads are hashed before they
replace anything. Passes are triggered by local changes (debounced), the server's event
stream, a request, and a five-minute timer; failures retry with backoff.

While linked, nothing is processed locally. The text the server made of the same content (a
transcript, a description, the text of a PDF or an office file) is fetched by content hash. A
request to make it anew is handed to the server and its answer is waited for. The pages of a
Word or PowerPoint file are taken from the server too. A server that
makes no text of a kind of file is taken at its word: the file shows as a reference, not as a
failure. Minutes are requested from the server and arrive as a synced note, and the readers and
connectors of plugins are left to the server. What still runs where the app is: the index of
the workspace, and the agent when it is asked something there.

## History

Each workspace keeps its revision log in `.otake/history/`: `log.jsonl` (one line per change: a
JSON array of records applied together, so a line cut short by a crash is dropped at open and
nothing before it is lost) and `content/<sha256>` (the text of each note revision, one file per
distinct content). Nothing there is synced or indexed. A change is found by comparing each scan
with the log, under the rescan lock, so a write and the file watcher that both see it record it
once. A writer says who makes a change before it makes it, and the scan that records the change
uses that word up; a change nobody announced is recorded with no author. A file keeps its
identity when it moves, whether Otake moved it or the move happened on disk (same inode, size and
mtime). A pulled file takes the author the server names for its latest revision, which the
server's manifest carries. A file keeps 100 revisions, and the content no revision refers to is
deleted. Files that existed before the first start with history have no revisions until they
change.

## Plugins

A plugin is a WebAssembly module with one import, `otake.host_call`. It is built for
`wasm32-unknown-unknown`, so it has no system interface: what it does, it asks the host for.
A call either way is a JSON message in the module's memory (`sandbox.rs`). `HostCalls`
(`otake-plugin/src/host.rs`) checks each call: a request only to a host of the manifest and
over https, a file only in a folder the workspace handed over, a secret put into a request and
never returned. The workspace behind it is `plugins/host.rs`, which writes through the
session's file layer with the plugin as the author. Memory is bounded by the store's limiter,
work without a call to the host by epoch interruption; an instance that breaks is dropped and
the next call starts a new one, after a pause that doubles.

One instance runs per plugin and workspace, started by the first call (`Plugins::live`).
Everything else is built on calling it:

- `connector.rs` keeps a linked folder in step. A pass lists the store through the plugin and
  the workspace through `Session::sync_manifest`, and decides per path from the local hash,
  the store's version and what the last pass recorded (`decide`, the ledger
  `.otake/plugins/<id>/link-<link>.json`). The plugin moves single files into and out of
  files the host lends for one call; what comes in is installed with `sync_store`, the same
  compare-and-swap a server link uses.
- `auth.rs` runs OAuth with PKCE for a plugin and keeps the account in the workspace's
  `.otake` folder (mode 0600). A request the plugin marks gets the access token.
- `tools.rs` offers a plugin's tools to the agent and to MCP. A tool that changes something
  becomes a plan item whose call is `plugin:<name>`; `agent/run.rs` runs it on apply.
- `agents.rs` lists the agents the plugins of a workspace bring (`<plugin>:<agent>`).
  `agent/run.rs` runs one like any run, with the plugin's instructions and its `agent.brief`
  under Otake's own, the tools of `agent/tools.rs` that read, `show`, and the plugin's tools
  the agent names. Those tools are kept from the workspace's agent and from MCP. Files that
  came with the request are lent to each tool call as `@` handles.
- `readers.rs` hands files of the extensions a plugin names to it and stores the text with
  `Session::read_with`, by content hash, where the index finds it.
- `views.rs` checks the views a plugin answers against the limits both clients draw by.

Installing is `otake-plugin/src/store.rs`: the newest release that fits this Otake, each file
checked against `SHA256SUMS`, the module compiled and asked to describe itself before it
replaces the running version, which stays on disk. `check.rs` (`otake plugin test`) runs a
plugin the same way with the network replaced by recorded answers.

## Security

- Every API and MCP call needs a token (bearer, or a session cookie that holds a digest of the
  token's hash) or a signed-in account. The desktop app generates a token per run; `otake serve`
  does not start without an admin token. Tokens are `admin`, `device` or `readonly`: a device
  token reads and writes workspaces but cannot manage tokens, settings, installs or
  connections. Only SHA-256 hashes are stored, and revoking a token ends its cookies too.
- Accounts (`members.rs`) exist on a server only. A member's access is a set of workspaces,
  each with a role; `http.rs::allowed` checks every request against it before any handler runs,
  and a workspace that is not the caller's answers 404. Passwords are Argon2id hashes; a
  session cookie is signed over the account, an expiry and the password hash, so a new
  password ends every session. Wrong passwords for one address pause its sign-in; invitation
  and reset links are random, stored as hashes, and work once. A member's tokens and the apps
  a member connects act as that member and no further.
- Mail (`mail.rs`) goes through the SMTP server the admin configured; what people typed
  (workspace and file names) is escaped in the HTML part.
- The MCP endpoint refuses requests whose `Origin` is not the server's own, so a web page
  cannot drive it from a browser.
- A plugin runs in a WebAssembly sandbox with one import. Its requests go to the hosts its
  manifest lists, over https, and a redirect elsewhere is refused. It never holds a token or a
  secret setting. A release is installed only when its checksums, its manifest and a trial
  load hold, and more permissions need a yes. A plugin that is a program of its own is not
  contained, and is installed only after the approval says so. The agent runs a plugin's
  changing tools only through the plan, because what it read outside may be written to steer
  it.
- Workspace paths are normalized and checked against symlink escapes; hidden paths (`.otake`)
  are not reachable through the API or the sync routes.
- Workspace files are served with `nosniff` and a sandboxing CSP, so a file cannot run script in
  the UI's origin. The UI sanitizes rendered Markdown, and Mermaid runs in strict mode.
- A server keeps its workspaces under one root and offers no folder browser.
- No TLS: put a reverse proxy in front when the network is not trusted.
