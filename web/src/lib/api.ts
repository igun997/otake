// Typed client for the Otake HTTP API (docs/api.md). The only module that calls fetch.
// Workspace routes live under /api/w/{id}. The functions without an id use the workspace set
// with setCurrentWorkspace, the one on screen.

export type Mode = "desktop" | "server";
export type TokenRole = "admin" | "device" | "readonly";

export type Token = {
  id: string;
  name: string;
  role: TokenRole;
  created: number;
  last_used: number | null;
  /** A connection an app made through the OAuth consent screen. */
  oauth: boolean;
  /** Who made the token: the member it belongs to, or null for a token the admin made. Set on the admin's list only. */
  owner?: Me | null;
};
export type NewToken = Token & { token: string };

export type WorkspaceInfo = {
  id: string;
  name: string;
  path: string;
  open: boolean;
  exists: boolean;
  last_opened: number;
  remote: { connection: string; name: string } | null;
  /** What the caller may do in this workspace. */
  access: Access;
};
export type AppInfo = {
  version: string;
  mode: Mode;
  admin: boolean;
  write: boolean;
  /** The signed-in member, or null for a token caller. */
  user: Me | null;
  workspaces: WorkspaceInfo[];
  home: string | null;
  root: string | null;
};

export type FsDir = { name: string; path: string; is_workspace: boolean };
export type FsListing = { path: string; parent: string | null; dirs: FsDir[] };

export type RequirementId =
  | "uteke"
  | "ffmpeg"
  | "whisper"
  | "whisper_model"
  | "diarization"
  | "libreoffice"
  | "browser";
export type RequirementStatus =
  "ok" | "missing" | "outdated" | "installing" | "failed";
export type WhisperModel = {
  name: string;
  size_mb: number;
  note: string;
  installed: boolean;
  selected: boolean;
};
export type Requirement = {
  id: RequirementId;
  title: string;
  purpose: string;
  status: RequirementStatus;
  detail: string;
  installable: boolean;
  hint: string;
  progress: string | null;
  models?: WhisperModel[];
};

export type MediaMode = "reference" | "advanced";
export type SttMode = "local" | "remote" | "chat";
export type EndpointField = "base_url" | "api_key" | "model";
export type Settings = {
  setup_done: boolean;
  adapter: {
    kind: "uteke" | "builtin";
    uteke: {
      mode: "managed" | "external";
      url: string;
      token_set: boolean;
      token?: string | null;
      binary: string;
    };
  };
  media: {
    image: MediaMode;
    audio: MediaMode;
    video: MediaMode;
    pdf_text: boolean;
  };
  stt: {
    mode: SttMode;
    language: string;
    speakers: boolean;
    vad: boolean;
    local: { model: string };
    remote: {
      base_url: string;
      api_key_set: boolean;
      api_key?: string | null;
      model: string;
    };
    /** Read only: `remote` fields the server's configuration fixes. */
    overridden: EndpointField[];
  };
  llm: {
    base_url: string;
    api_key_set: boolean;
    api_key?: string | null;
    model: string;
    video_strategy: "frames" | "video_url";
    video_frames: number;
    max_file_mb: number;
    language: string;
    /** Read only: fields the server's configuration fixes. */
    overridden: EndpointField[];
  };
  minutes: { folder: string; example: string };
  /** What the agent may reach beyond the workspace: the browser, and the sites it may open. */
  agent: {
    browser: boolean;
    sites: string[];
    /** The chat model an agent of a plugin runs with, by the agent's id. */
    models: Record<string, string>;
  };
  rules: { file: string };
  daily: { folder: string; format: string };
  attachments: { folder: string };
};

export type Status = {
  adapter: {
    kind: "uteke" | "builtin";
    mode: "managed" | "external" | null;
    state: "ready" | "starting" | "unavailable";
    message: string;
    version: string | null;
    semantic: boolean;
    similar: boolean;
  };
  index: {
    total: number;
    indexed: number;
    pending: number;
    failed: number;
    running: boolean;
  };
  /** The job on `processing`: `stages` in order (empty when nothing runs), `stage` the one running. */
  media: {
    queued: number;
    processing: string | null;
    progress: number | null;
    failed: number;
    stages: string[];
    stage: number | null;
  };
  ffmpeg: boolean;
  /** The sync state of the workspace in S3 storage; `kind` local when the files stay on this server. */
  storage: StorageStatus;
};

export type Kind =
  | "folder"
  | "note"
  | "image"
  | "pdf"
  | "document"
  | "audio"
  | "video"
  | "other";
/** `tables` is set on notes that hold at least one table. */
export type Entry = {
  path: string;
  name: string;
  kind: Kind;
  size: number;
  mtime: number;
  tables?: number;
};

export type ExportFormat = "docx" | "pdf" | "xlsx";

/** A file the server built for a download, with the name it gave it. */
export type Download = { blob: Blob; name: string };

export type Link = {
  target: string;
  display: string | null;
  embed: boolean;
  line: number;
  resolved: string | null;
  kind: Kind | null;
};
export type Backlink = {
  path: string;
  title: string;
  line: number;
  context: string;
  embed: boolean;
};
export type MediaState = {
  mode: "reference" | "advanced" | "text";
  status: "reference" | "queued" | "processing" | "done" | "failed";
  text: string | null;
  error: string | null;
  model: string | null;
  processed_at: number | null;
  speakers: Speaker[] | null;
  /** Spellings the model is not sure of, for a person to check. Empty when there are none. */
  suggestions: Suggestion[];
};
/** A word the speech recognition may have misspelled, with the spelling the model proposes. */
export type Suggestion = {
  /** The word as it stands in the transcript. */
  heard: string;
  /** The spelling the model proposes. */
  meant: string;
  /** How often `heard` is in the transcript. */
  count: number;
  /** One passage it is in, cut to about 150 characters. */
  context: string;
};
/** A spelling replaced through the whole transcript. */
export type Correction = { heard: string; meant: string };
/** The body of POST /spelling. */
export type SpellingChanges = {
  replace: Correction[];
  dismiss: string[];
  remember: boolean;
};
/** A term of the workspace: its spelling, and the ways it was misheard. */
export type Term = { term: string; heard: string[] };
export type Speaker = { id: string; name: string; seconds: number };

