//! One open workspace as the window knows it: its files, its state, its
//! tabs. Views read it and subscribe to [`Changed`]; they never talk to
//! each other.

use std::collections::HashSet;

use gpui_kit::{App, AsyncApp, Context, EventEmitter, SharedString, Task, WeakEntity};

use crate::api::{
    Api, ApiError, Entry, Kind, Live, RemoteStatus, Revision, Settings, Status, ViewPlace,
    WorkspaceInfo, WorkspacePlugin,
};
use crate::app::Otake;
use crate::docs::Docs;
use crate::paths::{self, TreeRow};
use crate::plugins::first_text;
use crate::prefs::SavedTab;

/// The key of the graph's tab. No file has this path.
pub const GRAPH_KEY: &str = "\u{0}graph";

/// The key of the home tab. No file and no folder has this path.
pub const HOME_KEY: &str = "\u{0}home";
/// The key of the agent's page. No file and no folder has this path.
pub const AGENT_KEY: &str = "\u{0}agent";
/// The keys of the pages of tasks and of schedules.
pub const TASKS_KEY: &str = "\u{0}tasks";
pub const SCHEDULES_KEY: &str = "\u{0}schedules";
/// The prefix of a folder page's key, before the folder's path.
pub const FOLDER_KEY: &str = "\u{0}folder:";
/// The prefix of a plugin page's key, before the plugin's id and the view's id.
pub const PLUGIN_KEY: &str = "\u{0}plugin:";

/// A row of the file tree to show and, with `rename`, to rename in place.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeRequest {
    pub path: String,
    pub rename: bool,
}

/// What a tab shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    File {
        path: String,
        kind: Kind,
    },
    Graph,
    Home,
    /// The agent's own page: the conversation in the page column.
    Agent,
    /// What the agent does, did and is going to do, by status.
    Tasks,
    /// The requests the agent runs by itself, as a calendar and as a list.
    Schedules,
    /// A folder's page. `key` is what tells the tab apart, see [`Target::folder`].
    Folder {
        path: String,
        key: String,
    },
    /// A page of a plugin's view. `key` is what tells the tab apart, see [`Target::plugin`].
    Plugin {
        plugin: String,
        view: String,
        title: SharedString,
        key: String,
    },
}

impl Target {
    /// A folder's page. Its key has a prefix no file path has.
    pub fn folder(path: &str) -> Target {
        Target::Folder {
            path: path.to_owned(),
            key: format!("{FOLDER_KEY}{path}"),
        }
    }

    /// A page of a plugin's view.
    pub fn plugin(plugin: &str, view: &str, title: &str) -> Target {
        Target::Plugin {
            plugin: plugin.to_owned(),
            view: view.to_owned(),
            title: title.to_owned().into(),
            key: format!("{PLUGIN_KEY}{plugin}/{view}"),
        }
    }

    /// What tells this tab from the others: the path, or the key of a view that is not a file.
    pub fn key(&self) -> &str {
        match self {
            Target::File { path, .. } => path,
            Target::Graph => GRAPH_KEY,
            Target::Home => HOME_KEY,
            Target::Agent => AGENT_KEY,
            Target::Tasks => TASKS_KEY,
            Target::Schedules => SCHEDULES_KEY,
            Target::Folder { key, .. } => key,
            Target::Plugin { key, .. } => key,
        }
    }

    /// The path of the file this tab shows. A folder's page is not a file.
    pub fn path(&self) -> Option<&str> {
        match self {
            Target::File { path, .. } => Some(path),
            Target::Graph
            | Target::Home
            | Target::Agent
            | Target::Tasks
            | Target::Schedules
            | Target::Folder { .. }
            | Target::Plugin { .. } => None,
        }
    }

