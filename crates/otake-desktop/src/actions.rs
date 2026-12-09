//! What can be asked of the window from anywhere: a key, a menu row, the
//! command palette. The frame of the workspace on screen answers them.

use gpui_kit::{actions, App, KeyBinding};

actions!(
    otake,
    [
        /// Search the workspace.
        OpenSearch,
        /// Go to a file by name.
        OpenQuickSwitcher,
        OpenCommandPalette,
        OpenTags,
        OpenSettings,
        /// Show the list of workspaces.
        SwitchWorkspace,
        NewWorkspace,
        /// Open a folder on this computer as a workspace.
        OpenFolder,
        /// Clone a workspace from a server.
        CloneWorkspace,
        NewNote,
        NewFolder,
        OpenToday,
        OpenGraph,
        /// Show the home screen: the briefing of the workspace.
        OpenHome,
        /// Put the keys in the command line at the foot of the page.
        FocusCommand,
        ToggleSidebar,
        ToggleDetails,
        /// Switch the note on screen between reading and editing.
        ToggleMode,
        CloseTab,
        NextTab,
        PreviousTab,
        Reindex,
        /// Re-index the workspace from scratch.
        ReindexFull,
        /// Select all the text of the note on screen.
        SelectAll,
        Quit,
    ]
);

/// A key with the main modifier: Ctrl, or Cmd on a Mac.
macro_rules! main_key {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// The keys of the app, the same as in the web UI.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(main_key!("k"), OpenSearch, None),
        KeyBinding::new(main_key!("o"), OpenQuickSwitcher, None),
        KeyBinding::new(main_key!("p"), OpenCommandPalette, None),
        KeyBinding::new(main_key!("e"), ToggleMode, None),
        KeyBinding::new(main_key!("j"), FocusCommand, None),
        KeyBinding::new(main_key!("w"), CloseTab, None),
        KeyBinding::new(main_key!("q"), Quit, None),
        KeyBinding::new(main_key!("a"), SelectAll, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
    ]);
}
