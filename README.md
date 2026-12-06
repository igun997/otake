<p align="center"><img src="assets/brand/otake-icon-128.png" width="96" alt="Otake"></p>

# Otake

A knowledge base in one Rust binary: plain Markdown files underneath, the calm look of Notion on
top. Your workspace is a folder of Markdown notes and attachments; Otake gives it an editor,
links, a graph and search, and hands the "understanding" (indexing, search by meaning, similar
notes) to a pluggable knowledge engine. The default engine is
[uteke](https://github.com/codecoradev/uteke).

- **Notes**: Markdown, `[[wikilinks]]`, embeds, backlinks, tags, outline, graph, daily notes,
  quick switcher, command palette, Mermaid diagrams.
- **Several workspaces at once**: each folder is a workspace with its own engine; switch
  between them without closing any.
- **Every file is indexed**: notes, PDF text, and images, audio and video either by reference
  (name and the notes that embed them) or, per kind, through a multimodal model
  (OpenAI-compatible API) whose description or transcript becomes searchable.
- **Meetings**: recordings are transcribed on your own machine (whisper.cpp, Silero VAD), the
  voices are told apart (sherpa-onnx), and one click writes structured minutes with decisions,
  action items and process diagrams, in the language of the meeting.
- **Server and sync**: `otake serve` is the same app headless, behind access tokens; a desktop
  workspace links to a server workspace and files flow both ways, live.
- **Agents**: an [MCP](docs/api.md#mcp) server over HTTP and stdio, and the same
  [HTTP API](docs/api.md) the UI uses.

![Otake: a note in reading view with outline, links, backlinks and similar notes](docs/screenshots/03-reading-view.png)

## Install

Linux desktop: download `Otake-<version>-x86_64.AppImage`, make it executable and run it. It
opens the app in a window of its own and stops when that window is closed. The same file is
the command line: `./Otake-*.AppImage serve`. The published build needs glibc
2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40).

Anywhere else, or on a server: the `otake` binary from the tarball, or build it (below).

## Run

```bash
otake                                   # desktop: the app window, with the workspaces last open
otake --workspace ~/Notes               # desktop, with this folder registered and open
otake --browser                         # desktop, in a tab of the default browser instead
otake doctor                            # what this machine has of what Otake needs
```

The desktop window is the app mode of an installed Chrome, Chromium, Brave, Edge or Vivaldi
(`OTAKE_BROWSER` picks another one), with a browser profile of its own in Otake's data
directory. Without such a browser, or with `--browser`, the UI opens in the default browser
and the server runs until it is stopped (Ctrl+C). One Otake runs per user: a second start
opens another window on the first.

The first run of a workspace shows what is installed and what is missing (the knowledge
engine, ffmpeg, whisper.cpp and its model, speaker recognition), installs what it can at a
click, and asks which engine to use and how media is indexed. With managed uteke, Otake starts
its own `uteke-serve` per workspace. The first start of uteke downloads its embedding model
(about 200 MB, once).

### Server

```bash
otake server init                       # asks: workspace root, address, admin token,
                                        # requirements to install, speech to text, chat model
otake serve                             # refuses to start without an admin token
otake server token add laptop           # a device token: UI, MCP and sync, no administration
otake server token list | revoke <name>
```

`otake server init --yes` takes every default without asking (`--root`, `--host`, `--port`,
`--token`, `--whisper-model`, `--no-whisper` choose). Only hashes of tokens are stored. There
is no TLS built in: put a reverse proxy in front on a network you do not trust.

To work on a server's workspace from the desktop: Settings, Connect, add the server with a
device token, then link a workspace to it or clone one from it. Both sides keep working
offline; a file changed on both sides is kept twice, the server's version as
`Name (conflict <server> <date> <time>).md`. While linked, recordings are transcribed and
minutes are written by the server.

### Speech to text and minutes

```bash
otake whisper install --model large-v3-turbo   # build whisper.cpp, fetch the model and Silero VAD
otake speakers install                         # sherpa-onnx and its models (about 460 MB to fetch)
```

Speech to text is local (whisper.cpp), a remote OpenAI-compatible `/audio/transcriptions`
endpoint of its own, or the multimodal chat model. Local speech to text is slow without a
GPU: budget one to two times the length of the recording for `large-v3-turbo` on a server CPU,
and less for `small`. `OTAKE_WHISPER_THREADS` overrides the number of threads.

Speakers are told apart by voice and numbered (`Speaker 1`, …); name them in the file's side
panel and the transcript, search and later minutes use the names. A voice is recognized within
one recording, not across recordings.

### Agents (MCP)

```bash
otake mcp                                        # stdio, the Otake on this machine
otake mcp --url https://otake.example --token …  # stdio, bridged to a server
```

or point an MCP client at `POST <address>/mcp` with `Authorization: Bearer <token>`. Settings,
Connect shows the exact configuration. Tools: `list_workspaces`, `search`, `read`, `list`,
`write_note`, `append_note`, `move`, `delete`, `tags`, `similar`, `daily_note`,
`create_minutes`, `export_note`, `create_document`, `create_spreadsheet`.

### Documents

A note becomes a Word or PDF file, or its tables an Excel workbook. In the app, the More menu of
a note has Export as Word (.docx), Export as PDF and Export tables as Excel (.xlsx). Over HTTP,
`GET /api/w/{id}/export?path=Plan.md&format=pdf` downloads the file, and
`POST /api/w/{id}/documents` writes a document or workbook into the workspace. Agents get the
same through `export_note`, `create_document` and `create_spreadsheet`; a workbook can hold
formulas such as `=SUM(B2:B5)`, which Excel and LibreOffice calculate when the file opens.

Word and PDF files keep the front matter as a table, with each wikilink shown as its label, the
headings, lists, task lists, tables, code, links and the images of the workspace. Mermaid
diagrams are drawn as pictures; one that cannot be drawn keeps its source. Excel
gets one sheet per table, named after the heading above it. The PDF embeds Inter and
JetBrains Mono, so it looks the same everywhere; a Word file names those fonts and uses them
where they are installed. Nothing else needs to be installed: the files are written by Otake
itself.

### Models

`OTAKE_LLM_BASE_URL`, `OTAKE_LLM_API_KEY`, `OTAKE_LLM_MODEL` (and `OTAKE_STT_*` for a remote
speech-to-text endpoint) configure the models for every workspace without writing a key to
disk; set the URL together with the key, because a key is only ever sent to the endpoint it
was configured with. ffmpeg and ffprobe on `PATH` are needed for audio, video frames and for
converting image formats.

## Screenshots

| | |
|---|---|
| ![Workspace picker](docs/screenshots/01-workspace-picker.png) First start: create, open or clone a workspace | ![First-run setup](docs/screenshots/02-setup-requirements.png) First-run setup: what is installed, what is missing |
| ![Editor](docs/screenshots/04-editor-autocomplete.png) Editing with `[[` completion | ![Diagrams](docs/screenshots/05-diagrams.png) Tables and Mermaid diagrams |
| ![Graph](docs/screenshots/06-graph.png) Graph of notes | ![Search](docs/screenshots/07-search.png) Search by meaning |
| ![Command palette](docs/screenshots/08-command-palette.png) Command palette | ![Workspaces](docs/screenshots/09-workspaces.png) Several workspaces open at once |
| ![Recording](docs/screenshots/14-recording.png) A recording: transcript, summary, minutes at a click | ![Minutes](docs/screenshots/15-minutes.png) Meeting minutes: decisions, action items, risks |
| ![Speech settings](docs/screenshots/10-settings-speech.png) Speech to text on this computer | ![MCP](docs/screenshots/11-settings-mcp.png) Connecting AI agents (MCP) |
| ![Sync](docs/screenshots/13-settings-sync.png) A workspace linked to a server | ![Dark](docs/screenshots/12-dark.png) Dark appearance |

## Build

Rust builds run on a remote machine through [rcargo](rcargo.toml); the UI is built there too.

```bash
rcargo remote sync                               # upload the working tree
rcargo remote shell sh scripts/build-web.sh      # build web/dist on the build machine
rcargo --pull build --release                    # compile, copy target/release/otake back
rcargo test --workspace
```

With a local toolchain: `sh scripts/build-web.sh && cargo build --release`.

`sh scripts/package-linux.sh` packs `target/release/otake` into `dist/`: the AppImage and a
tarball of the binary.

UI development: `cd web && npm install && npm run dev` (Vite on :5173, proxying `/api` to a
running `otake` on :7878).

## Layout

| Path | What |
|---|---|
| `crates/otake-core` | Workspace, link index, adapter contract, media pipeline, whisper and speaker recognition, minutes, sync, session |
| `crates/otake-uteke` | uteke adapter (managed process or external server) |
| `crates/otake` | CLI, HTTP API, MCP server, tokens and instance configuration, embedded UI |
| `web` | The UI (Svelte 5, CodeMirror 6) |
| `docs` | [API](docs/api.md), [architecture](docs/architecture.md), [research](docs/research.md) |
| `assets/brand` | The mark, the app icon and its PNG sizes; `logo-variants.png` shows the six candidates the mark was picked from |
| `packaging` | Desktop entry for the AppImage |

## License

[MIT](LICENSE)