export type MinutesState = {
  status: "none" | "running" | "done" | "failed";
  step: string;
  note: string | null;
  error: string | null;
};
export type FileMeta = {
  path: string;
  kind: Kind;
  title: string;
  size: number;
  mtime: number;
  tags: string[];
  headings: { level: number; text: string; line: number }[];
  links: Link[];
  backlinks: Backlink[];
  media: MediaState | null;
  minutes: MinutesState | null;
  /** The latest revision of the file, or null when it has none. */
  edited: FileEdit | null;
};

export type NoteResponse = {
  path: string;
  content: string;
  mtime: number;
  meta: FileMeta;
};
export type SavedNote = { mtime: number; meta: FileMeta };
export type MoveResult = { entry: Entry; updated_notes: number };
export type Resolved = { path: string; kind: Kind } | null;
export type ResolveResponse = { resolved: Record<string, Resolved> };
export type Hit = {
  path: string;
  title: string;
  kind: Kind;
  snippet: string;
  heading: string;
  score: number;
};
export type SearchMode = "hybrid" | "semantic" | "fts";
export type SearchResponse = {
  hits: Hit[];
  mode: string;
  adapter: string;
  degraded: boolean;
};
export type TagCount = { tag: string; count: number };
export type TagNote = { path: string; title: string };
export type GraphNode = {
  id: string;
  title: string;
  kind: Kind;
  exists: boolean;
};
export type GraphEdge = { source: string; target: string; embed: boolean };
/** Something the agent remembers about the workspace, and the files it rests on. */
export type Memory = {
  id: string;
  fact: string;
  sources: string[];
  related: string[];
  time?: number;
};
export type GraphResponse = {
  nodes: GraphNode[];
  edges: GraphEdge[];
  memories: Memory[];
};
export type LlmTest = { ok: boolean; model: string; message: string };
export type DailyResponse = { path: string; created: boolean };

export type Connection = { id: string; name: string; url: string };
export type RemoteWorkspace = { id: string; name: string };
export type RemoteStatus = {
  linked: boolean;
  connection: Connection | null;
  workspace: RemoteWorkspace | null;
  state: "idle" | "syncing" | "offline" | "error";
  message: string;
  last_sync: number | null;
  pending: number;
  conflicts: string[];
};

export type McpInfo = {
  http_url: string;
  stdio: { command: string; args: string[] };
  tools: { name: string; description: string }[];
  oauth: boolean;
};

export type SessionInfo = {
  authenticated: boolean;
  admin: boolean;
  write: boolean;
  mode: Mode;
  version: string;
  /** True on a server with at least one member: the sign-in screen then asks for email and password first. */
  accounts: boolean;
  user: Me | null;
};

export type OAuthAccess = "read" | "write" | "admin";
/** The app asking for access, as `GET /api/oauth/request` describes it. */
export type OAuthRequest = {
  client_name: string;
  redirect_uri: string;
  redirect_host: string;
  loopback: boolean;
  requested: OAuthAccess;
  max: OAuthAccess;
};
export type OAuthRedirect = { redirect: string };
/** Either the request to show, or a redirect the app must be sent to at once. */
export type OAuthRequestAnswer = OAuthRequest | OAuthRedirect;

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
    this.code = code;
  }
}

let unauthorizedHandler: (() => void) | null = null;

/** Called once when any authenticated route answers 401. */
export function onUnauthorized(handler: () => void): void {
  unauthorizedHandler = handler;
}

let currentWorkspace: string | null = null;

/** Sets the workspace that the id-less calls below address. */
export function setCurrentWorkspace(id: string | null): void {
  currentWorkspace = id;
}

function wsUrl(suffix: string, id: string | null = currentWorkspace): string {
  if (id === null) throw new Error("No workspace is open.");
  return `/api/w/${id}${suffix}`;
}

type RequestOptions = {
  method?: "GET" | "POST" | "PUT" | "DELETE";
  json?: unknown;
  /** Login answers 401 for a wrong token; that is not a session expiry. */
  expectAuth?: boolean;
};

/** The error an answer with a failure status stands for. */
async function failure(res: Response, expectAuth: boolean): Promise<ApiError> {
  let code = "internal";
  let message = `Request failed (${res.status})`;
  try {
    const data = (await res.json()) as { error?: string; message?: string };
    if (data.error) code = data.error;
    if (data.message) message = data.message;
  } catch {
    // Non-JSON error body: keep the generic message.
  }
  if (res.status === 401 && !expectAuth) unauthorizedHandler?.();
  return new ApiError(res.status, code, message);
}

/** The name in a `Content-Disposition` header: the UTF-8 form when there is one. */
function fileName(disposition: string | null): string {
  const encoded = disposition?.match(/filename\*=UTF-8''([^;]+)/i)?.[1];
  if (encoded) {
    try {
      return decodeURIComponent(encoded);
    } catch {
      // Not valid percent-encoding: fall back to the plain name.
    }
  }
  return disposition?.match(/filename="([^"]+)"/i)?.[1] ?? "download";
}

async function download(url: string): Promise<Download> {
  const res = await fetch(url, { credentials: "same-origin" });
  if (!res.ok) throw await failure(res, false);
  return {
    blob: await res.blob(),
    name: fileName(res.headers.get("Content-Disposition")),
  };
}

async function request<T>(url: string, opts: RequestOptions = {}): Promise<T> {
  const headers: Record<string, string> = {};
  let body: BodyInit | undefined;
  if (opts.json !== undefined) {
    headers["Content-Type"] = "application/json";
    body = JSON.stringify(opts.json);
  }

  const res = await fetch(url, {
    method: opts.method ?? (body === undefined ? "GET" : "POST"),
    headers,
    body,
    credentials: "same-origin",
  });

  if (!res.ok) throw await failure(res, opts.expectAuth ?? false);

  if (res.status === 204) return undefined as T;
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

function qs(
  params: Record<string, string | number | boolean | undefined | null>,
): string {
  const parts: string[] = [];
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null) continue;
    parts.push(
      `${encodeURIComponent(key)}=${encodeURIComponent(String(value))}`,
    );
  }
  return parts.length ? `?${parts.join("&")}` : "";
}

