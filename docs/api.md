# Otake HTTP API

Everything the web UI does goes through this API, so a headless Otake is a complete
knowledge base for scripts and agents too.

- Base URL: `http://<host>:<port>` (default `http://127.0.0.1:7878`).
- All routes live under `/api`. Bodies and answers are JSON unless stated.
- Paths are vault-relative, `/`-separated, never start with `/`, never contain `..`.
  `""` is the vault root.
- Times (`mtime`, `processed_at`, `last_opened`) are Unix milliseconds.
- Errors: non-2xx with `{"error": "<code>", "message": "<human text>"}`.
  Codes: `unauthorized` (401), `invalid` (400), `not_found` (404), `conflict` (409),
  `no_vault` (409, no vault is open), `locked` (403, vault switching is disabled),
  `unavailable` (503, adapter or LLM not ready), `internal` (500).

## Authentication

Every route except `GET /api/session` and `POST /api/login` needs the server token.

- `Authorization: Bearer <token>`, or
- the `otake_session` cookie that `POST /api/login` sets (HttpOnly, SameSite=Strict).
  The page uses the cookie, so `<img>`, `<video>` and `<iframe>` can load `/api/raw`.
- Opening `/?token=<token>` in a browser sets the cookie and redirects to `/`. The window the
  desktop app opens itself uses `/?launch=<code>` instead: a code that works once, so the token
  never appears in a process list.

| Route | Body | Answer |
|---|---|---|
| `GET /api/session` | | `{"authenticated": bool, "version": "0.1.0"}` |
| `POST /api/login` | `{"token": "..."}` | 204 and the cookie; 401 `unauthorized` |
| `POST /api/logout` | | 204, cookie cleared |

## App and vaults

```ts
type VaultInfo = { name: string; path: string /* absolute, on the server */ };
type RecentVault = { name: string; path: string; last_opened: number; exists: boolean };
type AppInfo = {
  version: string;
  vault: VaultInfo | null;      // null: show the vault picker
  recent: RecentVault[];        // newest first
  vault_locked: boolean;        // true: the server was started for one vault; no picker
  home: string;                 // the server user's home directory (start of the folder browser)
};
```

| Route | Body / query | Answer |
|---|---|---|
| `GET /api/app` | | `AppInfo` |
| `GET /api/fs?path=<abs>` | `path` optional (default: `home`) | `{"path": abs, "parent": abs \| null, "dirs": [{"name", "path", "is_vault": bool}]}`; directories only, hidden ones left out. 403 `locked` when `vault_locked` |
| `POST /api/vault/create` | `{"parent": abs, "name": "My Vault"}` | `VaultInfo`; creates `<parent>/<name>`, opens it. 409 when the folder exists and is not empty |
| `POST /api/vault/open` | `{"path": abs}` | `VaultInfo`; any existing folder can be a vault |
| `POST /api/vault/close` | | 204 |
| `DELETE /api/recent?path=<abs>` | | 204; forgets a recent vault (files untouched) |

All three vault routes answer 403 `locked` when `vault_locked`.
Every route below answers 409 `no_vault` while no vault is open.

## Settings

