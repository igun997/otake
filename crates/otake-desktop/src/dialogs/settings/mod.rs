//! The settings of the workspace and of this app.
//!
//! TEMPORARY HOST (throwaway, the dialog shell of the settings replaces it at
//! merge): the four sections of this worktree, one under another, each under
//! its title.

pub mod mcp;
pub mod servers;
pub mod sync;
pub mod tokens;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window};

use crate::ui::{open_modal, section_title, stack, Modal, ModalSize};
use crate::workspace::Workspace;

/// Open the settings, on the section with the id `section` (as in the web
/// UI: `sec-engine`, `sec-sync`, ...) when one is given.
pub fn open(
    workspace: &Entity<Workspace>,
    _section: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) {
    let body = cx.new(|cx| Host::new(workspace.clone(), window, cx));
    open_modal(
        window,
        cx,
        Modal::new("Settings").size(ModalSize::Settings).body(body),
    );
}

/// The temporary host: the four sections of this worktree.
struct Host {
    sync: Entity<sync::SyncSection>,
    servers: Entity<servers::ServersSection>,
    tokens: Entity<tokens::TokensSection>,
    mcp: Entity<mcp::McpSection>,
}

impl Host {
    fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Host {
        Host {
            sync: cx.new(|cx| sync::SyncSection::new(workspace.clone(), window, cx)),
            servers: cx.new(|cx| servers::ServersSection::new(workspace.clone(), window, cx)),
            tokens: cx.new(|cx| tokens::TokensSection::new(workspace.clone(), window, cx)),
            mcp: cx.new(|cx| mcp::McpSection::new(workspace.clone(), window, cx)),
        }
    }
}

impl Render for Host {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        stack()
            .child(section_title("Sync", cx))
            .child(self.sync.clone())
            .child(section_title("Servers", cx))
            .child(self.servers.clone())
            .child(section_title("Access tokens", cx))
            .child(self.tokens.clone())
            .child(section_title("AI agents (MCP)", cx))
            .child(self.mcp.clone())
    }
}
