// Typed client for the Otake HTTP API (docs/api.md). The only module that calls fetch.

export type VaultInfo = { name: string; path: string };
export type RecentVault = { name: string; path: string; last_opened: number; exists: boolean };
export type AppInfo = {
  version: string;
  vault: VaultInfo | null;
  recent: RecentVault[];
  vault_locked: boolean;
  home: string;
};

export type FsDir = { name: string; path: string; is_vault: boolean };
export type FsListing = { path: string; parent: string | null; dirs: FsDir[] };

export type MediaMode = 'reference' | 'advanced';
export type Settings = {
  setup_done: boolean;
  adapter: {
    kind: 'uteke' | 'builtin';
    uteke: {
      mode: 'managed' | 'external';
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
  llm: {
    /** Fields the server's environment fixes: read only, shown disabled, and PUT ignores them. */
    overridden: ('base_url' | 'api_key' | 'model')[];
    base_url: string;
    api_key_set: boolean;
    api_key?: string | null;
    model: string;
    audio_strategy: 'chat' | 'transcription';
    transcription_model: string;
    video_strategy: 'frames' | 'video_url';
    video_frames: number;
    max_file_mb: number;
    language: string;
  };
  daily: { folder: string; format: string };
  attachments: { folder: string };
};

export type Status = {
  adapter: {
    kind: 'uteke' | 'builtin';
    mode: 'managed' | 'external' | null;
    state: 'ready' | 'starting' | 'unavailable';
    message: string;
    version: string | null;
    semantic: boolean;
    similar: boolean;
  };
  index: { total: number; indexed: number; pending: number; failed: number; running: boolean };
  media: { queued: number; processing: string | null; failed: number };
  ffmpeg: boolean;
};

export type UtekeProbe = {
  found: boolean;
  path: string | null;
  version: string | null;
  ok: boolean;
  min_version: string;
  source: 'settings' | 'otake' | 'path' | null;
  installable: boolean;
  pinned_version: string;
};

export type Kind = 'folder' | 'note' | 'image' | 'pdf' | 'audio' | 'video' | 'other';
export type Entry = { path: string; name: string; kind: Kind; size: number; mtime: number };

export type Link = {
  target: string;
  display: string | null;
  embed: boolean;
  line: number;
  resolved: string | null;
  kind: Kind | null;
};
export type Backlink = { path: string; title: string; line: number; context: string; embed: boolean };
export type MediaState = {
  mode: 'reference' | 'advanced' | 'text';
  status: 'reference' | 'queued' | 'processing' | 'done' | 'failed';
  text: string | null;
  error: string | null;
  model: string | null;
  processed_at: number | null;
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
};

export type NoteResponse = { path: string; content: string; mtime: number; meta: FileMeta };
export type SavedNote = { mtime: number; meta: FileMeta };
export type MoveResult = { entry: Entry; updated_notes: number };
export type Resolved = { path: string; kind: Kind } | null;
export type ResolveResponse = { resolved: Record<string, Resolved> };
export type Hit = { path: string; title: string; kind: Kind; snippet: string; heading: string; score: number };
export type SearchMode = 'hybrid' | 'semantic' | 'fts';
export type SearchResponse = { hits: Hit[]; mode: string; adapter: string; degraded: boolean };
export type TagCount = { tag: string; count: number };
export type TagNote = { path: string; title: string };
export type GraphNode = { id: string; title: string; kind: Kind; exists: boolean };
export type GraphEdge = { source: string; target: string; embed: boolean };
export type GraphResponse = { nodes: GraphNode[]; edges: GraphEdge[] };
export type LlmTest = { ok: boolean; model: string; message: string };
export type DailyResponse = { path: string; created: boolean };

export type SessionInfo = { authenticated: boolean; version: string };

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.code = code;
  }
}

let unauthorizedHandler: (() => void) | null = null;

/** Called once when any authenticated route answers 401. */
export function onUnauthorized(handler: () => void): void {
  unauthorizedHandler = handler;
}

type RequestOptions = {
  method?: 'GET' | 'POST' | 'PUT' | 'DELETE';
  json?: unknown;
  raw?: Blob;
  rawType?: string;
  /** Login answers 401 for a wrong token; that is not a session expiry. */
  expectAuth?: boolean;
};

