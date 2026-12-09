//! The details of the file in the active tab: its outline, the links it
//! holds, the notes that link to it, and notes like it. Measures follow
//! `RightSidebar.svelte` and `Section.svelte` of the web UI.

use std::collections::HashSet;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, relative, AnyElement, AnyWindowHandle, App, AsyncApp, ClickEvent, Context, Div,
    Entity, FontWeight, SharedString, Stateful, Subscription, WeakEntity, Window,
};

use crate::actions::ToggleDetails;
use crate::api::{Backlink, FileMeta, Hit, Kind, Link, Revision};
use crate::assets::IconName;
use crate::paths;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::times::{format_time, now_ms, relative_time};
use crate::ui::{self, Button, ToastKind, Tone};
use crate::workspace::{Changed, Viewing, Workspace};

/// The saved states of a file shown before "Show more".
const HISTORY_SHOWN: usize = 10;

/// Below this window width the panel lies over the page instead of beside
/// it (web: `max-width: 1100px`).
const OVER_PAGE_BELOW: gpui_kit::Pixels = px(1100.);

/// Whether the details panel lies over the page: then it is not a column
/// of its own, and the page keeps the width.
pub(super) fn over_page(window: &Window) -> bool {
    window.viewport_size().width < OVER_PAGE_BELOW
}

pub struct Details {
    workspace: Entity<Workspace>,
    /// The file the details are of.
    path: Option<String>,
    meta: Option<FileMeta>,
    similar: Vec<Hit>,
    /// The saved states of the file, newest first; `None` until they come in.
    revisions: Option<Vec<Revision>>,
    /// Why the saved states could not be read, when they could not.
    revisions_error: String,
    /// Whether every saved state is shown, not only the first ten.
    revisions_expanded: bool,
    /// The saved state being opened: its row waits for it.
    opening: Option<String>,
    /// The sections the user folded.
    folded: HashSet<&'static str>,
    /// Counts the questions asked, so that a late answer to an old one is
    /// not shown.
    asked: u64,
    /// Counts the questions about the saved states, as `asked` does for the meta.
    revisions_asked: u64,
    /// The window the panel is in, for the toasts of its late answers.
    window: Option<AnyWindowHandle>,
    _following: Subscription,
}

/// A link of the note, once per target however often it is written.
struct Outgoing {
    link: Link,
    count: usize,
    embed: bool,
}

fn outgoing(links: &[Link]) -> Vec<Outgoing> {
    let mut rows: Vec<Outgoing> = Vec::new();
    for link in links {
        let same = |row: &&mut Outgoing| match (&row.link.resolved, &link.resolved) {
            (Some(a), Some(b)) => a == b,
            (None, None) => row.link.target == link.target,
            _ => false,
        };
        match rows.iter_mut().find(same) {
            Some(row) => {
                row.count += 1;
                row.embed |= link.embed;
            }
            None => rows.push(Outgoing {
                link: link.clone(),
                count: 1,
                embed: link.embed,
            }),
        }
    }
    rows
}

/// The backlinks by the note they are in, in the order they came.
fn grouped(backlinks: &[Backlink]) -> Vec<(&str, Vec<&Backlink>)> {
    let mut groups: Vec<(&str, Vec<&Backlink>)> = Vec::new();
    for link in backlinks {
        match groups.iter_mut().find(|(path, _)| *path == link.path) {
            Some((_, items)) => items.push(link),
            None => groups.push((&link.path, vec![link])),
        }
    }
    groups
}

impl Details {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Details {
        let following =
            cx.subscribe(
                &workspace,
                |this: &mut Self, _, change: &Changed, cx| match change {
                    Changed::Tabs => this.follow(cx),
                    Changed::Tree => this.refresh(cx),
                    Changed::File { path, .. } if this.path.as_deref() == Some(path.as_str()) => {
                        this.refresh(cx);
                    }
                    Changed::Meta { path } if this.path.as_deref() == Some(path.as_str()) => {
                        this.refresh(cx);
                        this.load_revisions(cx);
                    }
                    Changed::Moved { .. } => this.follow(cx),
                    Changed::Status => this.load_similar(cx),
                    _ => {}
                },
            );
        let mut details = Details {
            workspace,
            path: None,
            meta: None,
            similar: Vec::new(),
            revisions: None,
            revisions_error: String::new(),
            revisions_expanded: false,
            opening: None,
            folded: HashSet::new(),
            asked: 0,
            revisions_asked: 0,
            window: None,
            _following: following,
        };
        details.follow(cx);
        details
    }