    /// The path of the folder this tab shows.
    pub fn folder_path(&self) -> Option<&str> {
        match self {
            Target::Folder { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn title(&self) -> SharedString {
        match self {
            Target::File { path, kind } => paths::entry_name(paths::basename(path), *kind)
                .to_owned()
                .into(),
            Target::Graph => "Graph view".into(),
            Target::Home => "Home".into(),
            Target::Agent => "Agent".into(),
            Target::Tasks => "Tasks".into(),
            Target::Schedules => "Schedules".into(),
            Target::Folder { path, .. } => paths::basename(path).to_owned().into(),
            Target::Plugin { title, .. } => title.clone(),
        }
    }
}

/// A saved state of a note, open in its reading view in place of the note.
#[derive(Debug, Clone, PartialEq)]
pub struct Viewing {
    pub path: String,
    pub revision: Revision,
    pub content: String,
}

/// Something about the workspace changed. Views that show it look again.
#[derive(Debug, Clone, PartialEq)]
pub enum Changed {
    /// Files were added, removed or renamed.
    Tree,
    /// The content of a file changed, here or elsewhere.
    File {
        path: String,
        mtime: i64,
    },
    /// Backlinks, generated text, minutes or the history of a file changed.
    Meta {
        path: String,
    },
    /// The revision viewer of a note opened, closed or changed what it marks.
    Viewer,
    /// Engine, index or media queue state.
    Status,
    /// The link to a server.
    Remote,
    /// The plugins of the workspace, or the status lines they show, changed.
    Plugins,
    Settings,
    /// The open tabs or the active one.
    Tabs,
    /// A file or folder moved: what was at `from` is at `to`.
    Moved {
        from: String,
        to: String,
    },
    /// A line of a file should be brought into view (outline, backlink).
    Reveal {
        path: String,
        line: u32,
    },
    /// Something asked of the workspace did not work: what to tell the
    /// user.
    Failed {
        message: SharedString,
    },
    /// The agent of the workspace changed a run: a step, its end, a plan applied, a pin.
    Agent {
        run: String,
    },
}

pub struct Workspace {
    pub info: WorkspaceInfo,
    pub entries: Vec<Entry>,
    pub status: Option<Status>,
    pub remote: Option<RemoteStatus>,
    pub settings: Option<Settings>,
    /// Why the workspace could not be read, when it could not.
    pub error: Option<SharedString>,
    pub tabs: Vec<Target>,
    active: Option<String>,
    expanded: HashSet<String>,
    /// The tabs of the last run, until the first file list says which of
    /// them still exist.
    restore: Option<(Vec<SavedTab>, Option<String>)>,
    pub(crate) api: Api,
    _changes: Task<()>,
    /// The notes open in this workspace, with their unsaved text.
    pub docs: Docs,
    /// Whether the file list has come in at least once.
    pub loaded: bool,
    /// A row the file tree shows, and renames, the next time it draws.
    pub tree_request: Option<TreeRequest>,
    /// The saved state of a note the reading view shows instead of the note.
    pub revision: Option<Viewing>,
    /// Whether the saved state marks what differs from the note.
    pub show_changes: bool,
    /// The plugins of the workspace: which are on, their links and their views.
    pub plugins: Vec<WorkspacePlugin>,
    /// The first line of each status view of a plugin that is on, in the order of the plugins.
    pub plugin_lines: Vec<String>,
}

impl EventEmitter<Changed> for Workspace {}

impl Workspace {
    pub fn new(info: WorkspaceInfo, cx: &mut Context<Self>) -> Workspace {
        let otake = cx.global::<Otake>();
        let api = otake.api.clone();
        let saved = otake
            .prefs
            .workspaces
            .get(&info.id)
            .cloned()
            .unwrap_or_default();

        let mut changes = api.changes(Some(&info.id));
        let listening = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Some(change) = changes.recv().await {
                if this.update(cx, |this, cx| this.heard(change, cx)).is_err() {
                    break;
                }
            }
        });

        let mut workspace = Workspace {
            info,
            entries: Vec::new(),
            status: None,
            remote: None,
            settings: None,
            error: None,
            tabs: Vec::new(),
            active: None,
            expanded: saved.expanded.into_iter().collect(),
            restore: Some((saved.tabs, saved.active)),
            api,
            _changes: listening,
            docs: Docs::default(),
            loaded: false,
            tree_request: None,
            revision: None,
            show_changes: false,
            plugins: Vec::new(),
            plugin_lines: Vec::new(),
        };
        workspace.load_settings(cx);
        workspace.load_tree(cx);
        workspace.load_status(cx);
        workspace.load_remote(cx);
        workspace.load_plugins(cx);
        workspace
    }

    pub fn id(&self) -> &str {
        &self.info.id
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    // ----- what the server says ---------------------------------------------

    fn heard(&mut self, change: Live, cx: &mut Context<Self>) {
        match change {
            Live::Tree => self.load_tree(cx),
            Live::Status => self.load_status(cx),
            Live::Plugins => self.load_plugins(cx),
            Live::Remote => self.load_remote(cx),
            Live::Settings => self.load_settings(cx),
            Live::File { path, mtime } => {
                self.doc_disk_changed(&path, mtime, cx);
                cx.emit(Changed::File { path, mtime });
            }
            Live::Meta { path } => cx.emit(Changed::Meta { path }),
            Live::Agent { run } => cx.emit(Changed::Agent { run }),
            Live::Reconnected => {
                self.load_tree(cx);
                self.load_status(cx);
                self.load_remote(cx);
                self.load_settings(cx);
                self.load_plugins(cx);
            }
            Live::Workspaces | Live::Requirements => {}
        }
    }

    /// Run a call and hand its answer to `then` on the main thread.
    fn fetch<T: 'static>(
        &self,
        call: crate::api::Call<T>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<T, ApiError>, &mut Context<Self>) + 'static,
    ) {
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| then(this, answer, cx)).ok();
        })
        .detach();
    }

    pub fn load_tree(&mut self, cx: &mut Context<Self>) {
        self.fetch(self.api.tree(self.id()), cx, |this, answer, cx| {
            match answer {
                Ok(tree) => {
                    this.entries = tree.entries;
                    this.error = None;
                    this.loaded = true;
                    this.info.name = tree.name;
                    this.reconcile_tabs(cx);
                }
                Err(e) => this.error = Some(e.message.into()),
            }
            cx.emit(Changed::Tree);
            cx.notify();
        });
    }

    pub fn load_status(&mut self, cx: &mut Context<Self>) {
        self.fetch(self.api.status(self.id()), cx, |this, answer, cx| {
            if let Ok(status) = answer {
                this.status = Some(status);
                cx.emit(Changed::Status);
                cx.notify();
            }
        });
    }

    pub fn load_remote(&mut self, cx: &mut Context<Self>) {
        self.fetch(self.api.remote(self.id()), cx, |this, answer, cx| {
            if let Ok(remote) = answer {
                this.remote = Some(remote);
                cx.emit(Changed::Remote);
                cx.notify();
            }
        });
    }

    pub fn load_settings(&mut self, cx: &mut Context<Self>) {
        self.fetch(self.api.settings(self.id()), cx, |this, answer, cx| {
            if let Ok(settings) = answer {
                this.set_settings(settings, cx);
            }
        });
    }

    /// The settings as the server just answered them.
    pub fn set_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        self.settings = Some(settings);
        cx.emit(Changed::Settings);
        cx.notify();
    }

    /// The plugins of the workspace as the server has them. Their status views are read too.
    pub fn load_plugins(&mut self, cx: &mut Context<Self>) {
        self.fetch(
            self.api.workspace_plugins(self.id()),
            cx,
            |this, answer, cx| {
                if let Ok(list) = answer {
                    this.plugins = list.plugins;
                    cx.emit(Changed::Plugins);
                    cx.notify();
                    this.load_plugin_lines(cx);
                }
            },
        );
    }

    /// Reads the status views of the plugins that are on: the line each one shows.
    fn load_plugin_lines(&self, cx: &mut Context<Self>) {
        let mut calls = Vec::new();
        for plugin in self.plugins.iter().filter(|plugin| plugin.enabled) {
            for view in plugin
                .views
                .iter()
                .filter(|view| view.place == ViewPlace::Status)
            {
                calls.push(self.api.plugin_view(self.id(), &plugin.id, &view.id, None));
            }
        }
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut lines = Vec::new();
            for call in calls {
                if let Some(text) = call.await.ok().and_then(|view| first_text(&view.blocks)) {
                    lines.push(text);
                }
            }
            this.update(cx, |this, cx| {
                this.plugin_lines = lines;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ----- files ----------------------------------------------------------------

    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }

    pub fn kind_of(&self, path: &str) -> Option<Kind> {
        self.entry(path).map(|entry| entry.kind)
    }

    pub fn is_expanded(&self, path: &str) -> bool {
        self.expanded.contains(path)
    }

    /// The visible rows of the file tree.
    pub fn tree_rows(&self) -> Vec<TreeRow> {
        paths::tree_rows(&self.entries, &|path| self.expanded.contains(path))
    }

    pub fn toggle_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        }
        self.remember(cx);
        cx.notify();
    }

    /// Open every folder above `path`, so that its row is in the tree.
    pub fn reveal(&mut self, path: &str, cx: &mut Context<Self>) {
        let mut dir = paths::dirname(path);
        while !dir.is_empty() {
            self.expanded.insert(dir.to_owned());
            dir = paths::dirname(dir);
        }
        self.remember(cx);
        cx.notify();
    }

    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded.clear();
        self.remember(cx);
        cx.notify();
    }

    // ----- tabs -----------------------------------------------------------------

    pub fn active(&self) -> Option<&Target> {
        let key = self.active.as_deref()?;
        self.tabs.iter().find(|tab| tab.key() == key)
    }

    pub fn active_key(&self) -> Option<&str> {
        self.active.as_deref()
    }

    /// Open a file of the workspace in a tab, or go to its tab.
    pub fn open_path(&mut self, path: &str, cx: &mut Context<Self>) {
        match self.kind_of(path) {
            Some(Kind::Folder) => {
                if !self.is_expanded(path) {
                    self.toggle_folder(path, cx);
                }
            }
            Some(kind) => self.open(
                Target::File {
                    path: path.to_owned(),
                    kind,
                },
                cx,
            ),
            None => {}
        }
    }

    pub fn open_graph(&mut self, cx: &mut Context<Self>) {
        self.open(Target::Graph, cx);
    }

    pub fn open_home(&mut self, cx: &mut Context<Self>) {
        self.open(Target::Home, cx);
    }

    pub fn open_agent(&mut self, cx: &mut Context<Self>) {
        self.open(Target::Agent, cx);
    }

    pub fn open_tasks(&mut self, cx: &mut Context<Self>) {
        self.open(Target::Tasks, cx);
    }

    pub fn open_schedules(&mut self, cx: &mut Context<Self>) {
        self.open(Target::Schedules, cx);
    }

    /// Opens a folder's page in a tab, or goes to its tab.
    pub fn open_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        self.open(Target::folder(path), cx);
    }

    /// Opens a plugin's page in a tab, or goes to its tab.
    pub fn open_plugin_page(
        &mut self,
        plugin: &str,
        view: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        self.open(Target::plugin(plugin, view, title), cx);
    }

    pub fn open(&mut self, target: Target, cx: &mut Context<Self>) {
        let key = target.key().to_owned();
        if !self.tabs.iter().any(|tab| tab.key() == key) {
            self.tabs.push(target);
        }
        self.active = Some(key);
        self.tabs_changed(cx);
    }

    pub fn activate(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.tabs.iter().any(|tab| tab.key() == key) && self.active.as_deref() != Some(key) {
            self.active = Some(key.to_owned());
            self.tabs_changed(cx);
        }
    }

    /// Close a tab. When it was the active one, its right neighbour takes
    /// over, else its left one.
    pub fn close(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.key() == key) else {
            return;
        };
        let removed = self.tabs.remove(index);
        if self.active.as_deref() == Some(key) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|left| self.tabs.get(left)))
                .map(|tab| tab.key().to_owned());
        }
        // A note stays open, with its unsaved text, while a tab shows it.
        if let Some(path) = removed.path() {
            if !self.tabs.iter().any(|tab| tab.path() == Some(path)) {
                let path = path.to_owned();
                self.release_doc(&path, cx);
            }
        }
        self.tabs_changed(cx);
    }

    pub fn close_active(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.active.clone() {
            self.close(&key, cx);
        }
    }

    /// A file or folder was renamed or moved by this window: its tabs and
    /// open folders follow it. The file list follows by itself.
    pub fn moved(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            match tab {
                Target::File { path, .. } => *path = paths::remap(path, from, to),
                Target::Folder { path, key } => {
                    *path = paths::remap(path, from, to);
                    *key = format!("{FOLDER_KEY}{path}");
                }
                Target::Graph
                | Target::Home
                | Target::Agent
                | Target::Tasks
                | Target::Schedules
                | Target::Plugin { .. } => {}
            }
        }
        if let Some(active) = &mut self.active {
            if let Some(folder) = active.strip_prefix(FOLDER_KEY) {
                *active = format!("{FOLDER_KEY}{}", paths::remap(folder, from, to));
            } else if !active.starts_with('\u{0}') {
                // Every key that is not a file's path starts so.
                *active = paths::remap(active, from, to);
            }
        }
        self.expanded = self
            .expanded
            .iter()
            .map(|path| paths::remap(path, from, to))
            .collect();
        cx.emit(Changed::Moved {
            from: from.to_owned(),
            to: to.to_owned(),
        });
        self.doc_moved(from, to, cx);
        self.tabs_changed(cx);
    }

    fn tabs_changed(&mut self, cx: &mut Context<Self>) {
        self.remember(cx);
        self.leave_revision(cx);
        cx.emit(Changed::Tabs);
        cx.notify();
    }

    /// Opens a saved state of a note in its reading view.
    pub fn view_revision(&mut self, viewing: Viewing, cx: &mut Context<Self>) {
        self.revision = Some(viewing);
        self.show_changes = false;
        cx.emit(Changed::Viewer);
        cx.notify();
    }

    /// Shows the note again. Nothing is closed when no saved state is open.
    pub fn close_revision(&mut self, cx: &mut Context<Self>) {
        if self.revision.take().is_none() {
            return;
        }
        self.show_changes = false;
        cx.emit(Changed::Viewer);
        cx.notify();
    }

    pub fn toggle_changes(&mut self, cx: &mut Context<Self>) {
        self.show_changes = !self.show_changes;
        cx.emit(Changed::Viewer);
        cx.notify();
    }

    /// The saved states of a file changed here: the views that list them look again.
    pub fn history_changed(&mut self, path: &str, cx: &mut Context<Self>) {
        cx.emit(Changed::Meta {
            path: path.to_owned(),
        });
    }

    /// A saved state stays open only while its note is the active tab.
    fn leave_revision(&mut self, cx: &mut Context<Self>) {
        let on_screen = match &self.revision {
            Some(viewing) => self.active().and_then(Target::path) == Some(viewing.path.as_str()),
            None => return,
        };
        if !on_screen {
            self.close_revision(cx);
        }
    }

    /// After a new file list: bring back the tabs of the last run once, and
    /// close the tabs of files that are gone.
    fn reconcile_tabs(&mut self, cx: &mut Context<Self>) {
        if let Some((saved, active)) = self.restore.take() {
            for tab in saved {
                let target = if tab.graph {
                    Target::Graph
                } else if tab.home {
                    Target::Home
                } else if tab.agent {
                    Target::Agent
                } else if tab.tasks {
                    Target::Tasks
                } else if tab.schedules {
                    Target::Schedules
                } else if tab.folder {
                    match self.kind_of(&tab.path) {
                        Some(Kind::Folder) => Target::folder(&tab.path),
                        _ => continue,
                    }
                } else {
                    match self.kind_of(&tab.path) {
                        Some(kind) if kind != Kind::Folder => Target::File {
                            path: tab.path,
                            kind,
                        },
                        _ => continue,
                    }
                };
                if !self.tabs.iter().any(|open| open.key() == target.key()) {
                    self.tabs.push(target);
                }
            }
            self.active = active
                .filter(|key| self.tabs.iter().any(|tab| tab.key() == key))
                .or_else(|| self.tabs.last().map(|tab| tab.key().to_owned()));
            self.tabs_changed(cx);
            return;
        }
        let gone: Vec<String> = self
            .tabs
            .iter()
            .filter(|tab| match tab {
                Target::File { path, .. } => {
                    self.entry(path).is_none() && !self.docs.dirty(path, cx)
                }
                Target::Folder { path, .. } => self.kind_of(path) != Some(Kind::Folder),
                Target::Graph
                | Target::Home
                | Target::Agent
                | Target::Tasks
                | Target::Schedules
                | Target::Plugin { .. } => false,
            })
            .map(|tab| tab.key().to_owned())
            .collect();
        for key in gone {
            self.close(&key, cx);
        }
    }

    fn remember(&self, cx: &mut App) {
        let id = self.info.id.clone();
        let tabs = self
            .tabs
            .iter()
            .filter(|tab| !matches!(tab, Target::Plugin { .. }))
            .map(|tab| SavedTab {
                path: tab
                    .path()
                    .or(tab.folder_path())
                    .unwrap_or_default()
                    .to_owned(),
                graph: matches!(tab, Target::Graph),
                home: matches!(tab, Target::Home),
                agent: matches!(tab, Target::Agent),
                tasks: matches!(tab, Target::Tasks),
                schedules: matches!(tab, Target::Schedules),
                folder: tab.folder_path().is_some(),
            })
            .collect();
        let mut expanded: Vec<String> = self.expanded.iter().cloned().collect();
        expanded.sort();
        let active = self.active.clone();
        let otake = cx.global_mut::<Otake>();
        let saved = otake.prefs.workspace(&id);
        saved.tabs = tabs;
        saved.active = active;
        saved.expanded = expanded;
        otake.prefs.save();
    }
    /// Make the note an unresolved link names, at the root of the workspace,
    /// and open it. If it exists by now, it is only opened.
    pub fn create_linked_note(&mut self, target: &str, cx: &mut Context<Self>) {
        let base = target.split('#').next().unwrap_or_default().trim();
        if base.is_empty() {
            return;
        }
        let path = if base.to_lowercase().ends_with(".md") {
            base.to_owned()
        } else {
            format!("{base}.md")
        };
        if self.entry(&path).is_some() {
            self.open_path(&path, cx);
            return;
        }
        let call = self.api.create_note(self.id(), &path, Some(""));
        self.fetch(call, cx, move |this, answer, cx| match answer {
            Ok(_) => {
                this.open(
                    Target::File {
                        path,
                        kind: Kind::Note,
                    },
                    cx,
                );
                this.load_tree(cx);
            }
            Err(e) => cx.emit(Changed::Failed {
                message: e.message.into(),
            }),
        });
    }

    /// Open `path` and bring `line` of its source (from 0) into view.
    pub fn reveal_line(&mut self, path: &str, line: u32, cx: &mut Context<Self>) {
        self.open_path(path, cx);
        cx.emit(Changed::Reveal {
            path: path.to_owned(),
            line,
        });
    }
}
