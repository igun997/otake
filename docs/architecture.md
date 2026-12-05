# Architecture

```mermaid
flowchart LR
  UI[Web UI<br/>Svelte + CodeMirror] -- HTTP + SSE --> S[otake<br/>axum server]
  Agent[Scripts, agents] -- HTTP API --> S
  S --> Sess[Session<br/>otake-core]
  Sess --> V[(Vault folder<br/>notes + attachments)]
  Sess --> A{{KnowledgeAdapter}}
  A --> U[uteke-serve<br/>managed or external]
  A --> B[built-in keyword index]
  Sess --> M[Media pipeline]
  M -- OpenAI-compatible API --> LLM[Multimodal model]
  M --> F[ffmpeg / ffprobe]
```

## Crates

| Crate | Role |
|---|---|
| `otake-core` | Vault files, Markdown parsing (links, tags, headings), link index and resolver, settings, the adapter contract and the built-in adapter, the media pipeline, the OpenAI-compatible client, and `Session`, which ties them together |
| `otake-uteke` | The uteke adapter: HTTP client, managed `uteke-serve` process, version probe, release download |
| `otake` | The binary: CLI, HTTP API, authentication, embedded web UI. `state.rs` maps an adapter name to its implementation; a new engine is one more arm there |

`web/` is the UI. `scripts/build-web.sh` builds it into `web/dist`, which the binary embeds
at compile time.

## Desktop

The desktop app is the same server on loopback plus a window. `window.rs` starts an installed
Chromium-family browser in app mode (`--app=<url>`) with a profile of its own, so that browser
process lives exactly as long as the window; when it ends, the server stops and takes the
managed engine with it. Without such a browser (or with `--browser`) the default browser opens
and the server runs until it is stopped. A second desktop app next to a running one listens on
a free port. `scripts/package-linux.sh` wraps the binary into an AppImage.

`index.html` carries the splash (the mark drawn in, inline CSS) so it shows before the UI's
code arrives; `boot.js` applies the saved theme before the first paint. The animation plays
once per tab and not at all with reduced motion.

## What lives where

- **Vault folder**: notes and attachments, nothing else. Hidden entries are ignored.
- **`<vault>/.otake/`**: `config.toml` (settings, including secrets; mode 0600), `state.json`
  (which document was sent with which content, content hashes), `derived/<sha256>.json` (PDF
  text, model output, keyed by file content), `trash/`, `tmp/`, and `uteke/` (the managed
  engine's store).
- **`~/.config/otake/app.json`**: recent vaults.
- **`~/.local/share/otake/`**: the downloaded uteke release, the shared embedding model, and
  `window/`, the browser profile of the desktop window.

## The index loop

1. A change arrives: an API write, or the file watcher (debounced) for edits made by other
   programs.
2. `Session::rescan` walks the folder, re-parses notes whose size or mtime changed, swaps in a
   new link index, and emits `tree`, `file` and `meta` events.
3. The sync worker plans one document per file and compares its signature with what was sent:
   - note: the file's text;
   - PDF: its extracted text (when enabled);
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
| Audio | `chat` strategy: an `input_audio` part (mp3 or wav; other formats converted). `transcription` strategy: `POST /audio/transcriptions` |
| Video | `frames` strategy: N evenly spaced frames plus the audio track (as audio input, or transcribed first). If the model refuses audio, the frames are sent alone and the text says so. `video_url` strategy: the whole file as a `video_url` part, for servers that accept it |

The answer is stored under the file's content hash: moving or renaming a file never costs a
second model call. A failure is stored too and retried when the model settings change or on
request. `OTAKE_LLM_BASE_URL`, `OTAKE_LLM_API_KEY` and `OTAKE_LLM_MODEL` override the stored
settings, so a server needs no key on disk. A key is bound to its endpoint: neither the stored
key nor the environment's is sent to a URL it was not configured with.

A chat request that fails in passing (gateway errors, 429, an answer without text) is sent up
to three times.

## Security

- Every API call needs the server token (bearer, or a session cookie that holds a digest of
  it). A token is generated when none is given; the server never runs open.
- Vault paths are normalized and checked against symlink escapes; hidden paths (`.otake`)
  are not reachable through the API.
- Vault files are served with `nosniff` and a sandboxing CSP, so a file cannot run script in
  the UI's origin. The UI sanitizes rendered Markdown.
- `otake serve` binds one vault and disables folder browsing unless `--allow-vault-switch`.
- No TLS: put a reverse proxy in front when the network is not trusted.