```ts
type MediaMode = "reference" | "advanced";
type Settings = {
  setup_done: boolean;                 // false: show the first-run setup after the picker
  adapter: {
    kind: "uteke" | "builtin";
    uteke: {
      mode: "managed" | "external";    // managed: Otake runs uteke-serve for this vault
      url: string;                     // external only, e.g. "http://127.0.0.1:8767"
      token_set: boolean;              // read only
      token?: string | null;           // write only: omitted/null keeps, "" clears
      binary: string;                  // managed only: path to uteke-serve, "" = auto
    };
  };
  media: {
    image: MediaMode;                  // reference: indexed by name and by the notes that embed it
    audio: MediaMode;                  // advanced: sent to the multimodal model; the answer is indexed
    video: MediaMode;
    pdf_text: boolean;                 // extract and index the text of PDFs
  };
  llm: {
    base_url: string;                  // OpenAI-compatible, e.g. "https://api.openai.com/v1"
    api_key_set: boolean;              // read only
    api_key?: string | null;           // write only: omitted/null keeps, "" clears
    model: string;                     // multimodal chat model
    audio_strategy: "chat" | "transcription";   // chat: input_audio part; transcription: /audio/transcriptions
    transcription_model: string;
    video_strategy: "frames" | "video_url";     // frames: ffmpeg key frames + audio track; video_url: whole file
    video_frames: number;              // 1..32
    max_file_mb: number;               // larger payloads are downscaled or refused
    language: string;                  // language of the generated text, "" = the model decides
    overridden: ("base_url" | "api_key" | "model")[];   // read only: fixed by the server's environment
  };
  daily: { folder: string; format: string /* strftime, default "%Y-%m-%d" */ };
  attachments: { folder: string };     // where uploads from the editor go
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/settings` | | `Settings` |
| `PUT /api/settings` | whole `Settings` | `Settings`; a changed `adapter` restarts the adapter and re-indexes, a changed `media` or `llm` re-queues media |
| `POST /api/llm/test` | optional `{"base_url", "api_key", "model"}` (unsaved values to try) | `{"ok": bool, "model": string, "message": string}` (always 200) |

`OTAKE_LLM_BASE_URL`, `OTAKE_LLM_API_KEY` and `OTAKE_LLM_MODEL` in the server's environment win
over the stored settings. `GET` shows the effective `base_url` and `model` and lists the fixed
fields in `overridden`; `PUT` ignores what is sent for them.

An API key belongs to the endpoint it was entered for. Saving another `base_url` without a new
`api_key` clears the stored key, and a test of another `base_url` needs its key in the request:
neither a saved key nor the environment's key is sent to an endpoint it was not configured with.
When the key comes from the environment, set `OTAKE_LLM_BASE_URL` too.

## Status and adapter

```ts
type Status = {
  adapter: {
    kind: "uteke" | "builtin";
    mode: "managed" | "external" | null;
    state: "ready" | "starting" | "unavailable";
    message: string;                   // why it is not ready, or what it is doing
    version: string | null;
    semantic: boolean;                 // search by meaning available
    similar: boolean;                  // "similar notes" available
  };
  index: { total: number; indexed: number; pending: number; failed: number; running: boolean };
  media: { queued: number; processing: string | null /* path */; failed: number };
  ffmpeg: boolean;                     // needed for video frames and for converting audio/images
};
type UtekeProbe = {
  found: boolean;
  path: string | null;
  version: string | null;
  ok: boolean;                         // found and version >= min_version
  min_version: string;
  source: "settings" | "otake" | "path" | null;
  installable: boolean;                // a release exists for this OS/CPU
  pinned_version: string;              // the version "install" downloads
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/status` | | `Status` |
| `GET /api/adapter/uteke/probe` | | `UtekeProbe` |
| `POST /api/adapter/uteke/install` | | `UtekeProbe` after downloading the pinned release into Otake's data directory (checksum verified). Can take a minute |
| `POST /api/reindex` | `{"full": bool}` | 202; `full` forgets what was sent and sends everything again |

## Files

```ts
type Kind = "folder" | "note" | "image" | "pdf" | "audio" | "video" | "other";
type Entry = { path: string; name: string; kind: Kind; size: number; mtime: number };
type Link = {
  target: string;            // as written, without alias: "Note", "folder/Note#Heading", "pic.png"
  display: string | null;    // alias after "|"
  embed: boolean;            // ![[...]] or ![](...)
  line: number;              // 1-based
  resolved: string | null;   // vault path, null when nothing matches
  kind: Kind | null;         // kind of the resolved file
};
type Backlink = { path: string; title: string; line: number; context: string /* the line */; embed: boolean };
type MediaState = {
  mode: "reference" | "advanced" | "text";   // text: PDF text extraction
  status: "reference" | "queued" | "processing" | "done" | "failed";
  text: string | null;       // generated description / transcript / extracted text (Markdown)
  error: string | null;
  model: string | null;
  processed_at: number | null;
};
type FileMeta = {
  path: string; kind: Kind; title: string; size: number; mtime: number;
  tags: string[];                                   // without "#", notes only
  headings: { level: number; text: string; line: number }[];
  links: Link[];                                    // outgoing, notes only
  backlinks: Backlink[];
  media: MediaState | null;                         // image, pdf, audio, video only
};
```

