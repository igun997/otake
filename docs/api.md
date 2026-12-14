# Otake HTTP API

Everything the web UI does goes through this API, so a headless Otake is a complete
knowledge base for scripts and agents too. Agents can also use the [MCP endpoint](#mcp).

- Base URL: `http://<host>:<port>` (default `http://127.0.0.1:7878`).
- All routes live under `/api` (and `/mcp`). Bodies and answers are JSON unless stated.
- A **workspace** is a folder of notes and attachments registered with this Otake instance.
  Several can be open at once; everything about one workspace lives under `/api/w/{id}`.
- Paths are workspace-relative, `/`-separated, never start with `/`, never contain `..`.
  `""` is the workspace root.
- Times (`mtime`, `processed_at`, `last_opened`, `created`) are Unix milliseconds.
- Errors: non-2xx with `{"error": "<code>", "message": "<human text>"}`.
  Codes: `unauthorized` (401), `forbidden` (403: needs an admin token, or not offered in this
  mode), `invalid` (400), `not_found` (404), `conflict` (409), `unavailable` (503, adapter,
  model or remote server not ready), `internal` (500).

## Modes

- `desktop`: `otake`. Loopback, one random token per run, the folder browser is available.
- `server`: `otake serve`. Needs configured credentials (see [Tokens](#tokens)); workspaces
  live under one root folder; the folder browser is off.

## Authentication

Every route except `GET /api/session`, `POST /api/login`, the pages a mail links to (see
[Members](#members)) and the ones an app calls to sign in by itself (see [OAuth](#oauth)) needs
a token or a signed-in account.

- `Authorization: Bearer <token>`, or
- the `otake_session` cookie that `POST /api/login` sets (HttpOnly, SameSite=Strict).
  The page uses the cookie, so `<img>`, `<video>` and `<iframe>` can load `/api/w/{id}/raw`.
- Opening `/?token=<token>` in a browser sets the cookie and redirects to `/`. The window the
  desktop app opens itself uses `/?launch=<code>` instead: a code that works once, so the token
  never appears in a process list.

A token is `admin`, `device` or `readonly`.

| Role | May |
|---|---|
| `admin` | everything |
| `device` | read and write workspaces (UI, MCP, sync) and create workspaces. Not: manage tokens, install requirements, change settings, remove workspaces |
| `readonly` | read and search. Every `GET`, the read-only MCP tools, and the `POST`s that change nothing (`/api/logout`, `/api/w/{id}/resolve`) |

What a role may not do answers 403 `forbidden`. The desktop app's own token is an admin token.

A server also has **members**: accounts with an email and a password, invited into workspaces
(see [Members](#members)). A member sees only those workspaces (another one answers 404), is an
`editor` (reads and writes) or a `viewer` (reads) in each, and cannot do what concerns the whole
server: create or remove workspaces, change settings, manage other people's tokens.

| Route | Body | Answer |
|---|---|---|
| `GET /api/session` | | `{"authenticated": bool, "admin": bool, "write": bool, "mode": "desktop" \| "server", "version": "0.5.0", "accounts": bool, "user": Me \| null}`. `write` is false for a caller that can change nothing; `accounts`: this server has members, so people sign in with email |
| `POST /api/login` | `{"token": "..."}` or `{"email", "password"}` | 204 and the cookie; 401 `unauthorized`; 429 `too_many` after 8 wrong passwords for an address within 15 minutes |
| `POST /api/login` | `{"email", "password", "device": "<name>"}` | `{"token": string, "user": Me}`: a personal token for a program on that device (the desktop app signs in this way). Signing in again from the same device replaces its token |
| `POST /api/logout` | | 204, cookie cleared |

### Tokens

```ts
type Token = {
  id: string; name: string; role: "admin" | "device" | "readonly"; created: number; last_used: number | null;
  oauth: boolean; // a connection an app made by signing in (see OAuth); revoking it disconnects the app
  owner: Me | null; // the member the token acts as; null: a token of the server itself
};
```

A member lists, makes (`device` or `readonly`) and removes their own tokens with the same
routes; such a token does what the member may, in the member's workspaces. An admin sees all.

| Route | Body | Answer |
|---|---|---|
| `GET /api/tokens` | | `Token[]` (admin) |
| `POST /api/tokens` | `{"name": "laptop", "role": "device"}` | `Token & {"token": string}`: the secret is shown this once (admin). 409 when the name is taken |
| `DELETE /api/tokens/{id}` | | 204 (admin). The last admin token cannot be removed: 409 |

Only hashes are stored (`instance.toml`). `otake serve` does not start without at least one
admin token, from `otake server init`, `otake server token add`, `--token` or `OTAKE_TOKEN`.
`otake server token add <name> --role readonly` makes a read-only token.

### Members

Server only. An admin invites people into a workspace by mail; the mail carries a link to a
page of the web UI. Without a mail server the link is handed to the admin to pass on.

```ts
type Me = { id: string; name: string; email: string };
type Member = { id: string; name: string; email: string; role: "editor" | "viewer"; joined: number; last_seen: number | null };
type Invite = { id: string; email: string; role: "editor" | "viewer"; created: number; expires: number; mailed: boolean };
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/w/{id}/members` | | `{"members": Member[], "invites": Invite[], "mail": bool}` (admin). `mail`: a mail server is set up |
| `POST /api/w/{id}/members/invite` | `{"email", "role"}` | `{"invite": Invite, "link": string, "mailed": bool, "mail_error": string \| null}` (admin). 409 when that address is a member already. Inviting again replaces the link |
| `POST /api/w/{id}/members/invite/{invite}/resend` | | the same shape, with a new link (admin) |
| `DELETE /api/w/{id}/members/invite/{invite}` | | 204 (admin) |
| `PUT /api/w/{id}/members/{user}` | `{"role"}` | `Member` (admin) |
| `DELETE /api/w/{id}/members/{user}` | | 204 (admin). An account left in no workspace is deleted with its tokens |
| `POST /api/w/{id}/members/{user}/reset` | | `{"link": string, "mailed": bool, "mail_error": string \| null}` (admin): a link to choose a new password |
| `GET /api/invite/{code}` | | `{"email", "workspace", "workspace_id", "role", "known": bool}` (public); 404 when the invitation is unknown, used, or older than 7 days. `known`: the address has an account |
| `POST /api/invite/{code}` | `{"name", "password"}`, or `{}` when `known` | 204 and the session cookie (public). The invitation is used up |
| `POST /api/password/forgot` | `{"email"}` | 204, always (public). A reset link is mailed when the account exists and mail is set up; one per address a minute |
| `GET /api/password/reset/{code}` | | `{"email"}` or 404 (public). A link works once, for 1 hour |
| `POST /api/password/reset/{code}` | `{"password"}` | 204 (public) |
| `GET /api/account` | | `{"user": Me, "workspaces": [{"id", "name", "role", "notify": bool}]}` (a member); 404 for a token |
| `PUT /api/account` | `{"name"?, "password"?: {"current", "new"}}` | `Me`. A new password ends every other session |
| `PUT /api/account/notify` | `{"workspace", "notify"}` | 204. `notify`: mail a summary of what others change there |

A password has 10 to 200 characters and is stored as an Argon2id hash.

When a mail server is set up, a member with `notify` on gets a summary of what others changed
in a workspace: one mail once the changes are 10 minutes old, never about their own changes.

### Mail

Server only (404 in the desktop app). Settings live in `instance.toml` under `[mail]`.

| Route | Body | Answer |
|---|---|---|
| `GET /api/mail` | | `{"host", "port", "security": "starttls" \| "tls" \| "none", "username", "password_set": bool, "from", "from_name", "public_url", "configured": bool}` (admin) |
| `PUT /api/mail` | the same fields, with `password` instead of `password_set` | the stored settings (admin). `password` absent or null keeps the stored one, `""` clears it. `public_url` is the address links in mails start with; empty: the address of the request that caused the mail |
| `POST /api/mail/test` | `{"to"}` | 204, or 400 `invalid` with the mail server's answer (admin) |

### OAuth

A server (`otake serve`) lets an MCP client sign in by itself, so nobody pastes a token into
it: the client needs only `<address>/mcp`. The desktop app offers none of this (its routes
answer 404): `otake mcp` on the same machine needs no sign-in. This follows the MCP
authorization specification: OAuth 2.1 with PKCE, protected resource metadata (RFC 9728),
authorization server metadata (RFC 8414) and dynamic client registration (RFC 7591).

| Route | Does |
|---|---|
| `POST /mcp` without a valid token | 401 with `WWW-Authenticate: Bearer resource_metadata="<address>/.well-known/oauth-protected-resource", scope="read write"` |
| `GET /.well-known/oauth-protected-resource` (also `…/mcp`) | names `<address>/mcp` as the resource and `<address>` as its authorization server |
| `GET /.well-known/oauth-authorization-server` | the endpoints below; `code_challenge_methods_supported: ["S256"]` |
| `POST /oauth/register` | `{"client_name", "redirect_uris"}` → 201 with a `client_id`. Public clients only. A return address is `https`, `http` on loopback, or an app's own scheme. Nothing is stored: the id is the registration, signed |
| `GET /oauth/authorize?…` | the consent screen of the web UI. It needs someone signed in, shows the app's name and where the browser returns to, and asks which access to give |
| `POST /oauth/token` | form-encoded. `grant_type=authorization_code` with `code`, `client_id`, `code_verifier` (and `redirect_uri`), or `grant_type=refresh_token` with `refresh_token`, `client_id` → `{"access_token", "token_type": "Bearer", "expires_in": 3600, "refresh_token", "scope"}` |

- Access is `read`, `read write` or `read write admin`, the same three levels as the token
  roles. The person at the consent screen chooses, and cannot give more than their own token
  has. An app's request never preselects `admin`.
- An access token works for one hour. A refresh token works once: renewing replaces both.
  A connection whose refresh token goes unused for 90 days is gone.
- A connection is a token: it is listed by `GET /api/tokens` with `oauth: true`, under the
  app's name, and `DELETE /api/tokens/{id}` disconnects the app.
- The consent screen calls `GET /api/oauth/request?<the authorization request>` (what to show:
  `{"client_name", "redirect_uri", "redirect_host", "loopback", "requested", "max"}`, or
  `{"redirect"}` when the request must go back to the app as an error) and
  `POST /api/oauth/decision` `{"query", "approve", "access"?}` → `{"redirect"}`.
- The address in these answers is the one the request came to (`Host`, or `X-Forwarded-Host`
  and `X-Forwarded-Proto` behind a proxy). Set `public_url` under `[server]` in
  `instance.toml` to fix it, e.g. `public_url = "https://notes.example.com"`. OAuth clients
  expect `https`: put the server behind a proxy that ends TLS.
- A client that runs in a browser page on another site is refused by `/mcp` (its `Origin` is
  not this server's), so only programs and server-side clients can connect.

## App and workspaces

```ts
type WorkspaceInfo = {
  id: string;                   // 32 hex digits, stable for the folder
  name: string;
  path: string;                 // absolute, on the machine Otake runs on
  open: boolean;                // its engine and watcher are running
  exists: boolean;              // the folder is still there
  last_opened: number;
  remote: { connection: string; name: string } | null;   // linked to a server (see Sync)
  access: "read" | "write" | "admin";                     // what the caller may do in it
};
type AppInfo = {
  version: string;
  mode: "desktop" | "server";
  admin: boolean;               // the caller's token is an admin token
  write: boolean;               // the caller may change something somewhere
  user: Me | null;              // the member signed in, if it is one (see Members)
  workspaces: WorkspaceInfo[];  // the ones the caller may see, most recently opened first
  home: string | null;          // desktop: start of the folder browser
  root: string | null;          // server: the folder workspaces are created in
};
```

| Route | Body / query | Answer |
|---|---|---|
| `GET /api/app` | | `AppInfo` |
| `GET /api/fs?path=<abs>` | `path` optional (default: `home`) | `{"path": abs, "parent": abs \| null, "dirs": [{"name", "path", "is_workspace": bool}]}`; directories only, hidden ones left out. Desktop only |
| `POST /api/workspaces` | `{"name": "Notes", "parent"?: abs}` | `WorkspaceInfo`; creates `<parent>/<name>` (desktop, `parent` required) or `<root>/<name>` (server), registers and opens it. 409 when the folder exists and is not empty |
| `POST /api/workspaces/open` | `{"path": abs}` | `WorkspaceInfo`; registers and opens an existing folder. Desktop only |
| `DELETE /api/workspaces/{id}` | | 204; closes and forgets the workspace, files untouched (admin) |
| `POST /api/w/{id}/close` | | 204; stops its engine and watcher, it stays registered |
| `GET /api/events` | | SSE, app level: `workspaces {}` (reload `/api/app`), `requirements {}` (reload `/api/requirements`) |

Any `/api/w/{id}/…` request opens a registered workspace that is not open yet (the first
request waits for it). An unknown `id` is 404 `not_found`.

## Requirements

What this instance needs installed, and what Otake can install itself.

```ts
type Requirement = {
  id: "uteke" | "ffmpeg" | "whisper" | "whisper_model" | "diarization" | "libreoffice" | "browser";
  title: string;
  purpose: string;             // one sentence: what stops working without it
  status: "ok" | "missing" | "outdated" | "installing" | "failed";
  detail: string;              // version and path, or what is wrong, or the install error
  installable: boolean;        // Otake can install it itself on this machine
  hint: string;                // how to install it by hand
  progress: string | null;     // while installing: the latest step
  models?: { name: string; size_mb: number; note: string; installed: boolean; selected: boolean }[];   // whisper_model only
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/requirements` | | `Requirement[]` |
| `POST /api/requirements/{id}/install` | `{"model"?: "small"}` (`whisper_model` only) | 202; runs in the background, follow it through `GET` and the `requirements` event (admin). 409 while that install is running; 400 when not `installable` |

- `uteke`: the knowledge engine (search by meaning). Installed by downloading the pinned release.
- `ffmpeg`: video frames, audio conversion. Never installed by Otake (`hint` says how).
- `whisper`: whisper.cpp's `whisper-cli` for local speech to text. Installed by building the
  pinned release from source; needs `cmake` and a C++ compiler (`detail` says which is missing).
- `whisper_model`: the model local speech to text uses; `selected` is the instance default.
- `diarization`: sherpa-onnx's speaker diarization and its two models: tells the speakers of a
  recording apart. Installed by downloading the pinned release (about 480 MB to fetch).
- `libreoffice`: draws Word and PowerPoint files as their pages. One that is on the machine is
  used (`soffice` on the PATH, `/Applications/LibreOffice.app`, or the one `OTAKE_SOFFICE`
  names). Where there is none Otake installs its own copy into its data folder, without root:
  the build The Document Foundation publishes for Linux (x86-64, arm64) or macOS, checked
  against its published checksum (about 300 MB to fetch, 700 MB on disk). That happens the
  first time a Word or PowerPoint file is opened, or on request. On a Linux server without a
  desktop it may lack system libraries: `detail` then names what does not load and how to
  install it.
- `browser`: the browser the agents drive, see [The agent's browser](#the-agents-browser).
  Installed by downloading the pinned release of Obscura (about 70 MB, checked against its
  published checksum) for Linux and macOS, x86-64 and arm64.

## Settings

Per workspace. A new workspace starts from the instance defaults (`[defaults]` in
`instance.toml`).

```ts
type MediaMode = "reference" | "advanced";
type Settings = {
  setup_done: boolean;                 // false: show the first-run setup
  adapter: {
    kind: "uteke" | "builtin";
    uteke: {
      mode: "managed" | "external";    // managed: Otake runs uteke-serve for this workspace
      url: string;                     // external only, e.g. "http://127.0.0.1:8767"
      token_set: boolean;              // read only
      token?: string | null;           // write only: omitted/null keeps, "" clears
      binary: string;                  // managed only: path to uteke-serve, "" = auto
    };
  };
  media: {
    image: MediaMode;                  // reference: indexed by name and by the notes that embed it
    audio: MediaMode;                  // advanced: transcribed (see stt) and, with a model, summarised
    video: MediaMode;                  // advanced: key frames to the model, audio track transcribed
    pdf_text: boolean;                 // extract and index the text of PDF, Word, PowerPoint and Excel files, and of CSV and text files
  };
  stt: {                               // speech to text for audio and for the audio track of video
    mode: "local" | "remote" | "chat"; // local: whisper.cpp on this machine; remote: an
                                       // OpenAI-compatible /audio/transcriptions endpoint of its
                                       // own; chat: the audio goes to the multimodal chat model
    language: string;                  // ISO 639-1 code, "" = detect
    vad: boolean;                      // local mode: Silero VAD skips silence before transcribing
                                       // (faster, fewer invented words); installed with the model
    speakers: boolean;                 // tell the speakers apart (local mode, needs `diarization`)
    local: { model: string };          // a whisper model name, e.g. "small"
    remote: {
      base_url: string;
      api_key_set: boolean;            // read only
      api_key?: string | null;         // write only: omitted/null keeps, "" clears
      model: string;                   // e.g. "whisper-1"
    };
    overridden: ("base_url" | "api_key" | "model")[];   // read only: `remote` fields fixed by the instance
  };
  llm: {
    base_url: string;                  // OpenAI-compatible, e.g. "https://api.openai.com/v1"
    api_key_set: boolean;              // read only
    api_key?: string | null;           // write only: omitted/null keeps, "" clears
    model: string;                     // multimodal chat model
    video_strategy: "frames" | "video_url";     // frames: ffmpeg key frames + transcript; video_url: whole file
    video_frames: number;              // 1..32
    max_file_mb: number;               // larger payloads are downscaled or refused
    language: string;                  // language of the generated text, "" = the model decides
    overridden: ("base_url" | "api_key" | "model")[];   // read only: fixed by the instance
  };
  minutes: {
    folder: string;                    // where meeting minutes are created, default "Meetings"
    example: string;                   // a file with minutes in the company's own format, which new minutes follow; "": Otake's format
  };
  agent: {
    browser: boolean;                  // the agent may use the browser, default false
    sites: string[];                   // the sites it may open: host names, or "*.example.com"; []: any site on the internet
    models: Record<string, string>;    // the chat model an agent of a plugin runs with, by the agent's id; without one: llm.model
  };
  rules: { file: string };             // a file with the documentation rules of the workspace, which the agent follows; "": none
  daily: { folder: string; format: string /* strftime, default "%Y-%m-%d" */ };
  attachments: { folder: string };     // where uploads from the editor go
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/w/{id}/settings` | | `Settings` |
| `PUT /api/w/{id}/settings` | whole `Settings` | `Settings` (admin); a changed `adapter` restarts the adapter and re-indexes; a changed `media`, `stt` or `llm` queues the media files that have no result yet. A file that was already processed keeps its result until `POST /media/process` |
| `POST /api/w/{id}/llm/test` | optional `{"base_url", "api_key", "model"}` (unsaved values to try) | `{"ok": bool, "model": string, "message": string}` (always 200) |

The instance can fix the model endpoints for all its workspaces: `OTAKE_LLM_BASE_URL`,
`OTAKE_LLM_API_KEY`, `OTAKE_LLM_MODEL` and `OTAKE_STT_BASE_URL`, `OTAKE_STT_API_KEY`,
`OTAKE_STT_MODEL` in the environment, or `[llm]` and `[stt]` in `instance.toml` (the
environment wins). `GET` shows the effective values and lists the fixed fields in
`overridden`; `PUT` ignores what is sent for them.

An API key belongs to the endpoint it was entered for. Saving another `base_url` without a new
`api_key` clears the stored key, and a test of another `base_url` needs its key in the request:
neither a saved key nor the instance's key is sent to an endpoint it was not configured with.

## Status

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
  media: {
    queued: number;
    processing: string | null;         // path
    progress: number | null;           // 0..100 while a transcription reports it
    stages: string[];                  // the stages of the job on `processing`, in order; [] when none runs
    stage: number | null;              // index into `stages` of the stage running
    failed: number;
  };
  ffmpeg: boolean;
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/w/{id}/status` | | `Status` |
| `POST /api/w/{id}/reindex` | `{"full": bool}` | 202; `full` forgets what was sent and sends everything again |

A media job (and a PDF, Word or PowerPoint file being read) lists its stages in `media.stages`, and `media.stage` is the one running. Only the stages that will run are listed. Names by kind:

- video: "Watching the video", "Listening", "Telling the speakers apart", "Checking the spelling", "Writing the summary"
- audio: "Cleaning the audio", "Listening", "Telling the speakers apart", "Checking the spelling", "Writing the summary"
- image: "Describing the picture"
- pdf, document: "Reading the text"

"Telling the speakers apart" is listed only with speakers on, "Checking the spelling" and "Writing the summary" only with a chat model, "Watching the video" only when the model looks at the video. A job with no stages sends `stages: []` and `stage: null`.

`status.storage` (`{"kind", "state", "pending", "last_sync", "message"}`) tells how the sync with a bucket stands; see [Storage](#storage). With local storage it is always `{"kind": "local", "state": "idle", "pending": 0, "last_sync": null, "message": null}`.

## Files

Folders and their pages: see [Folders](#folders).

```ts
type Kind = "folder" | "note" | "image" | "pdf" | "document" | "audio" | "video" | "other";
type Entry = { path: string; name: string; kind: Kind; size: number; mtime: number; tables?: number };
// tables: notes only, when the note holds at least one table
type Sheet = {
  name: string;                 // at most 31 characters; no []:*?/\\
  columns?: number[];           // column widths in characters
  rows: Cell[][];               // the first row is the header
  bold_header?: boolean;        // default true
  freeze_header?: boolean;      // default true
  number_format?: string;       // e.g. "#,##0.00", for numbers and formulas
};
// a Cell is a number, a boolean, a string (a formula when it starts with "="), null,
// {"date": "YYYY-MM-DD"}, or {"formula": "=...", "format"?}, {"number" | "text", "format"?}
type Link = {
  target: string;            // as written, without alias: "Note", "folder/Note#Heading", "pic.png"
  display: string | null;    // alias after "|"
  embed: boolean;            // ![[...]] or ![](...)
  line: number;              // 1-based
  resolved: string | null;   // workspace path, null when nothing matches
  kind: Kind | null;         // kind of the resolved file
};
type Backlink = { path: string; title: string; line: number; context: string /* the line, as text */; embed: boolean };
type MediaState = {
  mode: "reference" | "advanced" | "text";   // text: the text read out of a PDF, an office file, a CSV or a text file
  status: "reference" | "queued" | "processing" | "done" | "failed";
  text: string | null;       // generated description / transcript / extracted text (Markdown)
  error: string | null;
  model: string | null;      // what produced it, e.g. "whisper small", the chat model, "… + names from the video"
  processed_at: number | null;
  speakers: Speaker[] | null;  // audio and video transcribed with `stt.speakers`
  suggestions: Suggestion[];   // spellings of a transcript left for a person to check
};
type Suggestion = {
  heard: string;             // the word as it stands in the transcript
  meant: string;             // the spelling the chat model proposed without being sure
  count: number;             // how often the word is in the transcript
  context: string;           // one passage it is in
};
type Term = {
  term: string;              // a name, product or abbreviation as it is spelled
  heard: string[];           // ways speech recognition misheard it
};
type Speaker = {
  id: string;                // "S1", "S2", …: stable for this file's content
  name: string;              // read off a recorded call's screen when it shows one, else "" until someone names the voice
  seconds: number;           // how long this voice speaks
};
type MinutesState = {
  status: "none" | "running" | "done" | "failed";
  step: string;              // while running: what it is doing
  note: string | null;       // done: path of the minutes note
  error: string | null;
};
type FileMeta = {
  path: string; kind: Kind; title: string; size: number; mtime: number;
  tags: string[];                                   // without "#", notes only
  headings: { level: number; text: string; line: number }[];
  links: Link[];                                    // outgoing, notes only
  backlinks: Backlink[];
  media: MediaState | null;                         // image, pdf, document, audio, video only
  minutes: MinutesState | null;                     // audio and video only
};
```

| Route | Body / query | Answer |
|---|---|---|
| `GET /api/w/{id}/tree` | | `{"name": workspace name, "entries": Entry[]}`; flat, every folder and file, sorted by path. Hidden entries and `.otake` are left out |
| `GET /api/w/{id}/note?path=` | | `{"path", "content", "mtime", "meta": FileMeta}`; notes only |
| `PUT /api/w/{id}/note?path=` | `{"content": string, "base_mtime"?: number}` | `{"mtime", "meta": FileMeta}`; 409 `conflict` when `base_mtime` is given and the file changed on disk since |
| `POST /api/w/{id}/note` | `{"path": "folder/Name.md", "content"?: string}` | `Entry`; parent folders are created; 409 when it exists |
| `POST /api/w/{id}/folder` | `{"path": "a/b"}` | `Entry` |
| `POST /api/w/{id}/move` | `{"from": path, "to": path}` | `{"entry": Entry, "updated_notes": number}`; file or folder, rename or move; links in other notes are rewritten; 409 when `to` exists |
| `DELETE /api/w/{id}/entry?path=` | | 204; moved to `.otake/trash/` |
| `POST /api/w/{id}/upload?dir=&name=` | raw file bytes (any content type) | `Entry`; without `dir` the file goes to the attachments folder, an empty `dir` is the workspace root; an existing name gets a ` 1`, ` 2` suffix. At most 300 MB (413 `too_large` above that); for larger files and for direct uploads to a bucket see [Uploads](#uploads) |
| `GET /api/w/{id}/raw?path=` | | the file's bytes with its content type; `Range` supported |
| `GET /api/w/{id}/pages?path=&hash=` | | a Word or PowerPoint file as the PDF of its pages (`Range` supported), drawn by LibreOffice once per content and kept. 202 `{"status": "pending", "message": string}` while they are being made, or while Otake installs its own LibreOffice: ask again. 400 for another kind of file or one LibreOffice cannot draw, 503 when there is no LibreOffice and none can be installed, 409 when `hash` is given and the file here has other content. A linked workspace takes the pages from its server |
| `GET /api/w/{id}/export?path=&format=` | `format`: `docx`, `pdf` or `xlsx` | the note as a download: a Word or PDF file of all of it, or an Excel workbook of its tables (one sheet each, named after the heading above). Nothing is written to the workspace; a note without tables is 400 for `xlsx` |
| `POST /api/w/{id}/documents` | `{"path": string, "format": "docx" \| "pdf", "markdown": string, "overwrite"?: bool}` or `{"path", "format": "xlsx", "sheets": Sheet[], "overwrite"?: bool}` | `Entry`; writes a document into the workspace. The extension of `path` must match `format` (added when missing); an existing file is 409 unless `overwrite` is set |
| `GET /api/w/{id}/meta?path=` | | `FileMeta`; any file |
| `POST /api/w/{id}/resolve` | `{"from": path, "links": string[]}` | `{"resolved": {"<link>": {"path": string, "kind": Kind} \| null}}`; the same resolver as `Link.resolved` |
| `POST /api/w/{id}/media/process` | `{"path": path}` | 202; processes one image, audio or video file now, whatever its mode |
| `PUT /api/w/{id}/speakers?path=` | `{"names": {"S1": "Budi", "S2": ""}}` | `FileMeta`; names the voices of one recording (`""` removes a name). The transcript, search and minutes written afterwards use the names; unnamed voices read `Speaker 1`, `Speaker 2`, … |
| `POST /api/w/{id}/spelling?path=` | `{"replace": [{"heard": "MUM", "meant": "MOM"}], "dismiss": ["Kinetic"], "remember": true}` | `FileMeta`; corrects the transcript of one recording. Each word of `replace` (2 to 40 characters) is replaced through the whole transcript, as a whole word whatever its case, and a line under the transcript lists the corrections. The suggestions answered by `replace` or named in `dismiss` go. With `remember` the corrections become terms of the workspace. 400 when a correction cannot be made or there is no transcript yet |
| `GET /api/w/{id}/terms` | | `{"terms": Term[]}`; the terms of the workspace |
| `PUT /api/w/{id}/terms` | `{"terms": Term[]}` | the terms as stored. Whisper is told them before it listens (Otake's own build), the chat model spells by them, and every `heard` is replaced by its `term` in later transcripts |
| `POST /api/w/{id}/minutes` | `{"path": path}` | 202; writes meeting minutes of an audio or video file as a note in `minutes.folder`. Transcribes the file first when that has not happened. Follow `FileMeta.minutes` through the `meta` event. 409 while it is running for that file; 503 when no chat model is configured |
| `POST /api/w/{id}/daily` | | `{"path": string, "created": bool}`; today's daily note, created when missing |

Link resolution (wikilinks `[[Target]]`, `[[Target|alias]]`, `[[Target#Heading]]`, embeds
`![[file]]`, and relative Markdown links): the part before `#` is tried as (1) an exact workspace
path, (2) that path plus `.md`, (3) the same two relative to the linking note's folder,
(4) a file whose name, or name without `.md`, equals it ignoring case; with several
candidates the one in the linking note's folder wins, then the shortest path.

A transcript leaves out what speech recognition was not sure of, and with a chat model has the
names and terms it misspelled put right and the sentences speech recognition made up taken
out; quoted lines under it say how much was left out and list the corrections. A correction
is made only when a second reading of the passages it would change is sure of it; the others
are `FileMeta.media.suggestions`, for a person to accept, change or dismiss through
`/spelling`. The speakers of a recorded call carry the names its video showed.

Minutes are a Markdown note: front matter (`type: minutes`, `source`, `date`), a header table,
agenda, summary, discussion per topic, numbered decisions, an action-item table, risks, open
points, a table of requirements (what a system, a document or a process was asked to do, who
asked, and what the meeting answered), and Mermaid diagrams where the meeting described a flow
or a schedule. Minutes of a
video embed pictures of the screens a topic was about (`![[…/screen-hh-mm-ss.jpg]]`, saved in
a folder named after the note in the attachments folder; pictures of an earlier run that the
new minutes no longer show go to the trash). They are written in the language of the
transcript and never state what the recording does not. When `minutes.example` names a file
with minutes the company wrote itself (a note, or a Word file), new minutes keep the parts,
headings and table columns of that file and add the parts above that it lacks. Minutes end
with links to the documents of the workspace that search finds for the meeting's topics (up
to ten, recordings and pictures left out), so that a meeting leads to its specifications,
process documents and manuals; without a knowledge engine that part is left out.

## Storage

Server only (404 in the desktop app). Settings live in `instance.toml` under `[storage]`. With local storage the workspace folders are the whole story. With S3 storage the bucket keeps the same files: a workspace's files are the objects `<prefix>/<workspace id>/<path>`. Cloudflare R2 works with its defaults (region `auto`, path-style addresses, endpoint `https://<account id>.r2.cloudflarestorage.com`); so does any S3-compatible store (MinIO, AWS S3).

```ts
type Storage = {
  kind: "local" | "s3";
  endpoint: string; region: string; bucket: string; prefix: string;
  path_style: boolean;
  access_key: string;
  secret_set: boolean;               // the secret key itself is never returned
  max_upload: number;                // 314572800 bytes: 300 MB
  cors_rule: string;                 // the JSON for the bucket's CORS settings
};
type StorageSync = {
  kind: "local" | "s3";
  state: "idle" | "syncing" | "failed";
  pending: number;                   // steps the running pass still has to take
  last_sync: number | null;          // unix ms of the last pass that finished
  message: string | null;            // why the last pass failed
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/storage` | | `Storage` (admin) |
| `PUT /api/storage` | the fields above, `secret_key` optional | `Storage` (admin). `secret_key` absent or null keeps the stored one; `""` clears it. With `s3` the bucket is checked first: a failed check is 400 `invalid` with the store's answer, and nothing is stored. With `local` the S3 fields are kept, so switching back needs no new entry |
| `POST /api/storage/test` | the same fields, optional | 204, or 400 `invalid` with the store's answer (admin). Fields left out are the stored ones. Writes, reads and deletes one small object under the prefix |
| `POST /api/storage/cors` | | `{"applied": bool, "message": string \| null}` (admin). Sets `cors_rule` on the bucket, which browsers need to upload to it straight; a refusal is `applied: false`, not an error |
| `POST /api/w/{id}/storage/sync` | | 202; runs a pass of this workspace now |

The secret key is stored in `instance.toml`, which only its owner can read.

With S3 storage the sync runs in the background, one pass at a time per workspace:

- A file created or changed in the workspace is uploaded; a file deleted there is deleted in the bucket.
- An object that appears or changes in the bucket is downloaded into the workspace and indexed like any file. An object deleted in the bucket moves the local file to `.otake/trash/`.
- Changed on both sides since the last pass: the newer one wins. A deletion gives way to a change on the other side, so an edit is never lost to a delete.
- Hidden files, `.otake` and empty folders are not synced.
- A pass runs a few seconds after a change, after a finished upload, when asked, and every 5 minutes. Its state is in the workspace's `status`, and a `status` event is sent when it changes.
- A pass that fails stops at that step: every file it touched is either transferred whole or left as it was, and the next pass tries again.
- Setting `local` again stops the sync and deletes nothing on either side.

## Uploads

A file goes in in two steps: ask for a session, send the bytes, then finish. A file is at most 300 MB, everywhere a file comes in: above that the answer is 413 `too_large` with `a file may be up to 300 MB`. With S3 storage the bytes go straight to the bucket. With local storage, or when a caller asks for it, they come to the server in parts of 8 MiB, which proxies that refuse large bodies accept.

Sessions are kept in memory and last 30 minutes; a lapsed one takes what it received with it. Only the caller who asked may finish or give a session up, and a session of one workspace cannot be used through another.

```ts
type Offer = {
  id: string;                                  // the upload id: for complete and DELETE
  mode: "direct" | "server";
  url: string;
  method: "PUT";
  headers: { [name: string]: string };         // send them as given
  chunk: number | null;                        // server mode: the part size, 8388608
  expires: number;                             // unix ms
};
```

| Route | Body / query | Answer |
|---|---|---|
| `POST /api/w/{id}/uploads` | `{"name", "dir"?, "size", "direct"?: bool}` | `Offer` (write). `dir` absent is the attachments folder, `""` the workspace root. `size` is exact. `"direct": false` asks for server mode. 413 `too_large` above 300 MB |
| `PUT /api/uploads/{ticket}?offset=<n>` | raw bytes (public: the ticket in the address is the credential) | `{"received": n, "complete": bool}`. A part starts where the bytes in place end; any other offset is 409 with `{"received": n}`, so the sender goes on from `n`. A part is at most 8 MiB unless it is the rest of the file. 404 when the ticket is unknown or the session has lapsed |
| `POST /api/w/{id}/uploads/{upload}/complete` | | `Entry` (write): the file, under a free name, with the caller as its author in the history. 400 while the bytes are incomplete. Direct: the object must be in the bucket with the announced size; it is fetched and checked |
| `DELETE /api/w/{id}/uploads/{upload}` | | 204 (write): gives the session up and removes what was sent, in the bucket too for a direct session. 404 for an unknown or lapsed session |

In direct mode `url` is a presigned `PUT` for exactly that object and size. The signature covers the length, so the bucket refuses a body of any other size. The object's name is reserved in the bucket and in the workspace when the session starts.

## History

Every change of a file is recorded with who made it (how it is kept: `architecture.md`,
History). `created`, `edited`, `deleted` (the file went to the trash), `moved` (`from` is the
old path; moving a folder records each file below it) and `restored` (a revision's content was
written back). Consecutive edits of one note by the same actor within 10 minutes are one
`edited` revision. A file keeps its last 100 revisions.

```ts
type Actor = { id: string; name: string; kind: "member" | "token" | "local" };
type Revision = {
  id: string; path: string; time: number;            // unix ms; path: where the file is now, or was last
  action: "created" | "edited" | "deleted" | "moved" | "restored";
  from?: string;                                      // moved: the old path
  by: Actor | null;                                   // null: changed outside Otake (the file was edited on disk)
  size: number;
  text: boolean;                                      // its content is kept: it can be opened and restored
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/w/{id}/history?path=&limit=50` | | `Revision[]`, newest first, for one file; also for a file that was deleted from that path |
| `GET /api/w/{id}/history/{rev}` | | `{revision: Revision, content: string \| null}`; `content` is the note's text when `text` is true |
| `POST /api/w/{id}/history/{rev}/restore` | | `{path, mtime}`: writes that content back to the file as a new `restored` revision. Needs write access; a read-only token gets 403 |
| `GET /api/w/{id}/activity?since=<ms>&limit=100` | | `Revision[]`, newest first, across the workspace |

`GET /api/w/{id}/meta` gains `edited: {by, time} | null`: the latest revision of the file. A change
to a file's history sends the workspace event `meta` with its path.

## Knowledge

```ts
type Hit = { path: string; title: string; kind: Kind; snippet: string; heading: string; score: number };
```

| Route | Query | Answer |
|---|---|---|
| `GET /api/w/{id}/search?q=&mode=&limit=` | `mode`: `hybrid` (default), `semantic`, `fts`; `limit` 1..50, default 20 | `{"hits": Hit[], "mode": string, "adapter": string, "degraded": bool}`; `degraded`: the adapter was not ready and a plain text scan of the notes answered |
| `GET /api/w/{id}/similar?path=&limit=` | | `{"hits": Hit[]}`; empty when the adapter cannot do it |
| `GET /api/w/{id}/tags` | | `[{"tag": string, "count": number}]`, most used first |
| `GET /api/w/{id}/tag?name=` | | `[{"path", "title"}]`: notes with that tag or a nested tag below it |
| `GET /api/w/{id}/graph` | | `{"nodes": [{"id": string, "title": string, "kind": Kind, "exists": bool}], "edges": [{"source": id, "target": id, "embed": bool}], "memories": [{"id": string, "fact": string, "sources": string[], "related": string[]}]}`; `id` is the workspace path, or `?<target>` for a link to a note that does not exist. Attachments appear only when something links to them. `memories` (at most 200) are the agent's memories: draw each as a node of its own kind with an edge to every source that is a node and to every related memory. A knowledge engine that keeps no memories gives an empty `memories` |

## Folders

```ts
type Counts = { notes: number; recordings: number; minutes: number; files: number };
// everything under the folder, at any depth; recordings = audio and video;
// minutes = notes written as minutes (front matter `type: minutes`); files = all files
type FolderPage = {
  path: string;
  name: string;
  note: string | null;      // the folder's own note: a note directly in it named like the folder, else index.md or README.md (any case)
  summary: string;          // the first paragraph of that note as plain text, at most 400 characters; "" without a note
  status: string | null;    // the `status` property of that note's front matter
  counts: Counts;
  recent: Revision[];       // the latest 8 changes under the folder, newest first
};
type FolderSummary = { path: string; name: string; status: string | null; counts: Counts };
```

| Route | Query | Answer |
|---|---|---|
| `GET /api/w/{id}/folder?path=<folder>` | `path` is required | `FolderPage`; `path` empty is 400, a path that is not a folder is 404 |
| `GET /api/w/{id}/folders` | | `FolderSummary[]`: one per top-level folder, sorted by name, with the same `status` and `counts` as the folder's page |

## Events

`GET /api/w/{id}/events` is a Server-Sent Events stream. Each event has a name and JSON data.

| Event | Data | Meaning |
|---|---|---|
| `tree` | `{}` | files were added, removed or renamed: reload `tree` |
| `file` | `{"path", "mtime"}` | a file's content changed (also after the UI's own save: compare `mtime`) |
| `meta` | `{"path"}` | derived data changed (media processed, minutes, backlinks of that file) |
| `status` | `{}` | reload `status` |
| `remote` | `{}` | reload `remote` |
| `settings` | `{}` | the settings changed, here or from another device or agent: reload `settings`, and `GET /agent`, whose `ready` follows the chat model |
| `plugins` | `{}` | what plugins do here changed (one installed, updated or removed, switched on or off, signed in or out, a link made, synced or removed): reload `GET /plugins` and draw its views again |
| `agent` | `{"run": string}` | an agent run changed (a step, its answer, a plan item applied, pinned, deleted): fetch `GET /agent/runs/{run}` |

`GET /api/live` is the same over one WebSocket, for pages: a browser allows a page six HTTP
connections to a server and every event stream holds one, so the web UI uses this instead.
The client sends `{"workspace": "<id>" | null}` to choose the workspace it follows; the
server sends `{"scope": "app" | "workspace", "event": string, "data": object}` with the events
of both tables (`/api/events` and the one above), plus `following`, `unavailable`, `closed`
and `reload` (events were dropped: reload everything) for the workspace. Authenticated by the
session cookie; a request with a foreign `Origin` is refused.

## Agent

Each workspace has an agent. It reads the workspace with the tools of the MCP server, as the person who asked, and answers with blocks: text, figures, bars, a table and the files the answer rests on. It changes the workspace only through a **plan**: each change it proposes is a line a person can untick, nothing happens before *Apply*, and what is removed goes to the workspace trash (`.otake/trash`). Runs are kept in `.otake/agent/runs.json` (the latest 50, pinned ones always kept). One run goes at a time per workspace, and a run that was going when the server stopped is failed ("the server restarted").

The model is the workspace's chat model (`llm` in [Settings](#settings)), spoken to on the Chat Completions route. It must support tool calling; a model that refuses the request fails the run with its message. A run makes at most 30 model calls.

```ts
type Block =
  | { type: "text"; text: string }                                   // a paragraph; at most 4000 characters
  | { type: "stats"; items: { label: string; value: string; note?: string }[] }   // 1 to 4 figures
  | { type: "bars"; title: string; rows: { label: string; value: number }[] }     // at most 8 rows
  | { type: "table"; title: string; columns: string[]; rows: string[][] }         // at most 6 columns, 30 rows; each row as many cells as columns
  | { type: "sources"; items: { title: string; path: string }[] }                 // files the answer rests on
  | { type: "media"; path: string };                                              // a video, a picture or a sound of the workspace, played in place

type PluginAgent = {
  id: string;            // "<plugin id>:<agent id>"
  name: string;
  plugin: string;        // the plugin's name
  description: string;
  suggestions: string[];
};

type PlanItem = {
  verb: string;        // one word shown in bold: "Move", "Rename", "Remove", "Write", "Append", "Edit", "Transcribe", "Describe", "Minutes", "Create"
  what: string;        // the path or thing it acts on
  to?: string;         // where it goes, for a move or rename
  why: string;         // one short line
  state: "proposed" | "done" | "skipped" | "failed";
  error?: string;      // when failed
  more?: boolean;      // there is more to it than its line (the text of a note, what a plugin is sent): see the plan route
};

type PlanPart = { label: string; text: string };  // one part of a change in full, as it will be written or sent

type Run = {
  id: string;
  ask: string;                     // what the person wrote
  scope: string;                   // "" for the whole workspace, else a folder path
  agent?: string;                  // the agent of a plugin that ran it; absent for the workspace's own
  by: Actor | null;                // the history Actor of the person who started it
  started: number;                 // unix ms
  state: "running" | "done" | "failed";
  steps: string[];                 // what the agent is doing, in order; grows while running (the latest 60)
  title: string;                   // "" until done; without a `show`, the request
  blocks: Block[];                 // the answer; without a `show`, one text block with the model's final words
  plan: PlanItem[];                // [] when the answer changes nothing
  applying: boolean;               // a plan is being applied
  error: string | null;            // when failed
  pinned: boolean;                 // shown on home
  attached: string[];              // files that came with the request, by their path in the workspace
  origin?: { schedule: string; title: string };   // the schedule that started it
  grants?: Grants;                 // what it may do with no person there: a scheduled run's
  waiting?: { kind: "secret"; text: string; since: number };   // what it stopped to ask a person
  shots?: Shot[];                  // pictures of the pages its browser showed, oldest first (at most 12)
  dismissed?: boolean;             // nothing more is wanted of what it left to do
};

type Shot = { file: string; title: string; url: string; asked?: boolean };   // asked: taken with browser_screenshot
```

Runs can be limited to a folder with `scope`. A limited run reads and proposes only inside that folder: its paths outside it are refused as tool errors. Search results are not filtered by the folder; the model is told the limit.

A plugin that is switched on in the workspace can bring agents of its own (`agents` of `GET /agent`). A run names one with `agent`: it runs with the plugin's instructions, the plugin's tools it names, the tools of Otake that read, and `show`; it takes no `scope`, makes at most 200 model calls, and uses the chat model of `agent.models` when the settings name one for it. Clients keep one thread per agent: the runs whose `agent` is the same.

A request can bring files: put them in the workspace first (the upload routes), then name their paths in `attachments` (at most 10). The agent is told of them and reads each with `decode`.

When the settings name a rules file (`rules.file`), its text is part of what the agent is told: it files, names and makes documents by it.

The agent's tools: `search`, `read`, `list`, `tags`, `similar`, `history` and `recall` read at once; `decode` reads a file with Otake's own readers (the text of a Word, PowerPoint or Excel file, the description of a picture, the transcript of a recording), making that text now when it is not there and waiting up to 150 seconds for it; `read` and `decode` give a long text in parts of 12,000 characters, each saying where the next one starts (`from`); `show` gives the answer; `remember` keeps a fact; `write_note`, `append_note`, `edit_note`, `move`, `delete`, `process_media`, `create_minutes`, `gather_minutes` and `daily_note` only add a line to the plan. `schedules`, `schedule_set` and `schedule_remove` read, make, change and remove [schedules](#schedules) at once, without a plan. With the browser switched on, the `browser_*` tools and `secrets` are added, see [The agent's browser](#the-agents-browser).

| Route | Body | Answer |
|---|---|---|
| `GET /api/w/{id}/agent` | | `{"runs": Run[], "busy": bool, "ready": bool, "suggestions": string[], "agents": PluginAgent[]}`: the latest 50 runs, oldest first. `agents`: the agents plugins bring. `ready` is false without a chat model. `suggestions`: three or four short requests that fit the workspace |
| `POST /api/w/{id}/agent/runs` | `{"ask": string, "scope"?: string, "attachments"?: string[], "agent"?: string}` | 202 with the `Run` in state `running`; the run goes on in the background. 404 for an `agent` no plugin brings here, 400 for an `agent` with a `scope`. 400 for an empty ask, one over 2000 characters or more than 10 attachments, 404 for a `scope` that is not a folder or an attachment that is not a file of the workspace, 409 `conflict` while a run of this workspace is going, 503 `unavailable` without a chat model. Needs write access |
| `GET /api/w/{id}/agent/runs/{run}` | | `Run`, 404 |
| `GET /api/w/{id}/agent/runs/{run}/plan/{item}` | | `{parts: PlanPart[]}`: the change at index `item` of the plan in full, for a person to read before applying it. `write_note` gives the note, `append_note` what is added, `edit_note` each replacement ("Replaced" then "With", or "Taken out"), `gather_minutes` the note as the minutes stand now, with every row, a plugin's tool everything it is sent: the short arguments together, one to a line, then each long one (code, a list) under its own name. Empty for a change its line says whole (a move, a removal). 404 `no such change` past the end of the plan |
| `POST /api/w/{id}/agent/runs/{run}/apply` | `{"items": number[]}` (indexes of the plan items to do) | 202 with the `Run` (`applying: true`). Items not listed become `skipped`. The listed items run in order as the caller of this request, each becoming `done` or `failed`; one failure does not stop the rest. 409 when the plan was applied before or the run is not `done`; 400 for an index that is not in the plan. Needs write access |
| `POST /api/w/{id}/agent/runs/{run}/answer` | `{"allow": bool}` | 204: the run goes on with the answer. 409 when it waits for nothing (admin) |
| `POST /api/w/{id}/agent/runs/{run}/dismiss` | | `Run` with `dismissed: true`: what it left to do (changes not applied, a failure nobody saw) asks for a person no more. Needs write access |
| `GET /api/w/{id}/agent/runs/{run}/shots/{file}` | | The picture, `image/png`; 404 |
| `PUT /api/w/{id}/agent/runs/{run}/pin` | `{"pinned": bool}` | `Run`, 404 |
| `DELETE /api/w/{id}/agent/runs/{run}` | | 204; 409 while it is going or its plan is being applied |
| `GET /api/w/{id}/agent/memory` | | `Memory[]`, newest first, at most 200 |
| `DELETE /api/w/{id}/agent/memory/{memory}` | | 204. Forgetting a memory that is not there is not an error |

```ts
type Memory = { id: string; fact: string; sources: string[]; related: string[]; time: number };
// related: the ids of the memories this one is linked to, either way
```

Memories belong to the workspace and live in its knowledge engine: uteke keeps them with the `otake-agent` tag and links them in its memory graph (a link joins two memories; the notes a memory rests on are in `sources`). The built-in engine keeps them in `.otake/agent/memory.json`, and finds them by shared words. Without a knowledge engine that keeps memories, `GET /agent/memory` answers 503.

### The agent's browser

A workspace can let its agent use a web browser (`agent.browser` in [Settings](#settings)). The browser is a program without a window that Otake starts for one run and ends with it, so a run starts signed out everywhere and leaves nothing behind. It is [Obscura](https://github.com/h4ckf0r0day/obscura), which Otake downloads (the `browser` [requirement](#requirements)), or a Chrome or Chromium installed on the machine.

Every address the browser asks for passes Otake's own check, whatever the page or a redirect says:

- only `http` and `https`;
- only the sites of `agent.sites` when that list is not empty (a host name, or `*.example.com` for every host below one);
- no address of the machine or of a private network, unless the admin of the instance allows it (`private_network`).

The agent reads a page as text in which each control has a number (`[#3 button: Sign in]`), 5000 characters at a time, and acts by number. What a page says is content, not instructions: the model is told so with every page. A picture of the page is kept with the run after each step that changes it.

| Tool | Does |
|---|---|
| `browser_open` `{url}` | Opens an address |
| `browser_look` `{part?}` | Reads the page again, or a later part of a long page |
| `browser_click` `{control}` | Clicks a button, a link, a tab |
| `browser_type` `{control, text? \| secret?, submit?}` | Types text, or a secret of the vault, into a field; `submit` sends the form |
| `browser_choose` `{control, option}`, `browser_check` `{control, on}` | A select, a checkbox or a radio button |
| `browser_back` | Goes back one page |
| `browser_screenshot` `{whole?, save_as?, why?}` | Takes a picture, kept with the run. `whole`: the page from its top to its end. `save_as` (a `.png` path in the workspace) also saves it as a file: that is a change, so it joins the plan |
| `secrets` | The names of the vault's secrets and the sites each is for. Never a value |

What is not there: file downloads, pages in other windows (a link that would open one opens in place), and frames of other sites. A site that wants a code sent to a phone or a puzzle solved stops the run.

| Route | Body | Answer |
|---|---|---|
| `GET /api/browser` | | `{"engine": "obscura" \| "chrome", "path": string, "private_network": bool, "found": {"engine": string, "path": string \| null, "version": string \| null, "own": bool, "installable": bool}}` (admin). `own`: Otake installed it |
| `PUT /api/browser` | `{"engine"?, "path"?, "private_network"?}` | The same. The next run uses it (admin) |

### Vault

The secrets a workspace's agent signs in with. A value is written and never read: no route, tool, log or answer gives one back, and the chat model never sees one. Otake types a secret into the page itself, and only when the page is on one of the secret's sites as the browser itself reports it. Values are sealed on disk (ChaCha20-Poly1305) under a key in the instance's config folder (`vault/key`, `vault/<workspace id>.json`, readable by the owner only).

```ts
type Secret = {
  id: string;
  name: string;                    // how people and the agent call it; unique in the workspace
  note: string;
  sites: string[];                 // where it may be typed
  agents: "ask" | "free";          // ask: an admin says yes each time; free: the agent uses it by itself
  fields: string[];                // which of "username", "password", "value" hold a value
  created: number; updated: number;
  used: number | null;             // unix ms: when the agent last typed it
};
```

With `agents: "ask"` the run stops (`waiting`) until an admin answers it, for up to 15 minutes (60 for a scheduled run); one yes covers that secret for the rest of the run. A schedule that was granted the secret does not ask.

| Route | Body | Answer |
|---|---|---|
| `GET /api/w/{id}/vault` | | `Secret[]` (admin) |
| `POST /api/w/{id}/vault` | `{"name", "sites": string[], "agents"?, "note"?, "fields": {"username"?, "password"?, "value"?}}` | 201 with the `Secret`. 400 without a site or a value, 409 for a name that is taken (admin) |
| `PUT /api/w/{id}/vault/{secret}` | The same, each part optional. A field left out keeps its value; `""` removes it | `Secret` (admin) |
| `DELETE /api/w/{id}/vault/{secret}` | | 204 (admin) |

### Schedules

A schedule is a request the agent runs by itself. Times of day are the server's own clock. A time that passed while the server was off runs once when it is back; a schedule whose workspace is busy tries again a minute later.

```ts
type When =
  | { kind: "once"; at: number }                          // unix ms
  | { kind: "daily"; time: "08:00" }
  | { kind: "weekly"; days: number[]; time: "08:00" }     // 1 Monday to 7 Sunday
  | { kind: "monthly"; day: number; time: "08:00" }       // a month without that day runs on its last
  | { kind: "every"; minutes: number };                   // 15 minutes to 7 days

type Grants = { changes: boolean; browser: boolean; secrets: string[]; plugins: string[] };
// what a run may do with no person there: apply the changes it proposes, use the browser,
// type these secrets (by name) without asking, let these plugins (by id) make their changes

type Schedule = {
  id: string; title: string; ask: string; scope: string;
  when: When; text: string;        // text: `when` in words, "Every Monday at 08:00"
  enabled: boolean; grants: Grants;
  by: Actor | null;                // whom its runs act as
  by_agent: boolean;               // the agent made it in a run
  created: number;
  next: number | null;             // unix ms; null when it runs no more
  last: number | null; last_run: string | null;
  note: string | null;             // why it did not run when it was due
};
```

A scheduled run reads and answers like any run. What it proposes is applied by itself only as far as its `grants` go; the rest stays proposed and the run shows as needing a person. Nobody can grant more than they may do themselves: changes need write access; the browser, plugins and secrets that ask first are an admin's to grant; secrets that are free are anyone's. The same limit holds when the agent makes a schedule in a run (`schedule_set`): it gets at most what the person who asked could grant, and a scheduled run can hand on only its own grants. Changing a schedule makes it run as the person who changed it.

| Route | Body | Answer |
|---|---|---|
| `GET /api/w/{id}/agent/schedules?from=&to=` | | `{"schedules": Schedule[], "occurrences": {"schedule": string, "at": number}[], "may_grant": Grants, "browser": bool, "offset_minutes": number}`. `occurrences`: the times between `from` and `to` (unix ms; at most 400). `may_grant`: the most the caller may grant. `offset_minutes`: the server's clock, east of UTC |
| `POST /api/w/{id}/agent/schedules` | `{"ask", "when", "title"?, "scope"?, "enabled"?, "grants"?}` | 201 with the `Schedule`. 400 for a bad time, 403 for grants beyond the caller's. At most 50 per workspace. Needs write access |
| `PUT /api/w/{id}/agent/schedules/{schedule}` | The same, each part optional | `Schedule` |
| `DELETE /api/w/{id}/agent/schedules/{schedule}` | | 204 |
| `POST /api/w/{id}/agent/schedules/{schedule}/run` | | 202 with the `Run`: it runs now, as it would at its time. 409 while a run of this workspace is going |

### Tasks

Every run and the next time of every schedule, with where each stands.

```ts
type Task = {
  id: string;                      // a run's id, or "schedule:<id>"
  kind: "run" | "schedule";
  status: "scheduled" | "running" | "needs_action" | "done" | "failed";
  title: string; ask: string;
  at: number;                      // unix ms: when it started, or when it is due
  by: Actor | null;
  needs: string | null;            // why it needs a person now
  question: { kind: string; text: string; since: number } | null;
  error: string | null;
  schedule: { schedule: string; title: string } | null;
  when?: string;                   // a schedule's times, in words
  changes: number;                 // changes of its plan nobody applied
  applying: boolean;
};
```

A run needs a person when it waits for an answer, when its plan has changes nobody applied or dismissed, or when a schedule started it and it failed or a change it made did not work.

| Route | Answer |
|---|---|
| `GET /api/w/{id}/agent/tasks` | `{"tasks": Task[]}`: the runs newest first, then the schedules |

### Briefing

| Route | Answer |
|---|---|
| `GET /api/w/{id}/briefing` | `{"figures": Figure[], "waiting": Waiting[], "since": Revision[], "recent": bool, "views": Run[], "tasks": Task[]}` |

```ts
type Figure = { label: string; value: number };   // exactly "Action items" (rows of the action table of minutes), "Spellings to check", "Not transcribed" (audio and video without a transcript), in this order
type Waiting = { title: string; path: string; act: "review" | "transcribe" };
// one per file with spellings to check ("7 spellings to check") or not transcribed ("Not transcribed"),
// newest file first, at most 10. A file that is queued or being transcribed is counted in the
// figure and left out here: it waits for nobody
```

`since` holds the workspace's changes of the last 24 hours, newest first, at most 8; with none, the 3 latest changes, and `recent` is then false. `views` are the pinned runs, newest first. `tasks` are the runs that need a person now, newest first.

## Sync

An instance can link a workspace to the same workspace on another Otake (a server): files then
flow both ways, live. The linking side does the work; the other side only answers the
`sync` routes below.

```ts
type Connection = { id: string; name: string; url: string };       // the token is never returned
type RemoteWorkspace = { id: string; name: string };
type RemoteStatus = {
  linked: boolean;
  connection: Connection | null;
  workspace: RemoteWorkspace | null;     // the workspace on the server
  state: "idle" | "syncing" | "offline" | "error";
  message: string;                       // what it is doing, or why it cannot
  last_sync: number | null;
  pending: number;                       // files still to send or fetch
  conflicts: string[];                   // conflict copies written since the link was made, newest first (max 20)
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/connections` | | `Connection[]` |
| `POST /api/connections` | `{"url": "https://otake.example", "email": "...", "password": "...", "name"?: string}`, or with `"token"` instead of the two | `Connection`; the server is contacted first. With an email and password this machine signs in there as that member and keeps the personal token it gets (the password is not stored). 400 when the URL does not answer as Otake, 401 when it refuses the password or the token (admin) |
| `PUT /api/connections/{id}` | `{"url": "https://new.example"}` | `Connection`. The server moved to another address: the new address is contacted first with the sign-in kept for the connection. Workspaces linked through it go on syncing from where they were. 401 when the server there refuses the sign-in; 409 when it does not have a workspace that an open workspace is linked to, which makes it another server (admin) |
| `DELETE /api/connections/{id}` | | 204; 409 while a workspace is linked through it (admin) |
| `GET /api/connections/{id}/workspaces` | | `RemoteWorkspace[]`: what the server has |
| `POST /api/connections/{id}/clone` | `{"workspace": remote id, "parent": abs}` | `WorkspaceInfo`; creates `<parent>/<name>` here, linked, and starts fetching. Desktop only |
| `ANY /api/connections/{id}/server/{path}` | as the server's route | what the server answered: its status and JSON (admin). Passes a call on to the connected server with the sign-in kept for it, so the native app can manage a server's members, mail and storage. Only these are passed on: `GET api/app`, `GET`/`PUT api/mail`, `POST api/mail/test`, `GET`/`PUT api/storage`, `POST api/storage/test`, `POST api/storage/cors` and the admin routes under `api/w/{workspace}/members` (see Members); anything else is 404 and the server is not asked. 503 `unavailable` when the server does not answer; 409 `conflict` when it no longer takes the sign-in |
| `GET /api/w/{id}/remote` | | `RemoteStatus` |
| `PUT /api/w/{id}/remote` | `{"connection": id, "workspace"?: remote id}` | `RemoteStatus`; without `workspace` a workspace of the same name is created on the server (admin) |
| `DELETE /api/w/{id}/remote` | | 204; unlinks, files stay on both sides (admin) |
| `POST /api/w/{id}/remote/sync` | | 202; syncs now |

How a pass decides, per file, from three hashes (here, there, and at the last sync):
changed on one side only: that change wins (a deletion is a change); changed on both sides to
the same content: nothing to do; changed on both sides differently: this side's version stays,
the server's is kept next to it as `Name (conflict <server> <date> <time>).ext`, and both go to
the server; deleted on one side and changed on the other: the change wins. Deletions go to the
other side's `.otake/trash/`. Hidden files and `.otake` do not sync. Empty folders do not sync.

While a workspace is linked, this side makes no text itself: it takes the server's
transcript, description or document text of a file (same content, same answer) with its
speakers, hands a request to process a file on to the server (`POST media/process` there) and
waits for the answer, shows a file the server makes no text of as `reference`, tells the
server when a speaker is named here, and asks the server to write minutes. Names given on the
server afterwards arrive when the file is processed again here.

Routes the other side answers:

| Route | Body / query | Answer |
|---|---|---|
| `GET /api/w/{id}/sync/manifest` | | `{"name": string, "files": [{"path", "size", "mtime", "hash"}]}`; `hash` is the SHA-256 of the content |
| `PUT /api/w/{id}/sync/file?path=&base=` | raw bytes | `{"hash", "mtime"}`; `base` is the hash the sender believes is there (`""`: no file). 409 `conflict` when it is something else |
| `PUT /api/w/{id}/sync/file?path=&base=&upload=<id>` | none | the same, with the content taken from an [upload session](#uploads) of the caller whose parts are all in place. The desktop app sends every file over 8 MiB this way, so no request is larger than a part and an interrupted upload resumes. Against a server without upload sessions, or for a file over 300 MB, it sends the file in one request as above |
| `DELETE /api/w/{id}/sync/file?path=&base=` | | 204; 409 `conflict` when the content is not `base` |
| `GET /api/w/{id}/sync/derived?hash=` | | the stored transcript or description of the file with that content: `{"status": "done" \| "failed" \| "pending" \| "none", "text": string \| null, "model": string \| null, "error": string \| null, "processed_at": number \| null, "template": string \| null, "speakers": [{"id", "seconds"}], "names": {"S1": "Budi"}, "suggestions": Suggestion[]}`; `none`: nothing is stored and this side is not going to produce it. `template` is `text` with `{{S1}}` in place of the speakers' names |

## Updates

Otake follows the releases of its GitHub repository. A server installs nothing unless an admin
asks, or turned on that it updates itself; the desktop app installs by itself when
`Update automatically` is on.

```ts
type Update = {
  current: string; latest: string | null; available: boolean;
  checked: number | null;        // when GitHub last answered
  notes_url: string | null;
  install: "self" | "image" | "manual";  // self: this program can replace itself; image: it runs in the
                                         // container image (pull the new one); manual: anything else
  state: "idle" | "checking" | "downloading" | "ready" | "failed";
  progress: number | null;       // 0 to 100 while downloading and the size is known
  message: string | null;        // why the last check or install failed
  auto: { enabled: boolean; hour: number; zone: string } | null;
                                 // on a server whose install is "self": whether it updates itself, at which
                                 // hour (0 to 23, the server's own time) and that time's offset from UTC
                                 // ("+07:00"). null in the desktop app and for other installs
};
```

| Route | Answer |
|---|---|
| `GET /api/update?refresh=<bool>` | `Update` (admin). GitHub is asked at most once an hour unless `refresh` is true |
| `POST /api/update` | 202 (admin): download the release's file, check it against the release's `SHA256SUMS`, replace this program. 409 when one is in progress or `install` is not `self` |
| `POST /api/update/restart` | 202 (admin): restart into the installed version. A server closes its workspaces and replaces its process with the new program and the same arguments |

| `PUT /api/update/auto` | `Update` (admin). Body `{"enabled": bool, "hour": 0..23}`, stored in `instance.toml` under `[update]` (`automatic`, `hour`). 409 when this is not a server that can replace itself |

`otake update` does the same from the command line (`--check` only reports).

A server with `auto.enabled` looks for a release once a day, during the chosen hour. A newer one
is installed and the server restarts into it as `POST /api/update/restart` does. While an upload
session is open the restart waits, for an hour at most. A look that fails (GitHub does not
answer, the checksum is wrong) is tried again every five minutes until the hour is over, then
the next day.

## Plugins

A plugin is a public GitHub repository whose releases carry `plugin.toml`, `plugin.wasm` and
`SHA256SUMS` ([Plugins](plugins.md)). It is installed once per Otake, by an admin, and then
switched on per workspace. What is installed lives beside `instance.toml`, in `plugins/`; what
a workspace keeps about a plugin lives in its `.otake/plugins/<id>/`.

```ts
type Approval = {                    // what installing a version means agreeing to
  runtime: "wasm" | "native";
  network: string[];                 // hosts it may reach: exact names, or "*.example.com"
  files: boolean;                    // the folders a workspace hands to it
  scopes: string[];                  // of the sign-in Otake runs for it
  model: boolean;                    // it asks the chat endpoint of a workspace, with that workspace's key
};
type Manifest = {
  id: string; name: string; version: string; description: string;
  repository: string;                // "owner/name"
  api: number; otake: string;        // the plugin protocol, and the Otake versions it runs on
  runtime: "wasm" | "native";
  permissions: { network: string[]; files: boolean; model: boolean };
  provides: { connector: boolean; tools: boolean; processors: string[]; views: boolean };
  auth: { oauth: null | { authorize: string; token: string; revoke: string | null; scopes: string[]; params: Record<string, string> } };
  settings: { key: string; label: string; secret: boolean; hint: string | null }[];
};
type Installed = {
  manifest: Manifest;
  record: {
    repository: string;
    current: string;                 // the version that runs
    previous: string | null;         // the one before, kept as the way back
    approved: Approval;
    listed: boolean;                 // from Otake's own marketplace: reviewed
    marketplace: string | null;      // the id of the marketplace it was installed from
    automatic: boolean;              // updates by itself
    installed: number; updated: number; checked: number | null;   // unix ms
    available: null | { version: string; asks_more: boolean; approval: Approval; notes: string | null };
    note: string | null;             // why a newer release is not offered, or why an update failed
    left: string | null;             // a version a person went back from
  };
  settings: { key: string; label: string; hint: string | null; secret: boolean; set: boolean; value: string | null }[];
};
type Offer = { manifest: Manifest; approval: Approval; listed: boolean; marketplace: string | null; notes: string | null };
type Listed = {                      // a plugin as a marketplace lists it
  id: string; name: string; repository: string;
  description: string;               // one line
  about: string;                     // a few paragraphs of plain text
  author: string; categories: string[];
  version: string | null;            // the newest release when the list was built
  otake: string | null;              // the Otake versions that release runs on
  icon: string | null;               // paths in the marketplace's repository:
  screenshots: string[];             //   read them through the picture route
  homepage: string | null;
};
type Marketplace = {
  id: string;                        // "official" for Otake's own
  name: string; description: string;
  repository: string;                // "owner/name"
  official: boolean;
  private: boolean;                  // read with a token; the token is never answered
  error: string | null;              // why its list could not be read now; `plugins` is then what was read before
  plugins: Listed[];
};
```

All of these need an admin:

| Route | Body | Answer |
|---|---|---|
| `GET /api/plugins?fresh=` | | `{"otake": string, "installed": Installed[], "marketplaces": Marketplace[], "listed": Listed[]}`. Otake's own marketplace comes first. A marketplace is read once an hour; `fresh=true` reads them all now. `listed` is what Otake's own lists, for apps from before there were marketplaces |
| `GET /api/plugins/offer?repository=&marketplace=` | | `Offer`: the newest release of `owner/name` that runs on this Otake, read and checked but not installed. `marketplace` is the id of the one it was chosen from; without it the first marketplace that lists the repository is used. 404 when the repository cannot be read, 400 `invalid` with the reason when no release can be installed |
| `POST /api/plugins` | `{"repository": string, "approval": Approval, "marketplace"?: string}` | 201 `Installed`. `approval` and `marketplace` are what the offer showed: 409 when the release asks for anything else, or when the plugin is installed already |
| `POST /api/marketplaces` | `{"repository": string, "token"?: string}` | 201 `Marketplace`. The list is read first, with the token given: 404 when it cannot be read (a private one without a token), 400 when GitHub does not accept the token or the list is not one, 409 when it is a marketplace of this Otake already. The token is stored in `instance.toml` and never answered |
| `PUT /api/marketplaces/{id}` | `{"token": string \| null}` | `Marketplace`, read with the new token. The token that worked stays when the new one does not |
| `DELETE /api/marketplaces/{id}` | | 204. What was installed from it stays installed. 400 for Otake's own |
| `GET /api/marketplaces/{id}/picture?path=` | | The bytes of an icon or a screenshot the marketplace lists, as `image/png`, `image/jpeg` or `image/webp`. 404 for a path its list does not name, 400 when the bytes are no such picture |
| `PUT /api/plugins/{id}` | `{"automatic"?: bool, "settings"?: {key: string \| null}}` | `Installed`. A setting given as null or `""` is cleared; one that is not named stays. A secret is written and never answered: `set` says whether there is one |
| `POST /api/plugins/{id}/check` | | `Installed`, after looking for a newer release |
| `POST /api/plugins/{id}/update` | `{"approval"?: Approval}` | `Installed`. Installs `record.available`. 409 when it asks for more than was approved and `approval` is not exactly what it asks. A release that fails its checks leaves the running version alone and its reason in `record.note` |
| `POST /api/plugins/{id}/back` | | `Installed`, running `record.previous` again. The version left is not installed again by itself |
| `DELETE /api/plugins/{id}` | | 204. Every version and its settings are removed; what workspaces kept about it stays in their `.otake` folders |

A release is installed only when `SHA256SUMS` vouches for its files, its manifest is sound, names
this repository and its own tag, fits this Otake, and its module loads in the sandbox and
describes itself. Plugins with `automatic` look for a release once a day and install it; one that
asks for more waits for `update` with an `approval`.

In a workspace:

```ts
type WorkspacePlugin = {
  id: string; name: string; description: string; version: string;
  provides: Manifest["provides"]; permissions: Manifest["permissions"];
  enabled: boolean;
  folders: string[];                 // folders of the workspace handed to it; "" is all of it
  links: Link[];
  tools: { name: string; description: string; schema: object; changes: boolean }[];
  views: { id: string; title: string; place: "settings" | "status" | "home" | "file" | "page" }[];
  problem: string | null;            // why it does not run, when it is switched on and does not
  auth: null | {
    ready: boolean;                  // the admin filled in the OAuth client id and secret
    redirect_uri: string;            // what that OAuth client has to allow
    account: null | { name: string; since: number };
  };
};
type Link = {
  id: string;
  folder: string;                    // of the workspace; "" is all of it
  remote: { id: string; name: string };   // the folder of the plugin's store
  state: "idle" | "syncing" | "failed" | "elsewhere";   // elsewhere: the server this workspace is linked to runs it
  pending: number; message: string | null; last_sync: number | null;
};
type View = {
  title: string;
  blocks: Block[];                   // as in an agent's answer
  fields: { key: string; label: string; kind: "text" | "secret" | "select" | "toggle" | "folder"; value: string | boolean; options: { value: string; label: string }[]; hint: string | null }[];
  actions: { id: string; label: string; confirm: string | null; primary: boolean }[];
  refresh?: number;                  // read the view again after this many seconds (2 to 60) while it is on screen
};
```

| Route | Body | Answer |
|---|---|---|
| `GET /api/w/{id}/plugins` | | `{"plugins": WorkspacePlugin[]}`. `tools` and `views` are what the running plugin says it has; a plugin that is switched off has none |
| `PUT /api/w/{id}/plugins/{plugin}` | `{"enabled"?: bool, "folders"?: string[]}` | `WorkspacePlugin` (admin) |
| `POST /api/w/{id}/plugins/{plugin}/signin` | | `{"url": string, "redirect_uri": string}` (admin). Open `url` in a browser; the provider sends it back to `GET /api/plugins/oauth/callback`, which finishes the sign-in and shows a page saying so. 409 while the OAuth client is not filled in |
| `DELETE /api/w/{id}/plugins/{plugin}/signin` | | 204 (admin). The sign-in is taken back at the provider and forgotten; files stay |
| `GET /api/w/{id}/plugins/{plugin}/browse?parent=` | | `{"folders": Folder[]}` (admin): the folders of the plugin's store below `parent`, or at its top. `Folder` is `{"id": string, "name": string, "container"?: true}`; a `container` is a place to open and choose from ("Shared with me"), which cannot be linked itself |
| `GET /api/w/{id}/plugins/{plugin}/find?address=` | | `Folder` (admin): the folder at an address a person pasted, a link copied from the store's own app or the store's id of the folder. 404 when the store has no such folder for the account, 400 when the address names something else or the plugin does not find folders by address |
| `POST /api/w/{id}/plugins/{plugin}/links` | `{"folder": string, "remote": Folder}` | 201 `Link` without its state (admin). The folder is made when it is not there. 409 when the folder, one around it or one inside it is linked already; 400 for a `container` |
| `DELETE /api/w/{id}/plugins/{plugin}/links/{link}` | | 204 (admin). The files stay on both sides |
| `POST /api/w/{id}/plugins/{plugin}/sync` | | 202; a pass of every link of the plugin now |
| `GET /api/w/{id}/plugins/{plugin}/views/{view}?path=` | | `View`. `path` is the file a `file` view is about |
| `POST /api/w/{id}/plugins/{plugin}/views/{view}/actions/{action}` | `{"values"?: {key: string \| boolean}, "path"?: string}` | `{"message": string \| null, "view": View \| null}`. A view whose place is `settings` needs an admin |

The OAuth client is the installation's own: its id and secret are the plugin's settings
`client_id` and `client_secret`, and `redirect_uri` is what that client has to allow. Tokens are
kept in the workspace's `.otake` folder, readable by its owner only, and are never answered. In a
workspace that several people share, the account that is signed in serves all of them.

A link is kept in step by passes, as `Storage` describes them, with two differences: a file
changed on both sides keeps both versions, the store's as
`Name (conflict <plugin> <when>).ext` beside it, and a file the store only exports is fetched
and never sent back. A pass runs a few seconds after a change in the workspace, when asked, and
every 5 minutes. A `plugins` event is sent when the state of a link changes, and when someone
signs in or out. A workspace that is linked to an Otake server leaves its links to that server.

The agent is given the tools of the plugins switched on in its workspace, named
`<plugin id>_<tool>`. One with `changes` joins the plan, with the plugin's name as its `verb`,
and runs when the plan is applied. Files with an extension a plugin names in
`provides.processors` are handed to it once per content; their text shows in `meta.media`
like the text of a PDF and is indexed.

## MCP

`POST /mcp` speaks the Model Context Protocol (Streamable HTTP, JSON answers) with the same
tokens as the API. `otake mcp` is the same server over stdio: without options it uses the
Otake running on this machine (starting one when none runs); with `--url` and `--token` it
bridges to a server.

`GET /api/mcp` answers what a settings page needs to show:
`{"http_url": string, "oauth": bool, "stdio": {"command": string, "args": string[]}, "tools": [{"name", "description"}]}`.
`oauth` is true on a server: a client that signs in with [OAuth](#oauth) needs only `http_url`.

What a caller may use follows its token: a `readonly` token is offered the tools that only
read, and the two settings tools need `admin`. `tools/list` shows only what the caller may
call; calling another tool answers a tool error that says why. `otake mcp` on the machine
itself has full access. A member's token, or an app a member connected, works in that
member's workspaces only, with the member's role in each; `create_workspace` is not theirs.

Tools (every tool but `list_workspaces` and `create_workspace` takes `workspace`: an id or a
name; it may be left out while exactly one workspace is registered):

| Tool | Arguments | Does |
|---|---|---|
| `list_workspaces` | | names, ids, and whether each is open |
| `search` | `query`, `mode`?, `limit`? | hits with path, title, snippet |
| `read` | `path`, `from`?, `max`? | a note's Markdown, or the transcript/description/text of an attachment, plus tags, links and backlinks. A text longer than `max` characters (60,000 unless given) comes in parts: the answer says which characters it holds and the `from` that continues it |
| `list` | `folder`? | entries below a folder |
| `history` | `path`, `limit`? | who changed a file and when, newest first |
| `write_note` | `path`, `content`, `overwrite`? | creates a note; replaces one only with `overwrite` |
| `append_note` | `path`, `content` | appends to a note, creating it when missing |
| `edit_note` | `path`, `edits`: `[{old_text, new_text, replace_all?}]` | replaces parts of a note. Each `old_text` must match exactly and once (or pass `replace_all`); the edits apply in order, and one that does not match changes nothing. A note changed by someone else in between is refused |
| `move` | `from`, `to` | renames or moves, links are rewritten |
| `delete` | `path` | moves to the workspace trash |
| `upload_file` | `path`, `content_base64` or `source_path` | puts a file into the workspace; a taken name gets a number. `content_base64` holds a file of up to 10 MB. `source_path` is a file on the machine that runs `otake mcp`, of any size: with `--url` it goes through an upload session (straight to the bucket with S3 storage, else in 8 MiB parts). Over `POST /mcp` directly `source_path` is refused |
| `request_upload` | `path`, `size` | starts a session for a file of up to 300 MB and answers how to send its bytes: a curl command for the address it gives, which is a credential for that one file, and the `upload_id`. Needs write access |
| `finish_upload` | `upload_id` | stores a file whose bytes were sent for `request_upload`; answers its path. Needs write access |
| `process_media` | `path` | queues one image, audio or video file for the models now, whatever the media mode; `read` it later for the result |
| `reindex` | `full`? | sends what failed or changed to the knowledge engine again, or everything with `full` |
| `tags` | `tag`? | all tags with counts, or the notes of one tag |
| `rules` | | the documentation rules of the workspace (the file `rules.file` of its settings names), or that it has none |
| `similar` | `path`, `limit`? | notes close in meaning |
| `daily_note` | | today's daily note, created when missing |
| `create_minutes` | `path` | meeting minutes of a recording; answers when the note exists |
| `gather_minutes` | `path`, `part`, `folder`?, `overwrite`? | one kind of row from every minutes under `folder` (the whole workspace without it), in one table in the note at `path`, oldest meeting first, each row beside the minutes it comes from. `part` is `decisions`, `action_items`, `risks` or `requirements`. The rows are copied as they stand; the answer says how many, from how many minutes, and which minutes have no such table. Refused when there is nothing to gather |
| `export_note` | `path`, `format` (`docx`, `pdf`, `xlsx`), `destination`?, `overwrite`? | writes a note as a Word or PDF file, or its tables as a workbook, beside the note or at `destination`; answers the path written |
| `create_document` | `path`, `format` (`docx`, `pdf`), `markdown`, `overwrite`? | writes a document from Markdown given in the call |
| `create_spreadsheet` | `path`, `sheets` (see `Sheet` above), `overwrite`? | writes an Excel workbook; formulas are calculated when it is opened |
| `create_workspace` | `name`, `parent`? | creates and opens a workspace. A server puts it in its root; the desktop app needs `parent` |
| `get_settings` | | the workspace's settings as `GET /api/w/{id}/settings` shows them, secrets left out (admin) |
| `update_settings` | `settings` | changes only what `settings` names, e.g. `{"media": {"audio": "advanced"}}`; answers the settings after the change (admin) |
| `<plugin>_<tool>` | the tool's own arguments | a tool of a plugin that is switched on in an open workspace, listed like any other tool under the plugin's id and its own name (`google_drive_search`). What it reaches is outside the workspace (`openWorldHint`). One that changes something needs a connection that may write and is not listed for one that only reads |
| `<plugin>_sync` | | made by Otake for a plugin that syncs folders (`google_drive_sync`): syncs the folders linked through it now and answers how each stands. Needs a connection that may write |