export const api = {
  // Session and app
  session: () => request<SessionInfo>("/api/session"),
  login: (token: string) =>
    request<void>("/api/login", { json: { token }, expectAuth: true }),
  logout: () => request<void>("/api/logout", { method: "POST" }),
  app: () => request<AppInfo>("/api/app"),
  fs: (path?: string) => request<FsListing>(`/api/fs${qs({ path })}`),
  mcpInfo: () => request<McpInfo>("/api/mcp"),

  // Workspaces (the registry)
  createWorkspace: (name: string, parent?: string) =>
    request<WorkspaceInfo>("/api/workspaces", { json: { name, parent } }),
  openWorkspacePath: (path: string) =>
    request<WorkspaceInfo>("/api/workspaces/open", { json: { path } }),
  closeWorkspace: (id: string) =>
    request<void>(wsUrl("/close", id), { method: "POST" }),
  forgetWorkspace: (id: string) =>
    request<void>(`/api/workspaces/${id}`, { method: "DELETE" }),

  // Requirements
  requirements: () => request<Requirement[]>("/api/requirements"),
  installRequirement: (id: RequirementId, model?: string) =>
    request<void>(`/api/requirements/${id}/install`, {
      json: model === undefined ? {} : { model },
    }),

  // Access tokens (server mode)
  tokens: () => request<Token[]>("/api/tokens"),
  createToken: (name: string, role: TokenRole) =>
    request<NewToken>("/api/tokens", { json: { name, role } }),
  deleteToken: (id: string) =>
    request<void>(`/api/tokens/${id}`, { method: "DELETE" }),

  // OAuth consent (server mode): the page at /oauth/authorize. Both take the raw query string, without the "?".
  oauthRequest: (query: string) =>
    request<OAuthRequestAnswer>(`/api/oauth/request?${query}`),
  oauthDecision: (query: string, approve: boolean, access: OAuthAccess) =>
    request<OAuthRedirect>("/api/oauth/decision", {
      json: { query, approve, access },
    }),

  // Servers this instance can sync with
  connections: () => request<Connection[]>("/api/connections"),
  addConnection: (url: string, token: string, name?: string) =>
    request<Connection>("/api/connections", { json: { url, token, name } }),
  /** The server of a connection moved to another address. */
  moveConnection: (id: string, url: string) =>
    request<Connection>(`/api/connections/${id}`, {
      method: "PUT",
      json: { url },
    }),
  removeConnection: (id: string) =>
    request<void>(`/api/connections/${id}`, { method: "DELETE" }),
  remoteWorkspaces: (connection: string) =>
    request<RemoteWorkspace[]>(`/api/connections/${connection}/workspaces`),
  cloneWorkspace: (connection: string, workspace: string, parent: string) =>
    request<WorkspaceInfo>(`/api/connections/${connection}/clone`, {
      json: { workspace, parent },
    }),

  // Settings
  settings: () => request<Settings>(wsUrl("/settings")),
  saveSettings: (settings: Settings) =>
    request<Settings>(wsUrl("/settings"), { method: "PUT", json: settings }),
  getTerms: () => request<{ terms: Term[] }>(wsUrl("/terms")),
  setTerms: (terms: Term[]) =>
    request<{ terms: Term[] }>(wsUrl("/terms"), {
      method: "PUT",
      json: { terms },
    }),
  correctSpelling: (path: string, review: SpellingChanges) =>
    request<FileMeta>(wsUrl(`/spelling${qs({ path })}`), { json: review }),
  testLlm: (body?: { base_url?: string; api_key?: string; model?: string }) =>
    request<LlmTest>(wsUrl("/llm/test"), { json: body ?? {} }),

  // Status and link to a server
  status: () => request<Status>(wsUrl("/status")),
  reindex: (full: boolean) =>
    request<void>(wsUrl("/reindex"), { json: { full } }),
  remote: () => request<RemoteStatus>(wsUrl("/remote")),
  linkRemote: (connection: string, workspace?: string) =>
    request<RemoteStatus>(wsUrl("/remote"), {
      method: "PUT",
      json: { connection, workspace },
    }),
  unlinkRemote: () => request<void>(wsUrl("/remote"), { method: "DELETE" }),
  syncRemote: () => request<void>(wsUrl("/remote/sync"), { method: "POST" }),

  // Files
  tree: () => request<{ name: string; entries: Entry[] }>(wsUrl("/tree")),
  note: (path: string) => request<NoteResponse>(wsUrl(`/note${qs({ path })}`)),
  saveNote: (path: string, content: string, baseMtime?: number) =>
    request<SavedNote>(wsUrl(`/note${qs({ path })}`), {
      method: "PUT",
      json:
        baseMtime === undefined
          ? { content }
          : { content, base_mtime: baseMtime },
    }),
  createNote: (path: string, content?: string) =>
    request<Entry>(wsUrl("/note"), {
      json: content === undefined ? { path } : { path, content },
    }),
  createFolder: (path: string) =>
    request<Entry>(wsUrl("/folder"), { json: { path } }),
  move: (from: string, to: string) =>
    request<MoveResult>(wsUrl("/move"), { json: { from, to } }),
  deleteEntry: (path: string) =>
    request<void>(wsUrl(`/entry${qs({ path })}`), { method: "DELETE" }),
  // Uploads: each file gets a session (see stores/uploads.svelte.ts). Any caller who may write in the workspace.
  startUpload: (workspace: string, body: UploadStart) =>
    request<UploadSession>(wsUrl("/uploads", workspace), { json: body }),
  completeUpload: (workspace: string, upload: string) =>
    request<Entry>(wsUrl(`/uploads/${upload}/complete`, workspace), {
      method: "POST",
    }),
  cancelUpload: (workspace: string, upload: string) =>
    request<void>(wsUrl(`/uploads/${upload}`, workspace), { method: "DELETE" }),
  rawUrl: (path: string): string => wsUrl(`/raw${qs({ path })}`),
  /** The pages of a Word or PowerPoint file as a PDF, or what the server is doing to make them. */
  pages: async (
    path: string,
    signal?: AbortSignal,
  ): Promise<{ ready: ArrayBuffer } | { pending: string }> => {
    const res = await fetch(wsUrl(`/pages${qs({ path })}`), {
      credentials: "same-origin",
      signal,
    });
    if (!res.ok) throw await failure(res, false);
    if (res.status === 202) {
      const said = (await res.json()) as { message?: string };
      return { pending: said.message ?? "Preparing the pages" };
    }
    return { ready: await res.arrayBuffer() };
  },
  meta: (path: string) => request<FileMeta>(wsUrl(`/meta${qs({ path })}`)),
  resolve: (from: string, links: string[]) =>
    request<ResolveResponse>(wsUrl("/resolve"), { json: { from, links } }),
  processMedia: (path: string) =>
    request<void>(wsUrl("/media/process"), { json: { path } }),
  setSpeakers: (path: string, names: Record<string, string>) =>
    request<FileMeta>(wsUrl(`/speakers${qs({ path })}`), {
      method: "PUT",
      json: { names },
    }),
  minutes: (path: string) =>
    request<void>(wsUrl("/minutes"), { json: { path } }),
  daily: () => request<DailyResponse>(wsUrl("/daily"), { method: "POST" }),

  // Knowledge
  search: (q: string, mode: SearchMode, limit = 20) =>
    request<SearchResponse>(wsUrl(`/search${qs({ q, mode, limit })}`)),
  similar: (path: string, limit = 8) =>
    request<{ hits: Hit[] }>(wsUrl(`/similar${qs({ path, limit })}`)),
  tags: () => request<TagCount[]>(wsUrl("/tags")),
  tag: (name: string) => request<TagNote[]>(wsUrl(`/tag${qs({ name })}`)),
  graph: () => request<GraphResponse>(wsUrl("/graph")),

  // Home, folder pages
  briefing: () => request<Briefing>(wsUrl("/briefing")),
  folder: (path: string) =>
    request<FolderPage>(wsUrl(`/folder${qs({ path })}`)),
  folders: () => request<FolderSummary[]>(wsUrl("/folders")),

  // The agent of the workspace
  agent: () => request<AgentState>(wsUrl("/agent")),
  /** `agent` names an agent a plugin brings; without it the workspace's own agent runs. */
  agentRun: (
    ask: string,
    scope: string,
    attachments: string[] = [],
    agent = "",
  ) =>
    request<Run>(wsUrl("/agent/runs"), {
      json:
        agent === ""
          ? { ask, scope, attachments }
          : { ask, attachments, agent },
    }),
  agentRunGet: (run: string) => request<Run>(wsUrl(`/agent/runs/${run}`)),
  agentPlanItem: (run: string, item: number) =>
    request<{ parts: PlanPart[] }>(wsUrl(`/agent/runs/${run}/plan/${item}`)),
  agentApply: (run: string, items: number[]) =>
    request<Run>(wsUrl(`/agent/runs/${run}/apply`), { json: { items } }),
  agentPin: (run: string, pinned: boolean) =>
    request<Run>(wsUrl(`/agent/runs/${run}/pin`), {
      method: "PUT",
      json: { pinned },
    }),
  agentRemove: (run: string) =>
    request<void>(wsUrl(`/agent/runs/${run}`), { method: "DELETE" }),
  /** The yes or no a run waits for. An admin's to give. */
  agentAnswer: (run: string, allow: boolean) =>
    request<void>(wsUrl(`/agent/runs/${run}/answer`), { json: { allow } }),
  /** Nothing more is wanted of what the run left to do. */
  agentDismiss: (run: string) =>
    request<Run>(wsUrl(`/agent/runs/${run}/dismiss`), { method: "POST" }),
  /** The address of a picture a run's browser took. */
  agentShot: (run: string, file: string) =>
    wsUrl(`/agent/runs/${run}/shots/${encodeURIComponent(file)}`),
  tasks: () => request<{ tasks: Task[] }>(wsUrl("/agent/tasks")),
  schedules: (from?: number, to?: number) =>
    request<SchedulePage>(wsUrl(`/agent/schedules${qs({ from, to })}`)),
  scheduleCreate: (draft: ScheduleDraft) =>
    request<Schedule>(wsUrl("/agent/schedules"), { json: draft }),
  scheduleUpdate: (id: string, draft: ScheduleDraft) =>
    request<Schedule>(wsUrl(`/agent/schedules/${id}`), {
      method: "PUT",
      json: draft,
    }),
  scheduleRemove: (id: string) =>
    request<void>(wsUrl(`/agent/schedules/${id}`), { method: "DELETE" }),
  scheduleRun: (id: string) =>
    request<Run>(wsUrl(`/agent/schedules/${id}/run`), { method: "POST" }),
  vault: () => request<Secret[]>(wsUrl("/vault")),
  secretCreate: (draft: SecretDraft) =>
    request<Secret>(wsUrl("/vault"), { json: draft }),
  secretUpdate: (id: string, draft: SecretDraft) =>
    request<Secret>(wsUrl(`/vault/${id}`), { method: "PUT", json: draft }),
  secretRemove: (id: string) =>
    request<void>(wsUrl(`/vault/${id}`), { method: "DELETE" }),
  browser: () => request<BrowserInfo>("/api/browser"),
  browserSave: (change: {
    engine?: string;
    path?: string;
    private_network?: boolean;
  }) => request<BrowserInfo>("/api/browser", { method: "PUT", json: change }),
  memories: () => request<Memory[]>(wsUrl("/agent/memory")),
  forgetMemory: (id: string) =>
    request<void>(wsUrl(`/agent/memory/${id}`), { method: "DELETE" }),

  /** A note as a Word or PDF file, or as a workbook of its tables. Nothing is written to the workspace. */
  exportNote: (path: string, format: ExportFormat) =>
    download(wsUrl(`/export${qs({ path, format })}`)),

  // Storage (server mode). The settings are the admin's; the sync is of the workspace on screen.
  storage: () => request<StorageSettings>("/api/storage"),
  saveStorage: (body: StorageSave) =>
    request<StorageSettings>("/api/storage", { method: "PUT", json: body }),
  testStorage: (body: Partial<StorageSave> = {}) =>
    request<void>("/api/storage/test", { json: body }),
  setStorageCors: () =>
    request<CorsResult>("/api/storage/cors", { method: "POST" }),
  syncStorage: () => request<void>(wsUrl("/storage/sync"), { method: "POST" }),
};

