# Research: Obsidian features and the uteke engine

What Otake copies from Obsidian, what uteke offers as the knowledge engine, and the
decisions that follow. Verified against uteke v0.24.2 (source and a running server).

## Obsidian: what makes it Obsidian

| Obsidian feature | In Otake |
|---|---|
| Vault = a plain folder of Markdown files; vault picker at launch (create, open folder, recent) | Same. Otake's own data sits in `<vault>/.otake`; an Obsidian vault opens as is |
| Ribbon, left sidebar (files, search, tags), tabs, right sidebar | Same layout |
| File explorer: folders, new note/folder, rename, move by drag, delete to trash | Same; trash is `<vault>/.otake/trash` |
| Editor: source mode and reading view (Ctrl/Cmd+E) | Same (CodeMirror 6, as in Obsidian). Live Preview (WYSIWYG) is not built |
| Wikilinks `[[Note]]`, aliases `[[Note\|text]]`, heading links `[[Note#Heading]]`, `[[` autocomplete | Same; link resolution follows Obsidian's "shortest path" rule |
| Embeds `![[file]]`: images, audio, video, PDF, other notes | Same |
| Renaming a note updates links to it | Same, for wikilinks and relative Markdown links |
| Backlinks, outgoing links, outline | Right sidebar |
| Tags `#tag`, nested `#a/b`, `tags:` in front matter; properties | Tags tab; properties table in reading view |
| Graph view | Force-directed canvas; notes, linked attachments, missing notes |
| Quick switcher (Ctrl/Cmd+O), command palette (Ctrl/Cmd+P) | Same |
| Daily notes | Folder and date format in settings |
| Attachments folder, paste/drop to attach | Same |
| Callouts, task lists, tables | Reading view |
| Search | Delegated to the knowledge engine: keyword, by meaning, hybrid |
| Themes | Dark and light |
| Canvas, plugins, Sync, Publish, templates, bookmarks, split panes | Not built |

What Obsidian does not have and Otake adds: search by meaning and "similar notes" from the
engine, indexed text for PDFs and (optionally) for images, audio and video, and a headless
server with an HTTP API.

## uteke

[uteke](https://github.com/codecoradev/uteke) is a single Rust binary: SQLite + FTS5 for text, a
local ONNX embedding model (EmbeddingGemma, about 200 MB, downloaded on first start) and an
HNSW vector index, fused by reciprocal rank. `uteke-serve` exposes it over HTTP (default port
8767, bearer token).

What Otake uses:

| uteke | Used for |
|---|---|
| `POST /doc/create`, `/doc/update` (slug, title, Markdown content, tags) | One document per vault file. uteke chunks and embeds it |
| `DELETE /doc/delete?slug=` | Removed or moved files |
| `POST /doc/search` (`hybrid`, `semantic`, `fts`; returns the matching chunk and its heading) | The search tab |
| `POST /doc/similar` (since 0.24.0) | "Similar" in the right sidebar |
| `POST /doc/list` | Emptying this vault's documents on a full re-index |
| `GET /health` (version, with a valid token) | Readiness and the minimum-version check |

Facts that shaped the adapter:

- **Text only.** uteke stores no binary files. The vault folder stays the source of truth;
  uteke gets text: the note, the PDF's extracted text, a model's description or transcript of
  a media file, or a short reference text (name, path, notes that embed it).
- **Slugs are global.** A slug is `ot-<vault id>-<readable tail>-<hash of the path>`, so several
  vaults can share one external server and Otake only ever touches its own documents. The
  document title carries the vault path, which is what comes back in search results.
- **Create is an upsert**, with `409` in some cases: the adapter falls back to `/doc/update`.
- **`429` while two embedding requests run**: the adapter waits and retries.
- **FTS queries are FTS5 syntax**: `zebra-crossing` matches nothing because `-` is an operator.
  For `fts` mode the adapter sends punctuation as spaces.
- **The store is locked by one process.** A managed server left behind by a killed Otake is
  stopped on the next start (its pid is recorded in the store folder).
- **Model location** is `$UTEKE_HOME/models`. Managed stores link that folder to one shared
  folder, so the model is downloaded once for all vaults.
- The uteke installed on a machine may be old (0.9.0 was found on the development laptop; it
  lacks most of the document API). Otake checks the version and can download the pinned release
  (checksum verified) into its own data folder, leaving the user's installation alone.

Not used: uteke's memories, rooms and MCP endpoint. They are reachable directly on an external
uteke server; Otake's subject is the vault.

## Decisions

| Question | Decision | Why |
|---|---|---|
| UI technology | One Rust binary (axum) with the web UI embedded (Svelte 5, CodeMirror 6) | A headless, remotely reachable server is required anyway; the same UI then works locally and remotely. Markdown editing, PDF, audio, video and the graph are solved problems in a browser |
| Source of truth | The vault folder | Obsidian compatibility; files survive any engine; binaries need a home |
| Engine coupling | A `KnowledgeAdapter` trait (upsert, remove, search, similar, health). `uteke` and a built-in keyword adapter implement it | "Agnostic core": Otake renders and organizes, the engine understands |
| Running uteke | Managed (Otake starts `uteke-serve` per vault, store in `<vault>/.otake/uteke`) or external (URL + token) | Works out of the box, and can point at a shared or hosted server |
| Media | Per kind (image, audio, video): *reference* or *advanced*. Advanced sends the file to a multimodal model through an OpenAI-compatible API and indexes the answer | A model call costs money and time; the user chooses per kind. One file can be processed on demand |