async function request<T>(url: string, opts: RequestOptions = {}): Promise<T> {
  const headers: Record<string, string> = {};
  let body: BodyInit | undefined;
  if (opts.json !== undefined) {
    headers['Content-Type'] = 'application/json';
    body = JSON.stringify(opts.json);
  } else if (opts.raw) {
    headers['Content-Type'] = opts.rawType ?? 'application/octet-stream';
    body = opts.raw;
  }

  const res = await fetch(url, {
    method: opts.method ?? (body === undefined ? 'GET' : 'POST'),
    headers,
    body,
    credentials: 'same-origin',
  });

  if (!res.ok) {
    let code = 'internal';
    let message = `Request failed (${res.status})`;
    try {
      const data = (await res.json()) as { error?: string; message?: string };
      if (data.error) code = data.error;
      if (data.message) message = data.message;
    } catch {
      // Non-JSON error body: keep the generic message.
    }
    if (res.status === 401 && !opts.expectAuth) unauthorizedHandler?.();
    throw new ApiError(res.status, code, message);
  }

  if (res.status === 204) return undefined as T;
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

function qs(params: Record<string, string | number | boolean | undefined | null>): string {
  const parts: string[] = [];
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null) continue;
    parts.push(`${encodeURIComponent(key)}=${encodeURIComponent(String(value))}`);
  }
  return parts.length ? `?${parts.join('&')}` : '';
}

export const api = {
  eventsUrl: '/api/events',

  // Session and app
  session: () => request<SessionInfo>('/api/session'),
  login: (token: string) => request<void>('/api/login', { json: { token }, expectAuth: true }),
  logout: () => request<void>('/api/logout', { method: 'POST' }),
  app: () => request<AppInfo>('/api/app'),
  fs: (path?: string) => request<FsListing>(`/api/fs${qs({ path })}`),
  createVault: (parent: string, name: string) =>
    request<VaultInfo>('/api/vault/create', { json: { parent, name } }),
  openVault: (path: string) => request<VaultInfo>('/api/vault/open', { json: { path } }),
  closeVault: () => request<void>('/api/vault/close', { method: 'POST' }),
  removeRecent: (path: string) => request<void>(`/api/recent${qs({ path })}`, { method: 'DELETE' }),

  // Settings
  settings: () => request<Settings>('/api/settings'),
  saveSettings: (settings: Settings) => request<Settings>('/api/settings', { method: 'PUT', json: settings }),
  testLlm: (body?: { base_url?: string; api_key?: string; model?: string }) =>
    request<LlmTest>('/api/llm/test', { json: body ?? {} }),

  // Status and adapter
  status: () => request<Status>('/api/status'),
  utekeProbe: () => request<UtekeProbe>('/api/adapter/uteke/probe'),
  utekeInstall: () => request<UtekeProbe>('/api/adapter/uteke/install', { method: 'POST' }),
  reindex: (full: boolean) => request<void>('/api/reindex', { json: { full } }),

  // Files
  tree: () => request<{ name: string; entries: Entry[] }>('/api/tree'),
  note: (path: string) => request<NoteResponse>(`/api/note${qs({ path })}`),
  saveNote: (path: string, content: string, baseMtime?: number) =>
    request<SavedNote>(`/api/note${qs({ path })}`, {
      method: 'PUT',
      json: baseMtime === undefined ? { content } : { content, base_mtime: baseMtime },
    }),
  createNote: (path: string, content?: string) =>
    request<Entry>('/api/note', { json: content === undefined ? { path } : { path, content } }),
  createFolder: (path: string) => request<Entry>('/api/folder', { json: { path } }),
  move: (from: string, to: string) => request<MoveResult>('/api/move', { json: { from, to } }),
  deleteEntry: (path: string) => request<void>(`/api/entry${qs({ path })}`, { method: 'DELETE' }),
  upload: (file: File, opts: { dir?: string; name?: string } = {}) =>
    request<Entry>(`/api/upload${qs({ dir: opts.dir, name: opts.name ?? file.name })}`, {
      raw: file,
      rawType: file.type || 'application/octet-stream',
    }),
  rawUrl: (path: string) => `/api/raw${qs({ path })}`,
  meta: (path: string) => request<FileMeta>(`/api/meta${qs({ path })}`),
  resolve: (from: string, links: string[]) =>
    request<ResolveResponse>('/api/resolve', { json: { from, links } }),
  processMedia: (path: string) => request<void>('/api/media/process', { json: { path } }),
  daily: () => request<DailyResponse>('/api/daily', { method: 'POST' }),

  // Knowledge
  search: (q: string, mode: SearchMode, limit = 20) =>
    request<SearchResponse>(`/api/search${qs({ q, mode, limit })}`),
  similar: (path: string, limit = 8) => request<{ hits: Hit[] }>(`/api/similar${qs({ path, limit })}`),
  tags: () => request<TagCount[]>('/api/tags'),
  tag: (name: string) => request<TagNote[]>(`/api/tag${qs({ name })}`),
  graph: () => request<GraphResponse>('/api/graph'),
};
