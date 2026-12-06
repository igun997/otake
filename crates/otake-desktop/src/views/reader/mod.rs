//! A note as it reads: the rendered Markdown of one note.

use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, EventEmitter, SharedString, Window};

use crate::workspace::Workspace;

/// What the reader asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum ReaderEvent {
    /// A link to a file of the workspace was followed: its path.
    Open(String),
    /// A link to a note that does not exist yet was followed: the name it
    /// was written with.
    Create(String),
    /// A task box was clicked: the line of the source it is on (from 0)
    /// and what it should become.
    ToggleTask { line: usize, checked: bool },
}

pub struct Reader {
    #[allow(dead_code)]
    workspace: Entity<Workspace>,
    path: String,
    source: SharedString,
}

impl EventEmitter<ReaderEvent> for Reader {}

impl Reader {
    pub fn new(
        workspace: Entity<Workspace>,
        path: String,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Reader {
        Reader {
            workspace,
            path,
            source: SharedString::default(),
        }
    }

    /// Show `markdown`, the whole text of the note at `path` (front matter
    /// included).
    pub fn set_source(&mut self, path: &str, markdown: &str, cx: &mut Context<Self>) {
        if self.path != path || self.source.as_ref() != markdown {
            self.path = path.to_owned();
            self.source = markdown.to_owned().into();
            cx.notify();
        }
    }
}

impl Render for Reader {
    /// The body of the page: no title, no scrolling, no page margins. The
    /// host lays those out.
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w_full().child(
            TextView::markdown(SharedString::from(self.path.clone()), self.source.clone())
                .selectable(true),
        )
    }
}