| Route | Body / query | Answer |
|---|---|---|
| `GET /api/tree` | | `{"name": vault name, "entries": Entry[]}`; flat, every folder and file, sorted by path. Hidden entries and `.otake` are left out |
| `GET /api/note?path=` | | `{"path", "content", "mtime", "meta": FileMeta}`; notes only |
| `PUT /api/note?path=` | `{"content": string, "base_mtime"?: number}` | `{"mtime", "meta": FileMeta}`; 409 `conflict` when `base_mtime` is given and the file changed on disk since |
| `POST /api/note` | `{"path": "folder/Name.md", "content"?: string}` | `Entry`; parent folders are created; 409 when it exists |
| `POST /api/folder` | `{"path": "a/b"}` | `Entry` |
| `POST /api/move` | `{"from": path, "to": path}` | `{"entry": Entry, "updated_notes": number}`; file or folder, rename or move; links in other notes are rewritten; 409 when `to` exists |
| `DELETE /api/entry?path=` | | 204; moved to `.otake/trash/` |
| `POST /api/upload?dir=&name=` | raw file bytes (any content type) | `Entry`; without `dir` the file goes to the attachments folder, an empty `dir` is the vault root; an existing name gets a ` 1`, ` 2` suffix |
| `GET /api/raw?path=` | | the file's bytes with its content type; `Range` supported |
| `GET /api/meta?path=` | | `FileMeta`; any file |
| `POST /api/resolve` | `{"from": path, "links": string[]}` | `{"resolved": {"<link>": {"path": string, "kind": Kind} \| null}}`; the same resolver as `Link.resolved` |
| `POST /api/media/process` | `{"path": path}` | 202; sends one image, audio or video file to the model now, whatever its mode |
| `POST /api/daily` | | `{"path": string, "created": bool}`; today's daily note, created when missing |

Link resolution (wikilinks `[[Target]]`, `[[Target|alias]]`, `[[Target#Heading]]`, embeds
`![[file]]`, and relative Markdown links): the part before `#` is tried as (1) an exact vault
path, (2) that path plus `.md`, (3) the same two relative to the linking note's folder,
(4) a file whose name, or name without `.md`, equals it ignoring case; with several
candidates the one in the linking note's folder wins, then the shortest path.

## Knowledge

```ts
type Hit = { path: string; title: string; kind: Kind; snippet: string; heading: string; score: number };
```

| Route | Query | Answer |
|---|---|---|
| `GET /api/search?q=&mode=&limit=` | `mode`: `hybrid` (default), `semantic`, `fts`; `limit` 1..50, default 20 | `{"hits": Hit[], "mode": string, "adapter": string, "degraded": bool}`; `degraded`: the adapter was not ready and a plain text scan of the notes answered |
| `GET /api/similar?path=&limit=` | | `{"hits": Hit[]}`; empty when the adapter cannot do it |
| `GET /api/tags` | | `[{"tag": string, "count": number}]`, most used first |
| `GET /api/tag?name=` | | `[{"path", "title"}]`: notes with that tag or a nested tag below it |
| `GET /api/graph` | | `{"nodes": [{"id": string, "title": string, "kind": Kind, "exists": bool}], "edges": [{"source": id, "target": id, "embed": bool}]}`; `id` is the vault path, or `?<target>` for a link to a note that does not exist. Attachments appear only when something links to them |

## Events

`GET /api/events` is a Server-Sent Events stream. Each event has a name and JSON data.

| Event | Data | Meaning |
|---|---|---|
| `tree` | `{}` | files were added, removed or renamed: reload `/api/tree` |
| `file` | `{"path", "mtime"}` | a file's content changed (also after the UI's own save: compare `mtime`) |
| `meta` | `{"path"}` | derived data changed (media processed, backlinks of that file changed) |
| `status` | `{}` | reload `/api/status` |
| `vault` | `{}` | a vault was opened or closed: reload `/api/app` |
