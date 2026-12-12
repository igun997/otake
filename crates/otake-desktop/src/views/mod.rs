//! What a tab shows: a note, a media file, the graph.

mod editor;
mod folder;
pub mod graph;
pub mod home;
mod media;
mod note;
mod revision;
pub use note::toggle_mode;
mod other;
pub mod picker;
pub mod reader;
mod schedules;
pub mod setup;
mod tasks;

use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Entity, Window};

use crate::agent::Agent;
use crate::api::Kind;
use crate::plugins::{self, ViewPick};
use crate::shell::room;
use crate::workspace::{Target, Workspace};

/// The view of a tab. It lives as long as the tab is open.
pub fn build(
    target: &Target,
    workspace: &Entity<Workspace>,
    agent: &Entity<Agent>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    let workspace = workspace.clone();
    match target {
        Target::Home => cx
            .new(|cx| home::HomeView::new(workspace, agent.clone(), window, cx))
            .into(),
        Target::Agent => cx
            .new(|cx| room::Room::new(agent.clone(), workspace, room::Place::Page, window, cx))
            .into(),
        Target::Tasks => cx
            .new(|cx| tasks::TasksView::new(workspace, agent.clone(), cx))
            .into(),
        Target::Schedules => cx
            .new(|cx| schedules::SchedulesView::new(workspace, agent.clone(), window, cx))
            .into(),
        Target::Folder { path, .. } => cx
            .new(|cx| folder::FolderView::new(path.clone(), workspace, agent.clone(), cx))
            .into(),
        Target::Graph => cx
            .new(|cx| graph::GraphView::new(workspace, None, window, cx))
            .into(),
        Target::Plugin {
            plugin,
            view,
            title,
            ..
        } => cx
            .new(|cx| {
                let pick = ViewPick {
                    plugin: plugin.clone(),
                    view: view.clone(),
                    title: title.to_string(),
                    path: None,
                };
                plugins::PluginView::new(workspace, pick, plugins::Shape::Page, window, cx)
            })
            .into(),
        Target::File { path, kind } => {
            let path = path.clone();
            match kind {
                Kind::Note => cx
                    .new(|cx| note::NoteView::new(path, workspace, window, cx))
                    .into(),
                Kind::Image | Kind::Audio | Kind::Video | Kind::Pdf | Kind::Document => cx
                    .new(|cx| media::MediaView::new(path, *kind, workspace, window, cx))
                    .into(),
                Kind::Folder | Kind::Other => cx
                    .new(|cx| other::OtherView::new(path, workspace, window, cx))
                    .into(),
            }
        }
    }
}