// History of a file, and the updates of this program. The revision viewer, the details panel,
// the "Edited by" line and the About section use these. History routes are workspace routes.

/** What a caller may do in a workspace. */
export type Access = "read" | "write" | "admin";
/** Who made a change: a member, a token, or the local app. */
export type Actor = {
  id: string;
  name: string;
  kind: "member" | "token" | "local";
};
export type RevisionAction =
  "created" | "edited" | "deleted" | "moved" | "restored";
/** One saved state of a file. `by` is null when the change was made outside Otake. `text`: the content is kept, so it can be opened and restored. */
export type Revision = {
  id: string;
  path: string;
  /** Unix ms. */
  time: number;
  action: RevisionAction;
  /** For `moved`: the old path. */
  from?: string;
  by: Actor | null;
  size: number;
  text: boolean;
};
/** The latest revision of a file, as `FileMeta.edited` gives it. */
export type FileEdit = { by: Actor | null; time: number };
export type RevisionContent = { revision: Revision; content: string | null };
export type RestoredRevision = { path: string; mtime: number };

// The agent of a workspace: what it hands back is data, drawn the same way everywhere.

export type Block =
  | { type: "text"; text: string }
  | { type: "stats"; items: { label: string; value: string; note?: string }[] }
  | { type: "bars"; title: string; rows: { label: string; value: number }[] }
  | { type: "table"; title: string; columns: string[]; rows: string[][] }
  | { type: "sources"; items: { title: string; path: string }[] }
  /** A video, a picture or a sound of the workspace, played where it stands. */
  | { type: "media"; path: string };

