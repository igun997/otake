# Plugin agents and the motion plugin: design

Decided with the owner on 2026-12-14. A plugin can bring an agent of its own, which Otake runs.
The first one makes motion videos for social media, in
[motion-otake](https://github.com/igun997/motion-otake).

## Decisions

1. **The agent of a plugin runs in Otake**, with the workspace's chat model, in the Agent page.
   It is not the workspace's own agent: it has its own instructions, its own tools and its own
   thread.
2. **The motion plugin is a program** (`runtime = "native"`), not a WebAssembly module: it
   starts Node, Chrome and FFmpeg to render.
3. **Speech comes from Gemini**, with a key set in the plugin's settings.
4. **Motion is written as code**: HyperFrames compositions (HTML, GSAP) and SVG in the manner
   of Qwen-SVG.
5. **Skills are pulled, not copied.** The Qwen-SVG skill is part of the plugin. The
   HyperFrames skills and the bikinmotion skills are fetched on each installation, the latter
   with that installation's own bikinmotion account. Nothing of either is kept in the public
   repository.
6. **A video has any size**: width and height in pixels, with names for the common ratios.
7. **A person shows what is wrong by drawing on the result**: a polygon, an arrow or a free
   line on a frame, with a note. The agent gets the time, the points, the note and the frame.
8. **A request can bring files along**, and the agent may change a video or a reference file
   when the request asks for it.
9. **Drawing is made for the web app first.** The desktop app talks to the agent and plays
   the result; drawing follows.

## Order of work

1. Otake 0.14.0: agents of plugins, a media block in answers, a model for each agent.
2. motion-otake 0.1.0: from a request to a rendered video.
3. Otake 0.14.x and motion-otake 0.2.0: drawing on a frame.
4. motion-otake 0.3.0: changing existing videos and reference files.

## Agents of plugins (Otake)

**What a plugin says.** `describe` answers one more list:

```json
{"agents": [{
  "id": "director",
  "name": "Motion video",
  "description": "Makes a motion video from a request, with a voice-over.",
  "instructions": "…",
  "tools": ["project_new", "file_write", "render"],
  "suggestions": ["A 20 second vertical teaser for our launch"]
}]}
```

The manifest says `agent = true` under `[provides]`, so that installing shows it. A tool an
agent names belongs to that agent: the workspace's agent and MCP clients are not given it.

**How a run goes.** `POST /agent/runs` takes `agent` (`<plugin id>:<agent id>`). Such a run
has the agent's instructions as its system prompt, after what every run is told (how to answer
with `show`, the writing rules, the language of the request). Its tools are the reading tools
of Otake (`search`, `read`, `list`, `decode`), `show`, and the tools the agent names. A tool
that changes something still joins the plan a person applies. A plugin's agent may take 120
model calls: writing a video is many small steps.

Before a run starts Otake asks the plugin `agent.brief` with the agent's id: the answer is
text put under the instructions. It is how the agent knows what stands in the plugin now
(the projects, the last render), since a run does not see the runs before it.

**Files.** The files attached to a request are lent to the plugin for the run. A program
asks `files.locate` for the place of a file it was handed or lent, since it reads them with
tools of the system.

**Model.** A workspace can name a model for each agent of a plugin. Without one the
workspace's chat model is used.

**In the app.** The Agent page has a picker when a plugin brings an agent. Each agent has its
own thread: a run carries the agent it belongs to. Home and schedules stay with the workspace's
own agent.

**A media block.** `show` and a plugin's views can hold `{"type": "media", "path": …}`: a
video, a picture or a sound of the workspace, played where it stands.

## The motion plugin

A repository under `igun997`, public, with the topic `otake-plugin`. One program for each
platform. It needs Node 22, FFmpeg, Python 3 and Chrome on the machine that runs Otake, and
shows in its status view which of them it found.

**Settings.** The Gemini key (secret, put into requests by Otake), the model and the voice for
speech, the model that looks at frames. A sign-in with bikinmotion (OAuth with PKCE, a client
registered at the first sign-in).

**Where things are.** A video is a project: a HyperFrames folder in the plugin's own data
folder on the machine. What a person keeps (drafts, the final video, the voice-over) is written
into a folder of the workspace handed to the plugin, and so has its history there.

**Tools of the agent.**

| Tool | What it does |
|---|---|
| `skill_list`, `skill_read` | the skills it has, and one file of one |
| `recipes`, `recipe` | the bikinmotion catalog, one item at a time |
| `project_new`, `project_list`, `project_open` | a project: name, width, height, frames per second |
| `file_list`, `file_read`, `file_write` | the files of the project |
| `reference_add` | brings an attached or handed file into the project |
| `speak` | text to a voice-over file with Gemini, and how long it is |
| `check` | what the HyperFrames checks say |
| `look` | frames at given times, described by a model that sees them |
| `render` | a draft or the final video into the workspace |
| `locate` | the elements under the points of a drawing at a time |
| `edit_media` | cut, scale, remove a background, lay captions over footage |

Long work (a render) is started and then waited for in calls of under a minute, so that the
plugin answers its views meanwhile.

## Drawing on a result

In the web app, a video or a picture in an answer or in the reader has **Mark up**. Playing
stops; a person draws polygons, arrows and free lines on the frame and writes a note for each.
**Send** starts a run of the same agent. The request holds, for each drawing, the file, the
time, the points (as fractions of the width and the height) and the note; the frame with the
drawings on it is attached as a picture.

The plugin's `locate` loads the project at that time in the browser it renders with and
answers the elements under the points, by their ids. The agent then changes those.

## Risks

- **A long job on a model that stops early.** Measured on 2026-12-14: the chat model of one
  installation stopped part of the way through long copying work. A model for each agent is
  the way out, and the plugin's status view says which model its agent runs with.
- **A program has the rights of whoever runs Otake.** Installing says so. The plugin keeps
  its work in its own data folder and in the folders handed to it.
- **Skills of others.** HyperFrames and bikinmotion skills are fetched by each installation and
  never published with the plugin.
