<p align="center"><img src="assets/brand/otake-icon-128.png" width="96" alt="Otake"></p>

# Otake

A knowledge base in Rust: plain Markdown files underneath, a calm app on top, as a native
desktop app and as a server with the same app in the browser and on a phone. Your workspace is
a folder of Markdown notes and attachments; Otake gives it an editor, links, a graph, search
and an agent of its own, and hands the "understanding" (indexing, search by meaning, similar
notes, what the agent remembers) to a pluggable knowledge engine. The default engine is
[uteke](https://github.com/codecoradev/uteke).

- **Home**: a workspace opens on its day: how many action items are open, what waits for you
  (spellings to check, recordings not transcribed), what changed since yesterday, and the views
  you pinned.
- **An agent per workspace**: one prompt at the foot of every screen, and a page of its own. Ask about the workspace, or
  hand it a job: build a view of the action items, tidy the folders, transcribe the new
  recordings. It answers with figures, bars and tables drawn in the app, names the files it
  read, and changes files only through a plan you tick and apply; what it removes goes to the
  trash. A change opens to its full text first: the note it writes, the code it sends to a
  plugin. What it learns about a workspace it keeps in that workspace's knowledge engine.
- **Written to be understood**: minutes, reports and the notes the agent writes follow one set
  of rules for plain writing. They are written for a reader who was not there, in that
  reader's words and not a system's field names, one idea to a sentence, without the worn
  words and bold labels that mark a text as machine-made. Ask the agent to make a document
  easier to read and it rewrites it by the same rules without changing what it says.
- **Automation**: the agent has a browser of its own and a vault. It signs in to the sites you
  name with passwords it never sees, reads what is there, fills in forms and takes pictures
  of pages. A schedule runs a request by itself, every Monday at eight or once next Friday,
  and does without asking only what you ticked for it. Tasks shows everything the agent did,
  does and is going to do as a board or a list, and home says what waits for you.
- **Notes**: Markdown, `[[wikilinks]]`, embeds, backlinks, tags, outline, graph, daily notes,
  quick switcher, command palette, Mermaid diagrams.
- **Several workspaces at once**: each folder is a workspace with its own engine; switch
  between them without closing any.
- **Every file is indexed**: notes, the text of PDF, Word, PowerPoint and Excel files, of CSV
  and text files, and images, audio and video
  either by reference (name and the notes that embed them) or, per kind, through a multimodal
  model (OpenAI-compatible API) whose description or transcript becomes searchable.
- **Meetings**: recordings are transcribed on your own machine (whisper.cpp, Silero VAD), noise
  is left out, the speakers are named from the recorded call's own screen or told apart by
  voice (sherpa-onnx), misheard names and terms are corrected or left for you to review and
  replace in one go, and one click writes structured minutes with decisions, action items,
  requirements, process diagrams and, for a video, pictures of the screens that were discussed, in the
  language of the meeting.
- **Documents**: a note becomes a Word or PDF file with its diagrams drawn, its tables an
  Excel workbook with working formulas; agents write documents and workbooks too.
- **Server and sync**: `otake serve` is the same app headless, behind access tokens; a desktop
  workspace links to a server workspace and files flow both ways, live.
- **Teams**: on a server, people are invited by mail into single workspaces as editors or
  viewers, get summaries of changes by mail, and every version of a note is kept with who
  wrote it.
- **Updates**: the desktop app updates itself from the releases; `otake update` does it for a
  server.
- **Plugins**: anyone can extend Otake. A plugin keeps a folder in step with a store outside,
  gives the agent tools, reads a kind of file, or shows a view, and runs in a sandbox that
  reaches only what you agreed to. The official one syncs a
  [Google Drive](https://github.com/igun997/google-drive-otake) folder both ways.
- **Agents**: an [MCP](docs/api.md#mcp) server over HTTP and stdio, and the same
  [HTTP API](docs/api.md) the UI uses. Agents read, write, edit, upload files, start
  processing and change settings; apps sign in with OAuth, and a token can be read only.

![Otake: a note in reading view with outline, links, backlinks and similar notes](docs/screenshots/03-reading-view.png)

## Install

Linux on x86_64, and the desktop app on a Mac with Apple silicon. The two script installs need no root. Docker needs a running Docker daemon. Pick one.

**Desktop app**, a window of its own:

```bash
curl -fsSL https://raw.githubusercontent.com/igun997/otake/main/install.sh | sh
```

The script downloads the AppImage of the latest release, checks it against the release's
`SHA256SUMS`, and installs it as `~/.local/bin/otake`, with a menu entry. Start it with `otake`.
The app stops when its window is closed. `OTAKE_BIN_DIR` picks another folder, and
`OTAKE_VERSION=v0.14.0` another release.

**Server and command line**, the same app headless and in the browser:

```bash
curl -fsSL https://raw.githubusercontent.com/igun997/otake/main/install.sh | sh -s -- --server
```

This installs the `otake` program from the release tarball. Set it up as described under
[Server](#server).

**Docker**, the server on `linux/amd64`, with ffmpeg inside:

```bash
docker run -d --name otake -p 7878:7878 \
  -e OTAKE_TOKEN='a-long-random-admin-token' \
  -v otake-config:/config -v otake-data:/data -v otake-workspaces:/workspaces \
  ghcr.io/igun997/otake:latest
```

`OTAKE_TOKEN` is the admin token: anyone who has it is an admin, so make it long and random.
`otake server init` asks for at least 16 characters with no spaces, a good rule here too.

The volumes keep the settings and tokens (`/config`), the knowledge engine (`/data`) and the
workspaces (`/workspaces`). The same as a Compose file:

```yaml
services:
  otake:
    image: ghcr.io/igun997/otake:latest
    restart: unless-stopped
    ports:
      - "7878:7878"
    environment:
      OTAKE_TOKEN: ${OTAKE_TOKEN:?set OTAKE_TOKEN in .env or the shell}
    volumes:
      - otake-config:/config
      - otake-data:/data
      - otake-workspaces:/workspaces

volumes:
  otake-config:
  otake-data:
  otake-workspaces:
```

**Build from source**: see [Build](#build).

The release binaries are built on Ubuntu 22.04, so they need glibc 2.35 or newer. The desktop app needs an X11 or XWayland display and Vulkan (any current graphics driver; Mesa's software Vulkan works where there is no graphics card). Media needs ffmpeg and ffprobe on `PATH` (Debian and Ubuntu: `sudo apt install ffmpeg`). The Docker image includes both.

**macOS** (Apple silicon), the desktop app: download `Otake-<version>-arm64.dmg` from the
[latest release](https://github.com/igun997/otake/releases/latest), open it and drag Otake to
Applications. The app is signed ad hoc, not with an Apple Developer ID, so macOS holds back a
copy that came through a browser. Open it once, then allow it in System Settings, Privacy &
Security, Open Anyway; or clear the mark yourself:

```bash
xattr -dr com.apple.quarantine /Applications/Otake.app
```

Media needs ffmpeg and ffprobe (`brew install ffmpeg`); the app looks in Homebrew's folders.
The command line is inside the app: `/Applications/Otake.app/Contents/MacOS/otake serve`. Every
push to main is also built as a disk image, an artifact of that commit's *macOS app* run under
[Actions](https://github.com/igun997/otake/actions/workflows/macos.yml), kept for 14 days.

## Update

Otake asks GitHub for the latest release and says when a newer one is out. How the new version gets onto a machine depends on how Otake was installed.

- **Desktop app** (the AppImage, or `otake-desktop` from the tarball): it installs a newer release by itself. A notice says when it is ready, and its Restart button starts the new version. Settings, About shows the state, with Check for updates and Install update.
- **macOS app**: it does not replace itself. Settings, About says when a newer release is out; open that release's disk image and drag Otake to Applications again.
- **Server and command line** (the `otake` program from the tarball, or `otake` from the AppImage): run `otake update`. It downloads the release, checks it and replaces the program. `otake update --check` only reports and exits 0 when the check worked. `otake update` exits 1 when an update is needed and this copy cannot install it. A running server keeps the old version until it restarts: `POST /api/update/restart` with an admin token restarts it into the new program, or restart the process yourself.
- **A server that updates itself**: off unless the admin turns it on. In the server's web page, Settings, About, switch on Update automatically and choose the hour (03:00 at first, in the server's own time). Once a day at that hour the server looks for a new release, installs it and restarts into it; people at work are cut off for a few seconds, and the restart waits up to an hour for files that are still being uploaded. The same in `instance.toml`: `[update]` with `automatic = true` and `hour = 3`. It needs the server to be the `otake` program in a folder it may write to, and something that keeps the same program running (it restarts in place, so systemd sees one process).
- **Container image**: the image does not update itself. Pull the new one and start a container from it: `docker pull ghcr.io/igun997/otake:latest`.
- **Automatic checks off**: switch off Update automatically in Settings, About. Otake then asks GitHub only when you press Check for updates or run `otake update`.

While automatic updates are on, the desktop app asks GitHub for the latest release once a day. Otake asks GitHub at most once an hour, unless you ask it to check again.

Authenticity rests on HTTPS to GitHub and on the release's SHA256SUMS; there is no signing key.

## First steps

Desktop app: start `otake` (on a Mac, open Otake from Applications). The first start asks for a folder: create a workspace in a new folder, or open a folder that already holds Markdown files. The first run of a workspace lists what is missing. Install the knowledge engine there, or with `otake uteke install`. Starting Otake does not download it on its own.

Server or Docker:

1. Open `http://localhost:7878` (or the address you set) and sign in with the admin token.
2. Create a workspace. It becomes a folder under the workspace root (`/workspaces` in the image).
3. The knowledge engine: the Docker image fetches it into `/data` on its first start. Elsewhere install it once with `otake uteke install` and restart the server, so that its workspaces start with the engine.
4. Give each device and each agent its own token rather than sharing the admin token: Settings, Tokens. A token is admin, device (reads and writes) or read only. The secret is shown once.
5. To connect an AI app, see [Agents (MCP)](#agents-mcp).

## Run

The tarball has two programs. `otake-desktop` is the native app. `otake` is the command line and the server; with no command it opens the same app in a browser window. The AppImage is the native app alone, and `install.sh` installs it as `otake`, so there `otake` with no command opens the native app. The examples use the tarball names.

```bash
otake-desktop                           # the native app, with the workspaces last open
otake-desktop --workspace ~/Notes       # the native app, with this folder registered and open
otake                                   # the same app in a browser window of its own
otake --browser                         # in a tab of the default browser instead
otake doctor                            # what this machine has of what Otake needs
```

`otake-desktop` hosts Otake in its own process and shows it in a native window: no browser is
involved. It takes every command and option of `otake`, so one file serves both uses.

`otake` without a command opens the app in the app mode of an installed Chrome, Chromium,
Brave, Edge or Vivaldi (`OTAKE_BROWSER` picks another one), with a browser profile of its own
in Otake's data directory. Without such a browser, or with `--browser`, the UI opens in the
default browser and the server runs until it is stopped (Ctrl+C). One Otake runs per user: a
second start, of either program, joins the first.

The first run of a workspace shows what is installed and what is missing (the knowledge
engine, ffmpeg, whisper.cpp and its model, speaker recognition), installs what it can at a
click, and asks which engine to use and how media is indexed. With managed uteke, Otake starts
its own `uteke-serve` per workspace. The first start of uteke downloads its embedding model
(about 200 MB, once). The native app plays recordings and videos through ffmpeg.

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

`--token` or `OTAKE_TOKEN` gives an admin token for one run without storing it; `otake serve` accepts it next to the stored tokens. The Docker image is set up this way.

The server's page also works on a phone. There the file list and the details panel are drawers
opened from the top bar (swipe them away, or tap beside them), dialogs fill the screen, and
everything is sized for a finger. What a desktop does by dragging or with a shortcut has a
touch way: Move to in a file's menu, Find in note in the menu of the note on screen, pinch to
zoom the graph.

To work on a server's workspace from the desktop: Settings, Servers, add the server and sign
in with the email and password of your account there (admins: with an access token), then link
a workspace to it or clone one from it. Both sides keep working
offline; a file changed on both sides is kept twice, the server's version as
`Name (conflict <server> <date> <time>).md`. While linked, the app only syncs files:
recordings are transcribed, documents are read and minutes are written by the server, also
when you ask for a transcript in the app. When the server moves to another address, change the
address of the server under Settings, Servers (the pencil): the linked workspaces go on
syncing from where they were, with no conflict copies.

### Team: members, mail, history

A server can be shared. The app on your own machine needs none of this for itself. The admin
manages the server in its web page, or from the native app: once the app is connected to the
server with its admin token (Settings, Servers), Settings shows Members, Email and Storage of
that server under "Server".

- **Mail**: after the first sign-in the admin opens Settings, Email and gives the SMTP server
  (host, port, STARTTLS, TLS or none, user, password, From address) and the public address of
  the server, which links in mails start with. Send test mail checks it.
- **Members**: Settings, Members invites people by email into the workspace on screen, as
  editor (reads and changes) or viewer (reads). The mail carries a link, good for 7 days, where
  they choose a name and a password. Without a mail server the link is shown to pass on by hand.
  A member sees only the workspaces they were invited to. Someone removed from their last
  workspace loses the account.
- **Signing in**: members use email and password; the admin uses the token. Forgot password
  mails a reset link. A member makes personal tokens (Settings, Access tokens) for agents and
  for the desktop app, which also signs in with email and password by itself.
- **Summaries by mail**: a member gets one mail about what others changed in a workspace once
  the changes are 10 minutes old, never about their own. Settings, Account turns it off per
  workspace.
- **History**: every change of a file is kept with who made it and when: a member, a token by
  its name, or "outside Otake" for a file changed on disk. The details panel lists the
  history of the file on screen; an earlier version of a note can be opened, compared with the
  current one and restored. Up to 100 versions are kept per file. Agents read it with the
  `history` tool.

### Storage and uploads

A server keeps its workspace files in its folders, or also in an S3-compatible bucket:
Cloudflare R2, MinIO, AWS S3. The admin chooses in Settings, Storage. For R2 the defaults fit:
the endpoint is `https://<account id>.r2.cloudflarestorage.com`, the region `auto`, with
path-style addresses; Test connection writes, reads and deletes one small object.

- The folder on the server stays the working copy, so the knowledge engine and the media tools
  read the same files; the bucket holds the same files under `<prefix>/<workspace id>/`. A
  change in the workspace goes to the bucket, an object that appears or changes in the bucket
  comes into the workspace, a deletion on one side follows on the other (a file deleted in the
  bucket lands in the workspace trash), and when both changed the newer one wins.
- One file may be up to 300 MB. Uploads do not go in one request: with a bucket the browser
  and agents send the file straight to it through a temporary address that takes exactly that
  file; without one the file goes to the server in 8 MB parts and resumes where it stopped. So
  large files also pass proxies that refuse large requests.
- For uploads from the browser the bucket must allow them (CORS): Settings, Storage shows the
  rule and can set it on the bucket. A key that only reads and writes objects (an R2 token
  with "Object Read & Write") may not change the bucket's settings: paste the rule into the
  bucket's CORS settings in that case. Until the rule is there the browser falls back to
  sending parts through the server.
- A linked desktop app sends files over 8 MB to its server in parts too.
- Agents: `request_upload` gives the temporary address and the `curl` command for it,
  `finish_upload` brings the file into the workspace. See
  [Storage and Uploads](docs/api.md#storage) for the routes and the sync rules.

### Speech to text and minutes

```bash
otake whisper install --model large-v3-turbo   # build whisper.cpp, fetch the model and Silero VAD
otake speakers install                         # sherpa-onnx and its models (about 460 MB to fetch)
otake office install                           # LibreOffice, to show Word and PowerPoint files as their pages
otake browser install                          # Obscura, the browser the agent drives (about 70 MB to fetch)
```

Speech to text is local (whisper.cpp), a remote OpenAI-compatible `/audio/transcriptions`
endpoint of its own, or the multimodal chat model. Local speech to text computes on the GPU
where whisper.cpp can be built for it: Metal on Apple silicon, CUDA on a machine with an
NVIDIA card and the CUDA toolkit (`nvcc`). Requirements says which it is. Without a GPU it is
slow: budget one to two times the length of the recording for `large-v3-turbo` on a server
CPU, and less for `small`. `large-v3` spells names and terms best and takes about twice as
long as `large-v3-turbo`. `OTAKE_WHISPER_THREADS` overrides the number of threads.

Before whisper listens, a recording is cut to the band of speech (100 Hz to 7.5 kHz), and
what whisper was not sure of afterwards (words made up from murmur, a cough, a door) is left
out; a line under the transcript says how much. With a chat model, names and terms that
speech recognition spelled by ear are put right, and sentences it made up from talk far from
the microphone are taken out: the model only names them, Otake changes the transcript word for
word, and lines under the transcript list every correction and count what was taken out.

A model can also take a company's own abbreviation for a misspelling, so a correction is
made only when a second reading of the passages it would change is sure. What it is not sure
of is listed in the file's side panel: you accept a spelling, change it or dismiss it, or
replace any word of your own through the whole transcript. What you accept can be remembered
as terms of the workspace (Settings, Speech to text): whisper is told the terms before it
listens, and the ways they were misheard are corrected in every later transcript.

A video of a call (Google Meet and the like) shows the name of whoever speaks. With a chat
model that reads pictures, Otake reads those names off the key frames and the speakers come
out named; a name is an account, so a meeting room's account may be several people. The
name on screen changes a few seconds after the voice does, so where the speaker changes a
sentence goes to whoever that voice belongs to, when the voice tool is installed. A video
that names nobody, and audio, fall back to telling the speakers apart by voice: they are
numbered (`Speaker 1`, …) until you name them in the file's side panel. Either way the
transcript, search and later minutes use the names. A voice is recognized within one
recording, not across recordings.

Minutes of a video also get pictures: Otake notes what was shared on screen and when, the
writer of the minutes picks the screens a topic was about, and their frames are saved next
to the attachments (`attachments/<name of the minutes>/`) and shown in the minutes.

### Agents (MCP)

```bash
otake mcp                                        # stdio, the Otake on this machine
otake mcp --url https://otake.example --token …  # stdio, bridged to a server
```

or point an MCP client at `<address>/mcp`. A client that signs in with OAuth (Claude, ChatGPT,
Cursor and others) needs only that address when Otake runs as a server: it opens a page of your
Otake that asks which access to give, read only, read and write, or full. Any other client
sends `Authorization: Bearer <token>`. Settings, Connect shows the exact configuration.

| An agent can | With |
|---|---|
| find and read | `list_workspaces`, `list`, `search`, `read`, `history`, `tags`, `similar`, `rules` (how this workspace keeps its documents) |
| write | `write_note`, `append_note`, `edit_note` (change part of a note), `daily_note`, `move`, `delete` (to the trash) |
| send files and have them processed | `upload_file` (small files), `request_upload` and `finish_upload` (up to 300 MB, straight to the bucket when there is one), `process_media` (transcribe or describe now), `create_minutes`, `reindex` |
| make documents | `export_note`, `create_document`, `create_spreadsheet`, `gather_minutes` (every decision, action item, risk or requirement of many minutes in one table) |
| manage | `create_workspace`, `get_settings`, `update_settings` (admin access) |
| use what plugins offer | every tool of a plugin under its own name, such as `google_drive_search`, and `google_drive_sync` to sync the linked folders now |

A read-only token (`otake server token add <name> --role readonly`, or Settings, Tokens) sees
and can call only the tools that read. To send a recording from your machine to a server, run
`otake mcp --url … --token …` there and give `upload_file` the file's path: it goes up in parts,
or straight to the bucket, up to 300 MB.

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

Files you bring are shown as they are. A PDF opens as its pages, drawn by Otake in the web app
and the native app alike, with zoom and text you can select. A Word or PowerPoint file opens as
its pages too: LibreOffice draws them once per file on the server, and the Text button shows
the text Otake read from it. Where LibreOffice is not installed, Otake installs its own copy
the first time such a file is opened (about 300 MB to fetch), or with `otake office install`;
until then the file shows as its text. An Excel workbook, a CSV file and a text file open as
their tables and text.

### The agent

Every workspace has an agent. Its prompt is docked at the foot of each screen (Ctrl+J); what you
send opens the conversation over the page, and the same conversation is a page of its own
(Agent in the sidebar, the middle button of a phone's bar). While it works, a ring of colour
circles the prompt, and with the conversation closed a line above it says what it is doing. It needs a
chat model that can call tools (Settings, Chat model, or the `OTAKE_LLM_*` variables below).

- It reads with the same tools the MCP server gives other agents (`search`, `read`, `list`,
  `tags`, `similar`, `history`), as the person who asked, so it sees what that person may see.
- An answer is a view: text, figures, bars, a table and the files it rests on. Pin one and it
  stays on home.
- A change is a plan: each move, removal, note or transcription is a line you can untick.
  Nothing happens before Apply, each line then reports done or why it failed, and what was
  removed is in the workspace's trash.
- It can be asked about one folder: a folder's page has "Ask about this folder".
- It remembers per workspace. With uteke the facts are uteke memories, linked in uteke's own
  memory graph; the built-in engine keeps them in a file of the workspace. The brain button of
  the agent's page lists them and forgets one at a click, and the graph view draws them beside
  the notes they came from.

The loop is [rig](https://rig.rs), an open source Rust SDK, speaking Chat Completions to the
model you configured. The routes are in [docs/api.md](docs/api.md#agent).

#### The browser and the vault

Switch the browser on per workspace (Settings, Agent) and name the sites the agent may open.
The browser is Obscura, a small browser without a window that Otake downloads once (Settings,
Browser), or a Chrome you have installed. Each request gets a fresh one and starts signed
out. You see what it did as steps and as pictures of the pages.

- It reaches the internet only. Addresses of your own network (an intranet, `localhost`)
  stay closed unless the admin opens them under Settings, Browser.
- Passwords and keys go in the vault (Settings, Vault). You write one in and name the sites
  it is for; from then on nobody reads it back. Otake types it into the page itself, only on
  those sites, and the chat model sees "(filled)".
- A secret asks first by default: the request stops with "May the agent sign in to
  app.example.com with Sales portal?" and an admin allows it or not. Mark one "use it without
  asking" for sign-ins the agent needs often.
- Ask for a picture ("take a picture of the dashboard and keep it in Reports") and it is
  taken of the whole page and saved as a file through the plan.

What it does not do: download files from a site, read frames of another site inside a page,
or pass a code sent to a phone or a puzzle that proves you are a person. It says so and stops.

#### Schedules and tasks

Schedules (in the sidebar) are requests the agent runs by itself: once, every day, on days of
the week, on a day of the month, or every few hours. Make one with the form, or ask in plain
words: "Every Monday at 8, read the sales dashboard and write the report." The page shows
them as a calendar of the month, with what runs and what ran on each day, and as a list.

Nobody is there when a schedule runs, so each one carries what it may do without asking:
change files, use the browser, sign in with named secrets, let named plugins make their
changes. Anything else it proposes waits for you. Nobody can tick more than they may do
themselves, and that holds for a schedule the agent makes too: it gets at most what the person
who asked could give it.

Tasks (in the sidebar) is every request and every coming time with where it stands: needs
action, running, scheduled, done, failed, as a board or as one list. What needs action (a
question to answer, changes to review, a schedule that failed) can be dealt with right there,
and is on home too.

### Plugins

```bash
otake plugin search                  # or Settings, Plugin marketplace
otake plugin install google-drive
otake plugin list
```

Plugins are chosen from a marketplace: the
[Otake marketplace](https://github.com/igun997/otake-marketplace) lists the reviewed ones with
their icons and screenshots, and anyone can list a plugin there with a pull request. A company
adds a marketplace of its own, also a private one whose plugins live in private repositories,
with a GitHub token that the server keeps.

A plugin is a repository on GitHub whose releases Otake installs and keeps up to date.
Before installing, Otake shows what the plugin is allowed to do: the addresses it may reach,
whether it gets folders of a workspace, and the sign-in it needs. An update that asks for more
waits for a yes, and the version before stays on disk as the way back.

- It is installed once per Otake by an admin, then switched on per workspace (Settings,
  Plugins), where it is signed in and its folders are linked.
- It runs as a WebAssembly module in a sandbox: no files, no network and no clock of its own.
  Otake makes its requests, to the hosts its manifest lists and nowhere else, runs its
  sign-in and keeps the tokens.
- A linked folder syncs both ways like a workspace linked to a server: a file changed on both
  sides keeps both versions, and what is deleted goes to the trash.
- The agent gets the plugin's tools. One that changes something outside (sharing a file)
  joins the plan and runs when you apply it.

Writing one takes a small Rust crate and the SDK in this repository; `otake plugin test` runs
it in the sandbox against recorded answers, and one GitHub Action tests it against the Otake
versions it names and publishes its release. The guide is [docs/plugins.md](docs/plugins.md).

### Models

`OTAKE_LLM_BASE_URL`, `OTAKE_LLM_API_KEY`, `OTAKE_LLM_MODEL` (and `OTAKE_STT_*` for a remote
speech-to-text endpoint) configure the models for every workspace without writing a key to
disk; set the URL together with the key, because a key is only ever sent to the endpoint it
was configured with. ffmpeg and ffprobe on `PATH` are needed for audio, video frames and for
converting image formats.

## Otake and uteke

The knowledge engine Otake uses by default is [uteke](https://github.com/codecoradev/uteke).
The two projects keep in step:

- The engine Otake installs and runs for a workspace is pinned to uteke 0.24.2; an uteke
  server of your own needs 0.24.0 or newer.
- Otake uses uteke's document API (`/doc/create`, `/doc/update`, `/doc/delete`, `/doc/list`,
  `/doc/search`, `/doc/similar`) for indexing, search by meaning and similar notes, and its
  memory API (`/remember`, `/recall`, `/list`, `/forget`, `/graph`, `/graph/edge`) for what a
  workspace's agent remembers.
- uteke's maintainer leaves a note in [issue #1](https://github.com/igun997/otake/issues/1)
  before a release changes something the adapter relies on, so that the pin follows with
  context. Questions about the two together are welcome there.

The engine stays replaceable: the adapter's contract is in
[docs/architecture.md](docs/architecture.md), and a workspace also runs on the built-in
engine, without uteke.

## Screenshots

| | |
|---|---|
| ![Home](docs/screenshots/23-home.png) Home: the day's figures and a view the agent built, pinned | ![A plan](docs/screenshots/24-agent-plan.png) The agent proposes; nothing changes before Apply |
| ![The agent at work](docs/screenshots/28-agent-working.png) The conversation over the page; a ring of colour circles the prompt while the agent works | ![The agent's page](docs/screenshots/29-agent-page.png) The agent's page: an answer drawn as figures, bars and a table |
| ![The agent's browser](docs/screenshots/33-agent-browser.png) The agent signed in to a site with the vault, read it and took a picture of the page | ![Vault](docs/screenshots/34-vault.png) The vault: sign-ins the agent uses and nobody reads back |
| ![Tasks](docs/screenshots/31-tasks.png) Tasks: what the agent does, did and is going to do, by status | ![Schedules](docs/screenshots/32-schedules.png) Schedules: requests the agent runs by itself, as a calendar |
| ![A job](docs/screenshots/25-job.png) A recording being worked on, stage by stage | ![Phone](docs/screenshots/26-phone.png) On a phone: home, the agent, files, a folder's page |
| ![Workspace picker](docs/screenshots/01-workspace-picker.png) First start: create, open or clone a workspace | ![First-run setup](docs/screenshots/02-setup-requirements.png) First-run setup: what is installed, what is missing |
| ![Editor](docs/screenshots/04-editor-autocomplete.png) Editing with `[[` completion | ![Diagrams](docs/screenshots/05-diagrams.png) Tables and Mermaid diagrams |
| ![Graph](docs/screenshots/06-graph.png) Graph of notes | ![Search](docs/screenshots/07-search.png) Search by meaning |
| ![Command palette](docs/screenshots/08-command-palette.png) Command palette | ![Workspaces](docs/screenshots/09-workspaces.png) Several workspaces open at once |
| ![Recording](docs/screenshots/14-recording.png) A recording: transcript, summary, minutes at a click | ![Minutes](docs/screenshots/15-minutes.png) Meeting minutes: decisions, action items, risks |
| ![Speech settings](docs/screenshots/10-settings-speech.png) Speech to text on this computer | ![MCP](docs/screenshots/11-settings-mcp.png) Connecting AI agents (MCP) |
| ![Sync](docs/screenshots/13-settings-sync.png) A workspace linked to a server | ![Dark](docs/screenshots/12-dark.png) Dark appearance |

The native app shows the same screens:

| | |
|---|---|
| ![Native app, reading view](docs/screenshots/16-desktop-reading.png) A note in the native app | ![Native app, search](docs/screenshots/17-desktop-search.png) Search |
| ![Native app, settings](docs/screenshots/18-desktop-settings.png) Settings | ![Native app, dark](docs/screenshots/19-desktop-dark.png) Dark appearance: the agent at work |
| ![Native app, members](docs/screenshots/20-desktop-members.png) Members of a server's workspace, managed from the native app | ![Native app, email](docs/screenshots/21-desktop-email.png) The server's mail settings |
| ![Native app, storage](docs/screenshots/22-desktop-storage.png) The server's storage: local or an S3 bucket such as Cloudflare R2 | ![Native app, home](docs/screenshots/27-desktop-home.png) Home in the native app, with a pinned view and the dock |
| ![Native app, agent](docs/screenshots/30-desktop-agent.png) The conversation over the window in the native app | ![Native app, schedules](docs/screenshots/35-desktop-schedules.png) Schedules in the native app |

## Build

Needs Rust 1.97.1 or newer and Node 22. On Linux the native app also needs the development
files of fontconfig, freetype, ALSA, X11/xcb and xkbcommon; on a Mac it needs Xcode's command
line tools. `cargo build -p otake` builds the server alone and needs none of them.

```bash
# Debian and Ubuntu, for the native app:
sudo apt install build-essential pkg-config libasound2-dev libfontconfig1-dev libfreetype-dev \
  libx11-dev libx11-xcb-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libzstd-dev

sh scripts/build-web.sh          # the web UI, embedded in the otake binary
cargo build --release            # target/release/otake and target/release/otake-desktop
cargo test --workspace
```

The repository also carries an [rcargo](rcargo.toml) configuration, for compiling on another
machine: `rcargo remote sync`, `rcargo remote shell sh scripts/build-web.sh`,
`rcargo --pull build --release`.

`sh scripts/package-linux.sh` packs the two binaries into `dist/`: the AppImage (the native
app) and a tarball of both. On a Mac, `sh scripts/package-macos.sh` packs the native app as
`Otake.app` in a disk image.

UI development: `cd web && npm install && npm run dev` (Vite on :5173, proxying `/api` to a
running `otake` on :7878).

## Layout

| Path | What |
|---|---|
| `crates/otake-core` | Workspace, link index, adapter contract, media pipeline, whisper and speaker recognition, minutes, documents (Word, PDF, Excel), sync, session |
| `crates/otake-uteke` | uteke adapter (managed process or external server) |
| `crates/otake` | CLI, HTTP API, MCP server, tokens and instance configuration, plugins in workspaces, embedded web UI |
| `crates/otake-plugin` | The plugin host: manifests, the sandbox, what the host does for a plugin, install and update |
| `crates/otake-plugin-sdk` | What a plugin is written with (Rust); `crates/otake-plugin-sample` is the plugin the tests run |
| `crates/otake-desktop` | The native app ([GPUI Kit](https://crates.io/crates/gpui-kit)): the same screens as the web UI, drawn natively, over the same HTTP API |
| `web` | The web UI (Svelte 5, CodeMirror 6) |
| `plugins`, `actions/plugin` | The list of reviewed plugins; the GitHub Action plugin repositories build, test and publish with |
| `docs` | [API](docs/api.md), [plugins](docs/plugins.md), [architecture](docs/architecture.md), [research](docs/research.md) |
| `assets/brand` | The mark, the app icon and its PNG sizes; `logo-variants.png` shows the six candidates the mark was picked from |
| `packaging` | Desktop entry for the AppImage; `Info.plist` and the icon of the macOS app |

## License

[MIT](LICENSE)