/** One change the agent proposes. Nothing happens before a person applies the plan. */
export type PlanItem = {
  verb: string;
  what: string;
  to?: string;
  why: string;
  state: "proposed" | "done" | "skipped" | "failed";
  error?: string;
  /** There is more to it than its line: the text of a note, the code a plugin is sent. */
  more?: boolean;
};

/** One part of a change in full: what it is, and its text as it will be written or sent. */
export type PlanPart = { label: string; text: string };

/** One request to the agent and what came of it. */
export type Run = {
  id: string;
  ask: string;
  /** "" for the whole workspace, else a folder path. */
  scope: string;
  /** The agent of a plugin that ran it; absent for the workspace's own. */
  agent?: string;
  by: Actor | null;
  /** Unix ms. */
  started: number;
  state: "running" | "done" | "failed";
  steps: string[];
  title: string;
  blocks: Block[];
  plan: PlanItem[];
  applying: boolean;
  error: string | null;
  pinned: boolean;
  /** Files that came with the request, in the workspace. */
  attached: string[];
  /** The schedule that started it; absent for a run a person asked for. */
  origin?: { schedule: string; title: string };
  /** What it may do without a person: a scheduled run's. */
  grants?: Grants;
  /** What it waits for a person to say, while it does. */
  waiting?: { kind: string; text: string; since: number };
  /** The pages its browser showed, oldest first. */
  shots?: { file: string; title: string; url: string; asked?: boolean }[];
  dismissed?: boolean;
};

/** What a schedule's runs may do without a person. */
export type Grants = {
  changes: boolean;
  browser: boolean;
  secrets: string[];
  plugins: string[];
};

/** When a schedule runs. Times of day are the server's own clock. */
export type When =
  | { kind: "once"; at: number }
  | { kind: "daily"; time: string }
  | { kind: "weekly"; days: number[]; time: string }
  | { kind: "monthly"; day: number; time: string }
  | { kind: "every"; minutes: number };

export type Schedule = {
  id: string;
  title: string;
  ask: string;
  scope: string;
  when: When;
  /** `when` in words. */
  text: string;
  enabled: boolean;
  grants: Grants;
  by: Actor | null;
  by_agent: boolean;
  created: number;
  /** Unix ms, or null when it runs no more. */
  next: number | null;
  last: number | null;
  last_run: string | null;
  /** Why it did not run when it was due. */
  note: string | null;
};

export type ScheduleDraft = {
  title?: string;
  ask?: string;
  scope?: string;
  when?: When;
  enabled?: boolean;
  grants?: Grants;
};

export type SchedulePage = {
  schedules: Schedule[];
  occurrences: { schedule: string; at: number }[];
  /** The most the caller may grant a schedule. */
  may_grant: Grants;
  /** Whether this workspace's agent has the browser. */
  browser: boolean;
  /** The server's clock, as minutes east of UTC. */
  offset_minutes: number;
};

export type TaskStatus =
  "scheduled" | "running" | "needs_action" | "done" | "failed";

/** A run of the agent, or the next time of a schedule, with where it stands. */
export type Task = {
  /** A run's id, or `schedule:<id>` for a time to come. */
  id: string;
  kind: "run" | "schedule";
  status: TaskStatus;
  title: string;
  ask: string;
  /** Unix ms: when it started, or when it is due. */
  at: number;
  by: Actor | null;
  /** Why it needs a person now, or null. */
  needs: string | null;
  question: { kind: string; text: string; since: number } | null;
  error: string | null;
  schedule: { schedule: string; title: string } | null;
  when?: string;
  changes: number;
  applying: boolean;
};

/** A secret of the vault: everything but its values. */
export type Secret = {
  id: string;
  name: string;
  note: string;
  sites: string[];
  /** `ask`: a person says yes each time; `free`: the agent uses it by itself. */
  agents: "ask" | "free";
  /** The fields that hold a value: username, password, value. */
  fields: string[];
  created: number;
  updated: number;
  used: number | null;
};

export type SecretDraft = {
  name?: string;
  note?: string;
  sites?: string[];
  agents?: "ask" | "free";
  /** A field left out keeps its value; "" removes it. */
  fields?: Record<string, string | null>;
};

/** The browser the agents of this Otake use. */
export type BrowserInfo = {
  engine: "obscura" | "chrome";
  path: string;
  private_network: boolean;
  found: {
    engine: string;
    path: string | null;
    version: string | null;
    own: boolean;
    installable: boolean;
  };
};

/** `ready` is false when no chat model is set up. */
/** An agent a plugin brings to the workspace: Otake runs it beside the workspace's own. */
export type PluginAgent = {
  id: string;
  name: string;
  plugin: string;
  description: string;
  suggestions: string[];
};
export type AgentState = {
  runs: Run[];
  busy: boolean;
  ready: boolean;
  suggestions: string[];
  agents: PluginAgent[];
};

/** Home: the day's figures, what waits for a person, what changed. */
export type Briefing = {
  figures: { label: string; value: number }[];
  waiting: { title: string; path: string; act: "review" | "transcribe" }[];
  /** The runs of the agent that need a person now. */
  tasks?: Task[];
  since: Revision[];
  /** True when `since` is the last 24 hours, false when it is only the latest changes. */
  recent: boolean;
  views: Run[];
};

export type FolderCounts = {
  notes: number;
  recordings: number;
  minutes: number;
  files: number;
};
export type FolderSummary = {
  path: string;
  name: string;
  status: string | null;
  counts: FolderCounts;
};
export type FolderPage = FolderSummary & {
  note: string | null;
  summary: string;
  recent: Revision[];
};

/** The saved states of one file in the workspace on screen. */
export const revisions = {
  list: (path: string, limit = 50) =>
    request<Revision[]>(wsUrl(`/history${qs({ path, limit })}`)),
  get: (id: string) => request<RevisionContent>(wsUrl(`/history/${id}`)),
  restore: (id: string) =>
    request<RestoredRevision>(wsUrl(`/history/${id}/restore`), {
      method: "POST",
    }),
};

