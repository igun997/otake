//! What a tab shows: a note, a media file, the graph.

mod editor;
mod graph;
mod media;
mod note;
mod revision;
pub use note::toggle_mode;
mod other;
pub mod picker;
pub mod reader;
pub mod setup;

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Entity, Window};

use crate::api::Kind;
use crate::workspace::{Target, Workspace};

/// The view of a tab. It lives as long as the tab is open.
pub fn build(
    target: &Target,
    workspace: &Entity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    let workspace = workspace.clone();
    match target {
        Target::Graph => cx
            .new(|cx| graph::GraphView::new(workspace, window, cx))
            .into(),
        Target::File { path, kind } => {
            let path = path.clone();
            match kind {
                Kind::Note => cx
                    .new(|cx| note::NoteView::new(path, workspace, window, cx))
                    .into(),
                Kind::Image | Kind::Audio | Kind::Video | Kind::Pdf => cx
                    .new(|cx| media::MediaView::new(path, *kind, workspace, window, cx))
                    .into(),
                Kind::Folder | Kind::Other => cx
                    .new(|cx| other::OtherView::new(path, workspace, window, cx))
                    .into(),
            }
        }
    }
}