    /// Show the file of the active tab, if it is another than before.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let active = self
            .workspace
            .read(cx)
            .active()
            .and_then(|tab| tab.path())
            .map(str::to_owned);
        if active == self.path {
            return;
        }
        self.path = active;
        self.meta = None;
        self.similar.clear();
        self.revisions = None;
        self.revisions_error.clear();
        self.revisions_expanded = false;
        self.refresh(cx);
        self.load_similar(cx);
        self.load_revisions(cx);
        cx.notify();
    }

    /// The saved states of the file on screen, newest first.
    fn load_revisions(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.revisions_asked += 1;
        let asked = self.revisions_asked;
        let workspace = self.workspace.read(cx);
        let call = workspace.api().revisions(workspace.id(), &path);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.revisions_asked != asked {
                    return;
                }
                match answer {
                    Ok(list) => {
                        this.revisions = Some(list);
                        this.revisions_error.clear();
                    }
                    Err(error) => this.revisions_error = error.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens a saved state in the reading view of its note. A state whose text
    /// is not kept says so.
    fn open_revision(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        if self.opening.is_some() {
            return;
        }
        self.opening = Some(id.clone());
        cx.notify();
        let workspace = self.workspace.read(cx);
        let call = workspace.api().revision(workspace.id(), &id);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.opening = None;
                match answer {
                    Ok(saved) => match saved.content {
                        Some(content) => {
                            let viewing = Viewing {
                                path,
                                revision: saved.revision,
                                content,
                            };
                            this.workspace.update(cx, |workspace, cx| {
                                workspace.view_revision(viewing, cx);
                            });
                        }
                        None => this.toast(
                            ToastKind::Error,
                            "The text of this version is not kept.".to_owned(),
                            cx,
                        ),
                    },
                    Err(error) => this.toast(ToastKind::Error, error.message, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// A toast in the window of the panel, when it has one.
    fn toast(&self, kind: ToastKind, message: String, cx: &mut App) {
        if let Some(window) = self.window {
            cx.update_window(window, |_, window, cx| {
                ui::show_toast(window, cx, kind, message);
            })
            .ok();
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.asked += 1;
        let asked = self.asked;
        let workspace = self.workspace.read(cx);
        let call = workspace.api().meta(workspace.id(), &path);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                // A file that is gone says so in its own view.
                if let (true, Ok(meta)) = (this.asked == asked, answer) {
                    this.meta = Some(meta);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Notes like this one, when the engine can tell. A failed question is
    /// a toast, as on the web.
    fn load_similar(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let able = workspace
            .status
            .as_ref()
            .is_some_and(|status| status.adapter.similar);
        let Some(path) = self.path.clone().filter(|_| able) else {
            if !self.similar.is_empty() {
                self.similar.clear();
                cx.notify();
            }
            return;
        };
        if !self.similar.is_empty() {
            return;
        }
        let call = workspace.api().similar(workspace.id(), &path, 8);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.path.as_deref() != Some(path.as_str()) {
                    return;
                }
                match answer {
                    Ok(hits) => this.similar = hits,
                    Err(error) => {
                        this.similar.clear();
                        if let Some(window) = this.window {
                            let message = error.to_string();
                            cx.update_window(window, |_, window, cx| {
                                ui::show_toast(window, cx, ToastKind::Error, message);
                            })
                            .ok();
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open(&mut self, path: &str, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.open_path(path, cx));
    }

    fn reveal(&mut self, path: &str, line: u32, cx: &mut Context<Self>) {
        self.workspace
            .update(cx, |workspace, cx| workspace.reveal_line(path, line, cx));
    }

    /// A section: its head (fold mark, name, and the count while it is folded)
    /// and, unless folded, its rows.
    fn section(
        &self,
        name: &'static str,
        count: Option<usize>,
        rows: Div,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = !self.folded.contains(name);
        let strong = palette.text;
        div()
            .flex()
            .flex_col()
            .mb_2()
            .child(
                div()
                    .id(name)
                    .h(theme::ROW_H)
                    .w_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(theme::RADIUS)
                    .text_size(theme::TEXT_SMALL)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.text_muted)
                    .cursor_pointer()
                    .hover(move |style| style.text_color(strong))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.folded.remove(name) {
                            this.folded.insert(name);
                        }
                        cx.notify();
                    }))
                    .child(ui::icon(
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        px(12.),
                        palette.text_muted,
                    ))
                    .child(div().flex_1().child(name))
                    .when_some(count.filter(|_| !open), |head, count| {
                        head.child(
                            div()
                                .font_weight(FontWeight::NORMAL)
                                .text_color(palette.text_faint)
                                .child(count.to_string()),
                        )
                    }),
            )
            .when(open, |section| {
                section.child(
                    rows.px(px(4.))
                        .pb(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .text_size(theme::TEXT_UI),
                )
            })
    }
}

/// A row that can be clicked: 28 px at least, 6 px corners.
fn item(id: impl Into<gpui_kit::ElementId>, palette: &Palette) -> Stateful<Div> {
    let hover = palette.bg_hover;
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .min_h(px(28.))
        .px_2()
        .py(px(3.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .text_color(palette.text)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
}

/// A small mark at the end of a row: `embed`, `new`, `×3`.
fn badge(text: impl Into<SharedString>, palette: &Palette) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(theme::RADIUS_SM)
        .bg(palette.bg_tag)
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .text_color(palette.text_muted)
        .child(text.into())
}

fn quiet(text: &'static str, palette: &Palette) -> Div {
    div().px_2().text_color(palette.text_muted).child(text)
}

impl Details {
    /// Whether the history section has anything to show: a notice, a load in
    /// progress, or saved states. Without any, the section is not drawn.
    fn history_shown(&self) -> bool {
        if !self.revisions_error.is_empty() {
            return true;
        }
        match &self.revisions {
            None => true,
            Some(list) => !list.is_empty(),
        }
    }

    /// The saved states of the file on screen: a row that opens one, with
    /// its author and its time, and "Show more" past the first ten.
    fn history_section(&self, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let mut rows = div();
        if !self.revisions_error.is_empty() {
            rows = rows.child(ui::notice(
                self.revisions_error.clone(),
                Tone::Danger,
                None,
                cx,
            ));
        } else {
            match &self.revisions {
                None => {
                    rows = rows.child(
                        div()
                            .px_2()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_color(palette.text_muted)
                            .child(ui::spinner(px(12.), palette.accent))
                            .child("Loading…"),
                    );
                }
                Some(list) => {
                    let shown = if self.revisions_expanded {
                        list.len()
                    } else {
                        HISTORY_SHOWN.min(list.len())
                    };
                    for (index, revision) in list.iter().take(shown).enumerate() {
                        rows = rows.child(self.revision_row(index, revision, palette, cx));
                    }
                    if list.len() > HISTORY_SHOWN && !self.revisions_expanded {
                        let this = cx.entity().downgrade();
                        rows = rows.child(
                            div().flex().child(
                                Button::new("history-more")
                                    .small()
                                    .ghost()
                                    .label("Show more")
                                    .on_click(move |_, cx| {
                                        this.update(cx, |this, cx| {
                                            this.revisions_expanded = true;
                                            cx.notify();
                                        })
                                        .ok();
                                    }),
                            ),
                        );
                    }
                }
            }
        }
        self.section(
            "History",
            self.revisions.as_ref().map(Vec::len),
            rows,
            palette,
            cx,
        )
    }

    /// One saved state: who made it, what they did, and when. A state whose
    /// text is kept opens when it is clicked.
    fn revision_row(
        &self,
        index: usize,
        revision: &Revision,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let who = revision
            .by
            .as_ref()
            .map_or("Outside Otake", |by| by.name.as_str())
            .to_owned();
        let when = revision.time;
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .child(
                div()
                    .min_w_0()
                    .flex_shrink_1()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(SharedString::from(who)),
            )
            .child(
                div()
                    .flex_none()
                    .ml(px(4.))
                    .child(SharedString::from(revision.action.clone())),
            );
        let time = div()
            .id(("revision-when", index))
            .flex_none()
            .whitespace_nowrap()
            .text_size(theme::TEXT_SMALL)
            .text_color(palette.text_faint)
            .tooltip(move |window, cx| Tooltip::new(format_time(when)).build(window, cx))
            .child(relative_time(when, now_ms()));

        if !revision.text {
            return div()
                .id(("revision-static", index))
                .w_full()
                .min_h(px(28.))
                .px_2()
                .py(px(3.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(theme::RADIUS)
                .text_size(theme::TEXT_UI)
                .text_color(palette.text)
                .tooltip(|window, cx| {
                    Tooltip::new("The text of this version is not kept").build(window, cx)
                })
                .child(text)
                .child(time)
                .into_any_element();
        }
        let id = revision.id.clone();
        let opening = self.opening.is_some();
        item(("revision", index), palette)
            .when(opening, |row| row.opacity(0.5))
            .tooltip(|window, cx| Tooltip::new("Open this version").build(window, cx))
            .child(text)
            .child(time)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_revision(id.clone(), cx);
            }))
            .into_any_element()
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window = Some(window.window_handle());
        let palette = cx.palette().clone();
        let narrow = over_page(window);
        let window_w = window.viewport_size().width;
        let frame = div()
            .id("details")
            .w(theme::RIGHT_W)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .pt_2()
            .px(px(4.))
            .pb(px(24.))
            .border_l_1()
            .border_color(palette.border)
            .bg(palette.bg)
            // Over a narrow window the panel keeps its width and lies over the page,
            // with 48 px of the page left in view.
            .when(narrow, |frame| {
                frame
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .max_w(window_w - px(48.))
                    .shadow(palette.shadow())
            });
        let mut frame = frame.overflow_y_scrollbar();
        // The top bar's toggle is under the panel there, so the panel closes itself.
        if narrow {
            frame = frame.child(
                ui::icon_button("close-details", IconName::X, "Close details", px(28.), cx)
                    .self_end()
                    .mr(px(4.))
                    .mb(px(4.))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleDetails), cx)),
            );
        }

        let Some(path) = self.path.clone() else {
            return frame.child(quiet("No file open.", &palette).p(px(12.)));
        };
        let Some(meta) = self.meta.clone() else {
            return frame.child(
                div()
                    .p(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(palette.text_muted)
                    .child(ui::spinner(px(12.), palette.accent))
                    .child("Loading…"),
            );
        };
        let can_tell_similar = self
            .workspace
            .read(cx)
            .status
            .as_ref()
            .is_some_and(|status| status.adapter.similar);

        let note = meta.kind == Kind::Note;
        let outline = note && !meta.headings.is_empty();
        let links = if note {
            outgoing(&meta.links)
        } else {
            Vec::new()
        };
        let groups = grouped(&meta.backlinks);
        let history = self.history_shown();
        let similar = can_tell_similar && !self.similar.is_empty();
        if !outline && links.is_empty() && groups.is_empty() && !history && !similar {
            frame = frame.child(quiet("Nothing links here yet.", &palette));
        }

        if outline {
            let mut rows = div();
            for (index, heading) in meta.headings.iter().enumerate() {
                let (to, line) = (path.clone(), heading.line);
                rows = rows.child(
                    item(("heading", index), &palette)
                        .pl(px(6. + f32::from(heading.level.saturating_sub(1)) * 12.))
                        .text_color(palette.text_muted)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(heading.text.clone())),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.reveal(&to, line, cx);
                        })),
                );
            }
            frame =
                frame.child(self.section("Outline", Some(meta.headings.len()), rows, &palette, cx));
        }

        if !links.is_empty() {
            let mut rows = div();
            for (index, row) in links.iter().enumerate() {
                let label: SharedString = row
                    .link
                    .display
                    .clone()
                    .unwrap_or_else(|| row.link.target.clone())
                    .into();
                let resolved = row.link.resolved.clone();
                let target = row.link.target.clone();
                let text = div().flex_1().min_w_0().truncate().child(label);
                rows = rows.child(
                    item(("link", index), &palette)
                        .child(if resolved.is_some() {
                            text
                        } else {
                            text.italic().text_color(palette.text_faint)
                        })
                        .when(resolved.is_some() && row.embed, |item| {
                            item.child(badge("embed", &palette))
                        })
                        .when(resolved.is_none(), |item| {
                            item.child(badge("new", &palette))
                        })
                        .when(row.count > 1, |item| {
                            item.child(badge(format!("×{}", row.count), &palette))
                        })
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| match &resolved {
                                Some(path) => this.open(path, cx),
                                None => {
                                    let name = target.clone();
                                    this.workspace.update(cx, |workspace, cx| {
                                        workspace.create_linked_note(&name, cx);
                                    });
                                }
                            },
                        )),
                );
            }
            frame =
                frame.child(self.section("Outgoing links", Some(links.len()), rows, &palette, cx));
        }

        if !groups.is_empty() {
            let mut rows = div();
            let hover = palette.bg_hover;
            let last_group = groups.len().saturating_sub(1);
            for (group_index, (from, items)) in groups.iter().enumerate() {
                let to = (*from).to_owned();
                // Groups are 8 px apart on the web, plus the 2 px gap of the section;
                // the rows here are 1 px apart, so a group that is not the last adds 1 px.
                let gap_below = if group_index == last_group {
                    px(8.)
                } else {
                    px(9.)
                };
                let mut group = div().flex().flex_col().gap(px(1.)).mb(gap_below).child(
                    div()
                        .id(("backlink-note", group_index))
                        .min_h(px(28.))
                        .px_2()
                        .py(px(2.))
                        .flex()
                        .items_center()
                        .rounded(theme::RADIUS)
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(paths::note_title(from).to_owned())),
                        )
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.open(&to, cx)),
                        ),
                );
                for (index, link) in items.iter().enumerate() {
                    let (to, line) = (link.path.clone(), link.line);
                    group = group.child(
                        item(("backlink", group_index * 1000 + index), &palette)
                            .text_size(theme::TEXT_SMALL)
                            .line_height(relative(1.4))
                            .text_color(palette.text_muted)
                            .child(
                                div()
                                    .min_w_0()
                                    .child(SharedString::from(link.context.trim().to_owned())),
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.reveal(&to, line, cx);
                            })),
                    );
                }
                rows = rows.child(group);
            }
            frame = frame.child(self.section(
                "Backlinks",
                Some(meta.backlinks.len()),
                rows,
                &palette,
                cx,
            ));
        }
        if history {
            frame = frame.child(self.history_section(&palette, cx));
        }

        if similar {
            let mut rows = div();
            for (index, hit) in self.similar.iter().enumerate() {
                let to = hit.path.clone();
                rows = rows.child(
                    item(("similar", index), &palette)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(hit.title.clone())),
                        )
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.open(&to, cx)),
                        ),
                );
            }
            frame =
                frame.child(self.section("Similar", Some(self.similar.len()), rows, &palette, cx));
        }
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(target: &str, resolved: Option<&str>, embed: bool) -> Link {
        Link {
            target: target.into(),
            display: None,
            embed,
            line: 0,
            resolved: resolved.map(str::to_owned),
            kind: None,
        }
    }

    #[test]
    fn a_target_linked_twice_is_one_row_that_counts() {
        let rows = outgoing(&[
            link("Returns", Some("Returns policy.md"), false),
            link("Returns policy", Some("Returns policy.md"), true),
            link("Courier contract", None, false),
            link("Courier contract", None, false),
            link("Other", None, false),
        ]);
        let seen: Vec<(usize, bool)> = rows.iter().map(|row| (row.count, row.embed)).collect();
        assert_eq!(seen, [(2, true), (2, false), (1, false)]);
    }

    #[test]
    fn backlinks_are_grouped_by_their_note_in_order() {
        let from = |path: &str, line| Backlink {
            path: path.into(),
            title: String::new(),
            line,
            context: String::new(),
            embed: false,
        };
        let links = [from("b.md", 1), from("a.md", 2), from("b.md", 3)];
        let groups: Vec<(&str, Vec<u32>)> = grouped(&links)
            .into_iter()
            .map(|(path, items)| (path, items.iter().map(|link| link.line).collect()))
            .collect();
        assert_eq!(groups, [("b.md", vec![1, 3]), ("a.md", vec![2])]);
    }
}