export type UpdateState =
  "idle" | "checking" | "downloading" | "ready" | "failed";
/** `self`: this program replaces itself. `image`: it runs in a container image. `manual`: anything else. */
export type UpdateInstall = "self" | "image" | "manual";
export type UpdateInfo = {
  current: string;
  latest: string | null;
  available: boolean;
  /** Unix ms of the last check, or null when there was none. */
  checked: number | null;
  notes_url: string | null;
  install: UpdateInstall;
  state: UpdateState;
  /** 0 to 100, while downloading. */
  progress: number | null;
  message: string | null;
  /** On a server that can replace itself: whether it does so on its own. Null everywhere else. */
  auto: UpdateAuto | null;
};
/** `hour` is 0 to 23 in the server's own time; `zone` is its offset from UTC, such as `+07:00`. */
export type UpdateAuto = { enabled: boolean; hour: number; zone: string };

/** Updates of this program. Admins only. */
export const updates = {
  check: (refresh: boolean) =>
    request<UpdateInfo>(`/api/update${qs({ refresh })}`),
  start: () => request<void>("/api/update", { method: "POST" }),
  restart: () => request<void>("/api/update/restart", { method: "POST" }),
  setAuto: (enabled: boolean, hour: number) =>
    request<UpdateInfo>("/api/update/auto", {
      method: "PUT",
      json: { enabled, hour },
    }),
};

// Accounts, invitations, members and mail (the web team). Calls are grouped here; the API above is unchanged.

export type Me = { id: string; name: string; email: string };
export type MemberRole = "editor" | "viewer";
export type Member = {
  id: string;
  name: string;
  email: string;
  role: MemberRole;
  joined: number;
  last_seen: number | null;
};
export type Invite = {
  id: string;
  email: string;
  role: MemberRole;
  created: number;
  expires: number;
  mailed: boolean;
};
export type InvitePreview = {
  email: string;
  workspace: string;
  workspace_id: string;
  role: MemberRole;
  known: boolean;
};
export type MembersPage = {
  members: Member[];
  invites: Invite[];
  mail: boolean;
};
/** The answer to an invitation: the link is always there, so an admin can pass it on by hand. */
export type InviteResult = {
  invite: Invite;
  link: string;
  mailed: boolean;
  mail_error: string | null;
};
export type ResetLink = { link: string; mailed: boolean };
export type MailSecurity = "starttls" | "tls" | "none";
export type MailSettings = {
  host: string;
  port: number;
  security: MailSecurity;
  username: string;
  password_set: boolean;
  from: string;
  from_name: string;
  /** The address links in mails use. Empty: the address of the request that caused the mail. */
  public_url: string;
  configured: boolean;
};
/** What PUT /api/mail takes. An absent or null password keeps the stored one; "" clears it. */
export type MailSave = Omit<MailSettings, "password_set" | "configured"> & {
  password?: string | null;
};
export type AccountWorkspace = {
  id: string;
  name: string;
  role: MemberRole;
  notify: boolean;
};
export type Account = { user: Me; workspaces: AccountWorkspace[] };

const codePath = (code: string): string => encodeURIComponent(code);

export const team = {
  // Sign-in with email and password (server mode)
  signIn: (email: string, password: string) =>
    request<void>("/api/login", {
      json: { email, password },
      expectAuth: true,
    }),
  forgotPassword: (email: string) =>
    request<void>("/api/password/forgot", { json: { email } }),
  // Password reset page (public)
  resetPreview: (code: string) =>
    request<{ email: string }>(`/api/password/reset/${codePath(code)}`),
  resetPassword: (code: string, password: string) =>
    request<void>(`/api/password/reset/${codePath(code)}`, {
      json: { password },
    }),
  // Invitation page (public). `body` is {name, password} for a new account, {} for a known one.
  invitePreview: (code: string) =>
    request<InvitePreview>(`/api/invite/${codePath(code)}`),
  acceptInvite: (code: string, body: { name?: string; password?: string }) =>
    request<void>(`/api/invite/${codePath(code)}`, { json: body }),
  // Account of a signed-in member
  account: () => request<Account>("/api/account"),
  saveAccount: (body: {
    name?: string;
    password?: { current: string; new: string };
  }) => request<Me>("/api/account", { method: "PUT", json: body }),
  setNotify: (workspace: string, notify: boolean) =>
    request<void>("/api/account/notify", {
      method: "PUT",
      json: { workspace, notify },
    }),
  // Members of the workspace on screen (admin)
  members: () => request<MembersPage>(wsUrl("/members")),
  invite: (email: string, role: MemberRole) =>
    request<InviteResult>(wsUrl("/members/invite"), { json: { email, role } }),
  resendInvite: (invite: string) =>
    request<InviteResult>(wsUrl(`/members/invite/${invite}/resend`), {
      method: "POST",
    }),
  cancelInvite: (invite: string) =>
    request<void>(wsUrl(`/members/invite/${invite}`), { method: "DELETE" }),
  setMemberRole: (user: string, role: MemberRole) =>
    request<Member>(wsUrl(`/members/${user}`), {
      method: "PUT",
      json: { role },
    }),
  removeMember: (user: string) =>
    request<void>(wsUrl(`/members/${user}`), { method: "DELETE" }),
  resetMemberPassword: (user: string) =>
    request<ResetLink>(wsUrl(`/members/${user}/reset`), { method: "POST" }),
  // Mail (admin, server mode)
  mail: () => request<MailSettings>("/api/mail"),
  saveMail: (body: MailSave) =>
    request<MailSettings>("/api/mail", { method: "PUT", json: body }),
  testMail: (to: string) => request<void>("/api/mail/test", { json: { to } }),
  // A server to sync with, signed in with email and password (desktop mode)
  addConnectionWithPassword: (
    url: string,
    email: string,
    password: string,
    name?: string,
  ) =>
    request<Connection>("/api/connections", {
      json: { url, email, password, name },
    }),
};

// Storage settings and upload sessions. An upload is `direct` (the file goes to the bucket) or `server` (the file
// goes to this server in parts). The transfer is in stores/uploads.svelte.ts.

