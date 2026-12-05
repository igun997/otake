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

## Run

```bash
otake                                   # desktop: opens the vault picker in your browser
otake --vault ~/Notes                   # desktop, straight into a vault
otake serve --vault ~/Notes --host 0.0.0.0 --port 7878 --token "$OTAKE_TOKEN"   # headless
otake uteke status                      # which uteke-serve would be used
otake uteke install                     # download the pinned uteke release
```

The first run of a vault asks which engine to use and how media is indexed. With managed
uteke, Otake starts its own `uteke-serve` for the vault; if none is installed (or it is older
than 0.24.0) the setup offers to download it. The first start of uteke downloads its embedding
model (about 200 MB, once).

Headless: `GET /api/search?q=...` with `Authorization: Bearer <token>`, or open the address in
a browser and enter the token. Without `--token` one is generated and printed.
`OTAKE_LLM_BASE_URL`, `OTAKE_LLM_API_KEY`, `OTAKE_LLM_MODEL` configure the model without
writing a key to disk. ffmpeg and ffprobe on `PATH` are needed for video frames and for
converting audio and image formats.

## Build

Rust builds run on a remote machine through [rcargo](rcargo.toml); the UI is built there too.

```bash
rcargo remote sync                               # upload the working tree
rcargo remote shell sh scripts/build-web.sh      # build web/dist on the build machine
rcargo --pull build --release                    # compile, copy target/release/otake back
rcargo test --workspace
```

With a local toolchain: `sh scripts/build-web.sh && cargo build --release`.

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

## License

[MIT](LICENSE)
