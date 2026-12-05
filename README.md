<p align="center"><img src="assets/brand/otake-icon-128.png" width="96" alt="Otake"></p>

# Otake

An Obsidian-like knowledge base in one Rust binary. Your vault is a folder of Markdown notes
and attachments; Otake gives it an editor, links, a graph and search, and hands the
"understanding" (indexing, search by meaning, similar notes) to a pluggable knowledge engine.
The default engine is [uteke](https://github.com/codecoradev/uteke).

- **Notes**: Markdown, `[[wikilinks]]`, embeds, backlinks, tags, outline, graph, daily notes,
  quick switcher, command palette.
- **Every file is indexed**: notes, PDF text, and images, audio and video either by reference
  (name and the notes that embed them) or, per kind, through a multimodal model
  (OpenAI-compatible API) whose description or transcript becomes searchable.
- **Headless**: the same binary serves one vault over HTTP for remote use; the web UI and the
  [API](docs/api.md) are the same in both modes.

![Otake: a note in reading view with outline, links, backlinks and similar notes](docs/screenshots/03-reading-view.png)

## Install

Linux desktop: download `Otake-<version>-x86_64.AppImage`, make it executable and run it. It
opens the app in a window of its own and stops when that window is closed. The same file is
the command line: `./Otake-*.AppImage serve --vault ~/Notes`. The published build needs glibc
2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40).

Anywhere else, or on a server: the `otake` binary from the tarball, or build it (below).

## Run

```bash
otake                                   # desktop: the vault picker in an app window
otake --vault ~/Notes                   # desktop, straight into a vault
otake --browser                         # desktop, in a tab of the default browser instead
otake serve --vault ~/Notes --host 0.0.0.0 --port 7878 --token "$OTAKE_TOKEN"   # headless
otake uteke status                      # which uteke-serve would be used
otake uteke install                     # download the pinned uteke release
```

The desktop window is the app mode of an installed Chrome, Chromium, Brave, Edge or Vivaldi
(`OTAKE_BROWSER` picks another one), with a browser profile of its own in Otake's data
directory. Without such a browser, or with `--browser`, the UI opens in the default browser
and the server runs until it is stopped (Ctrl+C).

The first run of a vault asks which engine to use and how media is indexed. With managed
uteke, Otake starts its own `uteke-serve` for the vault; if none is installed (or it is older
than 0.24.0) the setup offers to download it. The first start of uteke downloads its embedding
model (about 200 MB, once).

Headless: `GET /api/search?q=...` with `Authorization: Bearer <token>`, or open the address in
a browser and enter the token. Without `--token` one is generated and printed.

`OTAKE_LLM_BASE_URL`, `OTAKE_LLM_API_KEY`, `OTAKE_LLM_MODEL` configure the model without
writing a key to disk; set the URL together with the key, because a key is only ever sent to
the endpoint it was configured with. ffmpeg and ffprobe on `PATH` are needed for video frames
and for converting audio and image formats.

## Screenshots

| | |
|---|---|
| ![Vault picker](docs/screenshots/01-vault-picker.png) Vault picker | ![First-run setup](docs/screenshots/02-setup-engine.png) First-run setup: engine |
| ![Editor](docs/screenshots/04-editor-autocomplete.png) Editing with `[[` completion | ![Graph](docs/screenshots/08-graph.png) Graph of notes and attachments |
| ![Image](docs/screenshots/05-image-ai.png) An image, described and read by the model | ![Video](docs/screenshots/06-video-ai.png) A video: key frames and transcript |
| ![PDF](docs/screenshots/07-pdf.png) PDF with its extracted text | ![Search](docs/screenshots/09-search-semantic.png) Search by meaning, across languages and media |
| ![Quick switcher](docs/screenshots/10-quick-switcher.png) Quick switcher | ![Command palette](docs/screenshots/11-command-palette.png) Command palette |
| ![Settings](docs/screenshots/12-settings.png) Settings | ![Light theme](docs/screenshots/13-light-theme.png) Light theme |

The start-up splash: ![Splash](docs/screenshots/00-splash.gif)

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
| `crates/otake-core` | Vault, link index, adapter contract, media pipeline, session |
| `crates/otake-uteke` | uteke adapter (managed process or external server) |
| `crates/otake` | CLI, HTTP API, embedded UI |
| `web` | The UI (Svelte 5, CodeMirror 6) |
| `docs` | [API](docs/api.md), [architecture](docs/architecture.md), [research](docs/research.md) |
| `assets/brand` | The mark, the app icon and its PNG sizes; `logo-variants.png` shows the six candidates the mark was picked from |
| `packaging` | Desktop entry for the AppImage |

## License

[MIT](LICENSE)