export type StorageKind = "local" | "s3";
/** `GET /api/storage`. `cors_rule` is the JSON to paste into the bucket's CORS settings. `max_upload` is in bytes. */
export type StorageSettings = {
  kind: StorageKind;
  endpoint: string;
  region: string;
  bucket: string;
  prefix: string;
  path_style: boolean;
  access_key: string;
  secret_set: boolean;
  max_upload: number;
  cors_rule: string;
};
/** What `PUT /api/storage` takes. An absent or null `secret_key` keeps the stored one. */
export type StorageSave = Omit<
  StorageSettings,
  "secret_set" | "max_upload" | "cors_rule"
> & {
  secret_key?: string | null;
};
export type CorsResult = { applied: boolean; message: string | null };
export type StorageStatus = {
  kind: StorageKind;
  state: "idle" | "syncing" | "failed";
  pending: number;
  /** Unix ms, or null when the workspace never synced. */
  last_sync: number | null;
  message: string | null;
};

export type UploadStart = {
  name: string;
  dir?: string;
  size: number;
  direct?: boolean;
};
export type UploadSession = {
  id: string;
  mode: "direct" | "server";
  url: string;
  method: "PUT";
  headers: Record<string, string>;
  /** Bytes per part in `server` mode. Null in `direct` mode. */
  chunk: number | null;
  /** Unix ms. */
  expires: number;
};

/** The answer to a PUT. `status` is 0 when no answer came at all (a CORS or network failure). */
export type PutAnswer = { status: number; text: string };

/**
 * Sends `body` as a PUT to `url` with exactly `headers`, and reports the bytes sent as they go. Uses XMLHttpRequest for
 * the progress that fetch does not report. Rejects with an AbortError when `signal` aborts.
 */
export function putBytes(
  url: string,
  body: Blob,
  headers: Record<string, string>,
  onProgress: (loaded: number) => void,
  signal: AbortSignal,
): Promise<PutAnswer> {
  const { promise, resolve, reject } = Promise.withResolvers<PutAnswer>();
  if (signal.aborted) {
    reject(new DOMException("Upload cancelled.", "AbortError"));
    return promise;
  }
  const xhr = new XMLHttpRequest();
  const abort = (): void => xhr.abort();
  const settle = (): void => signal.removeEventListener("abort", abort);
  xhr.open("PUT", url);
  for (const [name, value] of Object.entries(headers))
    xhr.setRequestHeader(name, value);
  xhr.upload.onprogress = (event) => onProgress(event.loaded);
  xhr.onload = () => {
    settle();
    resolve({ status: xhr.status, text: xhr.responseText });
  };
  xhr.onerror = () => {
    settle();
    resolve({ status: 0, text: "" });
  };
  xhr.onabort = () => {
    settle();
    reject(new DOMException("Upload cancelled.", "AbortError"));
  };
  signal.addEventListener("abort", abort, { once: true });
  xhr.send(body);
  return promise;
}

// Plugins (docs/api.md, "Plugins"). The installation is an admin's; a workspace's plugins are switched on there.
// The type `Link` is taken by the links of Markdown, so a plugin's link is `PluginLink`.

/** What installing a version means agreeing to. */
export type PluginApproval = {
  runtime: "wasm" | "native";
  network: string[];
  files: boolean;
  scopes: string[];
  /** It asks the workspace's chat endpoint, with the workspace's key. */
  model?: boolean;
};
export type PluginManifest = {
  id: string;
  name: string;
  version: string;
  description: string;
  repository: string;
  api: number;
  otake: string;
  runtime: "wasm" | "native";
  permissions: { network: string[]; files: boolean };
  provides: {
    connector: boolean;
    tools: boolean;
    processors: string[];
    views: boolean;
  };
  auth: {
    oauth: null | {
      authorize: string;
      token: string;
      revoke: string | null;
      scopes: string[];
      params: Record<string, string>;
    };
  };
  settings: {
    key: string;
    label: string;
    secret: boolean;
    hint: string | null;
  }[];
};
/** A version installed on this Otake. `available` is a newer release found and not yet installed. */
export type InstalledPlugin = {
  manifest: PluginManifest;
  record: {
    repository: string;
    current: string;
    previous: string | null;
    approved: PluginApproval;
    listed: boolean;
    /** The marketplace it was installed from, or null when it was named by its repository. */
    marketplace?: string | null;
    automatic: boolean;
    installed: number;
    updated: number;
    /** Unix ms of the last look for a release, or null. */
    checked: number | null;
    available: null | {
      version: string;
      asks_more: boolean;
      approval: PluginApproval;
      notes: string | null;
    };
    /** Why a newer release is not offered, or why an update failed. */
    note: string | null;
    /** A version a person went back from. */
    left: string | null;
  };
  settings: {
    key: string;
    label: string;
    hint: string | null;
    secret: boolean;
    /** Whether a secret is stored. The value of a secret is never answered. */
    set: boolean;
    value: string | null;
  }[];
};
export type PluginOffer = {
  manifest: PluginManifest;
  approval: PluginApproval;
  listed: boolean;
  /** The marketplace that lists it, or null. */
  marketplace: string | null;
  notes: string | null;
};
/** A plugin as a marketplace lists it. */
export type ListedPlugin = {
  id: string;
  name: string;
  repository: string;
  /** One line. */
  description: string;
  /** A few paragraphs of plain text. */
  about: string;
  author: string;
  categories: string[];
  version: string | null;
  /** Paths in the marketplace's repository: shown through `marketplaces.picture`. */
  icon: string | null;
  screenshots: string[];
  homepage: string | null;
};
/** A repository that lists plugins. `official` is the one Otake keeps. */
export type Marketplace = {
  id: string;
  name: string;
  description: string;
  repository: string;
  official: boolean;
  /** Read with a token. The token itself is never answered. */
  private: boolean;
  /** Why its list could not be read now; what it lists is then what was read before. */
  error: string | null;
  plugins: ListedPlugin[];
};
export type PluginList = {
  otake: string;
  installed: InstalledPlugin[];
  marketplaces: Marketplace[];
};

/**
 * A folder of a plugin's store (a folder of the server or service the plugin talks to).
 * `container`: a place to open and choose from, which is not linked itself.
 */
export type PluginFolder = { id: string; name: string; container?: boolean };
export type PluginLinkState = "idle" | "syncing" | "failed" | "elsewhere";
export type PluginLink = {
  id: string;
  /** A folder of the workspace; "" is all of it. */
  folder: string;
  remote: PluginFolder;
  state: PluginLinkState;
  pending: number;
  message: string | null;
  last_sync: number | null;
};
export type PluginViewPlace = "settings" | "status" | "home" | "file" | "page";
export type WorkspacePlugin = {
  id: string;
  name: string;
  description: string;
  version: string;
  provides: PluginManifest["provides"];
  permissions: PluginManifest["permissions"];
  enabled: boolean;
  /** Folders of the workspace handed to the plugin; "" is all of it. */
  folders: string[];
  links: PluginLink[];
  tools: {
    name: string;
    description: string;
    schema: object;
    changes: boolean;
  }[];
  views: { id: string; title: string; place: PluginViewPlace }[];
  /** Why it does not run, when it is switched on and does not. */
  problem: string | null;
  auth: null | {
    ready: boolean;
    redirect_uri: string;
    account: null | { name: string; since: number };
  };
};
export type PluginViewField = {
  key: string;
  label: string;
  kind: "text" | "secret" | "select" | "toggle" | "folder";
  value: string | boolean;
  options: { value: string; label: string }[];
  hint: string | null;
};
export type PluginViewAction = {
  id: string;
  label: string;
  confirm: string | null;
  primary: boolean;
};
/** What a plugin shows: the same blocks as an agent's answer, fields to fill in and actions to run. */
export type PluginViewData = {
  title: string;
  blocks: Block[];
  fields: PluginViewField[];
  actions: PluginViewAction[];
  /** The view asks to be read again after this many seconds while it is on screen. */
  refresh?: number;
};
export type PluginActionResult = {
  message: string | null;
  view: PluginViewData | null;
};
export type PluginSignIn = { url: string; redirect_uri: string };

const pluginPath = (id: string): string => encodeURIComponent(id);

/** Plugins installed on this Otake. Admins only. */
export const plugins = {
  /** `fresh` reads the marketplaces again now, instead of what was read within the hour. */
  list: (fresh = false) =>
    request<PluginList>(`/api/plugins${qs({ fresh: fresh || undefined })}`),
  /** `marketplace` is the one the plugin was chosen from, when it was chosen from one. */
  offer: (repository: string, marketplace?: string | null) =>
    request<PluginOffer>(
      `/api/plugins/offer${qs({ repository, marketplace })}`,
    ),
  install: (
    repository: string,
    approval: PluginApproval,
    marketplace?: string | null,
  ) =>
    request<InstalledPlugin>("/api/plugins", {
      json: { repository, approval, marketplace: marketplace ?? null },
    }),
  /** A setting given as null or "" is cleared; one that is not named stays as it is. */
  save: (
    id: string,
    body: { automatic?: boolean; settings?: Record<string, string | null> },
  ) =>
    request<InstalledPlugin>(`/api/plugins/${pluginPath(id)}`, {
      method: "PUT",
      json: body,
    }),
  check: (id: string) =>
    request<InstalledPlugin>(`/api/plugins/${pluginPath(id)}/check`, {
      method: "POST",
    }),
  /** Installs the newer release. `approval` is what it asks now, when that is more than was approved. */
  update: (id: string, approval?: PluginApproval) =>
    request<InstalledPlugin>(`/api/plugins/${pluginPath(id)}/update`, {
      json: approval === undefined ? {} : { approval },
    }),
  back: (id: string) =>
    request<InstalledPlugin>(`/api/plugins/${pluginPath(id)}/back`, {
      method: "POST",
    }),
  remove: (id: string) =>
    request<void>(`/api/plugins/${pluginPath(id)}`, { method: "DELETE" }),
};

export const marketplaces = {
  /** Adds a repository that lists plugins. The token is for one that is not public; it is kept by the server. */
  add: (repository: string, token?: string) =>
    request<Marketplace>("/api/marketplaces", {
      json: { repository, token: token || null },
    }),
  remove: (id: string) =>
    request<void>(`/api/marketplaces/${encodeURIComponent(id)}`, {
      method: "DELETE",
    }),
  /** The address of an icon or a screenshot a marketplace lists, served by this server. */
  picture: (id: string, path: string) =>
    `/api/marketplaces/${encodeURIComponent(id)}/picture${qs({ path })}`,
};

/** The plugins of the workspace on screen. Listing them is open to everyone; changing them is an admin's. */
export const workspacePlugins = {
  list: () => request<{ plugins: WorkspacePlugin[] }>(wsUrl("/plugins")),
  save: (plugin: string, body: { enabled?: boolean; folders?: string[] }) =>
    request<WorkspacePlugin>(wsUrl(`/plugins/${pluginPath(plugin)}`), {
      method: "PUT",
      json: body,
    }),
  signIn: (plugin: string) =>
    request<PluginSignIn>(wsUrl(`/plugins/${pluginPath(plugin)}/signin`), {
      method: "POST",
    }),
  signOut: (plugin: string) =>
    request<void>(wsUrl(`/plugins/${pluginPath(plugin)}/signin`), {
      method: "DELETE",
    }),
  browse: (plugin: string, parent?: string) =>
    request<{ folders: PluginFolder[] }>(
      wsUrl(`/plugins/${pluginPath(plugin)}/browse${qs({ parent })}`),
    ),
  /** The folder at an address a person pasted: a link from the store's own app, or the store's id of it. */
  find: (plugin: string, address: string) =>
    request<PluginFolder>(
      wsUrl(`/plugins/${pluginPath(plugin)}/find${qs({ address })}`),
    ),
  link: (plugin: string, folder: string, remote: PluginFolder) =>
    request<Omit<PluginLink, "state" | "pending" | "message" | "last_sync">>(
      wsUrl(`/plugins/${pluginPath(plugin)}/links`),
      {
        json: { folder, remote },
      },
    ),
  unlink: (plugin: string, link: string) =>
    request<void>(
      wsUrl(`/plugins/${pluginPath(plugin)}/links/${pluginPath(link)}`),
      { method: "DELETE" },
    ),
  sync: (plugin: string) =>
    request<void>(wsUrl(`/plugins/${pluginPath(plugin)}/sync`), {
      method: "POST",
    }),
  /** `path` is the file a file view is about. */
  view: (plugin: string, view: string, path?: string) =>
    request<PluginViewData>(
      wsUrl(
        `/plugins/${pluginPath(plugin)}/views/${pluginPath(view)}${qs({ path })}`,
      ),
    ),
  action: (
    plugin: string,
    view: string,
    action: string,
    body: { values?: Record<string, string | boolean>; path?: string },
  ) =>
    request<PluginActionResult>(
      wsUrl(
        `/plugins/${pluginPath(plugin)}/views/${pluginPath(view)}/actions/${pluginPath(action)}`,
      ),
      { json: body },
    ),
};
