//! The tags of the workspace and the notes that carry them (Tags). From
//! `web/src/lib/dialogs/TagsDialog.svelte`: a tree of tags with their counts,
//! and the notes of the tag picked.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::iter::Peekable;
use std::str::Chars;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, hsla, px, AnyElement, App, AsyncApp, ClickEvent, Context, Div, ElementId, Entity,
    FocusHandle, FontWeight, KeyDownEvent, Render, SharedString, Stateful, Subscription,
    WeakEntity, Window,
};

use super::search::{activates, open_file, Latest};
use crate::api::{Api, ApiError, TagCount, TagNote};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, Modal, ModalSize, Tone};
use crate::workspace::{Changed, Workspace};

/// Shows the tags of the workspace in a dialog.
pub fn open(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    show(workspace, None, window, cx);
}

/// Shows the tags with `tag` picked: a click on a tag in a note asks for this.
pub fn open_with(workspace: &Entity<Workspace>, tag: &str, window: &mut Window, cx: &mut App) {
    show(workspace, Some(tag), window, cx);
}

fn show(workspace: &Entity<Workspace>, tag: Option<&str>, window: &mut Window, cx: &mut App) {
    let tag = tag.map(str::to_owned);
    let body = cx.new(|cx| {
        let mut view = TagsView::new(workspace.clone(), cx);
        if let Some(tag) = tag {
            view.select(tag, cx);
        }
        view
    });
    ui::open_modal(
        window,
        cx,
        Modal::new("Tags").size(ModalSize::Search).top().body(body),
    );
}

/// A tag of the tree: its name under its parent, the whole tag, and its own
/// count when it is a tag of its own.
#[derive(Debug, PartialEq)]
struct Node {
    name: String,
    full: String,
    count: Option<u64>,
    children: Vec<Node>,
}

/// The tags as a tree: "a/b" is a child of "a", and each level is in natural
/// order.
fn tree(tags: &[TagCount]) -> Vec<Node> {
    let mut top: Vec<Node> = Vec::new();
    for tag in tags {
        let parts: Vec<&str> = tag.tag.split('/').collect();
        let mut level = &mut top;
        let mut full = String::new();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                full.push('/');
            }
            full.push_str(part);
            let index = match level.iter().position(|node| node.name == *part) {
                Some(index) => index,
                None => {
                    level.push(Node {
                        name: (*part).to_owned(),
                        full: full.clone(),
                        count: None,
                        children: Vec::new(),
                    });
                    level.len() - 1
                }
            };
            if i + 1 == parts.len() {
                level[index].count = Some(tag.count);
            }
            level = &mut level[index].children;
        }
    }
    sort(&mut top);
    top
}

fn sort(nodes: &mut [Node]) {
    nodes.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    for node in nodes {
        sort(&mut node.children);
    }
}

/// The parents of nested tags that have no note of their own. The tag's own
/// list counts only the notes with that exact tag, so these are asked for.
fn parents_without_note(tags: &[TagCount]) -> Vec<String> {
    let own: HashSet<&str> = tags.iter().map(|tag| tag.tag.as_str()).collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut parents = Vec::new();
    for tag in tags {
        let parts: Vec<&str> = tag.tag.split('/').collect();
        for i in 1..parts.len() {
            let parent = parts[..i].join("/");
            if !own.contains(parent.as_str()) && seen.insert(parent.clone()) {
                parents.push(parent);
            }
        }
    }
    parents
}

/// Compares names the way people read them: "file 2" comes before "file 10",
/// and letters do not count by case.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let left = digits(&mut a);
                let right = digits(&mut b);
                let (left, right) = (left.trim_start_matches('0'), right.trim_start_matches('0'));
                let order = left.len().cmp(&right.len()).then_with(|| left.cmp(right));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

fn digits(chars: &mut Peekable<Chars>) -> String {
    let mut run = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_digit) {
        run.push(c);
    }
    run
}

/// A row of the tree as it shows: where it sits, whether it has children and
/// is open, and the count it shows.
#[derive(Debug, PartialEq)]
struct Row {
    full: String,
    name: String,
    depth: usize,
    branch: Option<bool>,
    count: Option<u64>,
}

/// The rows that show: the children of a tag are left out while it is closed.
fn rows(
    nodes: &[Node],
    depth: usize,
    collapsed: &HashSet<String>,
    nested: &HashMap<String, u64>,
    out: &mut Vec<Row>,
) {
    for node in nodes {
        let open = !collapsed.contains(&node.full);
        let branch = (!node.children.is_empty()).then_some(open);
        out.push(Row {
            full: node.full.clone(),
            name: node.name.clone(),
            depth,
            branch,
            count: node.count.or_else(|| nested.get(&node.full).copied()),
        });
        if branch == Some(true) {
            rows(&node.children, depth + 1, collapsed, nested, out);
        }
    }
}

/// The tags, the notes of the tag picked, and the state of the list.
struct TagsView {
    workspace: Entity<Workspace>,
    tags: Vec<TagCount>,
    /// The notes under each parent tag, which the tag list does not count.
    nested: HashMap<String, u64>,
    selected: Option<String>,
    notes: Vec<TagNote>,
    collapsed: HashSet<String>,
    error: Option<SharedString>,
    loads: Latest,
    picks: Latest,
    _following: Subscription,
}

impl TagsView {
    fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let following = cx.subscribe(&workspace, |this: &mut Self, _, change: &Changed, cx| {
            if matches!(
                change,
                Changed::Tree | Changed::Tabs | Changed::File { .. } | Changed::Meta { .. }
            ) {
                this.load(cx);
            }
        });
        let mut view = TagsView {
            workspace,
            tags: Vec::new(),
            nested: HashMap::new(),
            selected: None,
            notes: Vec::new(),
            collapsed: HashSet::new(),
            error: None,
            loads: Latest::default(),
            picks: Latest::default(),
            _following: following,
        };
        view.load(cx);
        view
    }

    /// Reads the tags again: they change with the notes.
    fn load(&mut self, cx: &mut Context<Self>) {
        let id = self.loads.next();
        let workspace = self.workspace.read(cx);
        let api = workspace.api().clone();
        let ws = workspace.id().to_owned();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = load_all(&api, &ws).await;
            this.update(cx, |this, cx| this.loaded(id, answer, cx)).ok();
        })
        .detach();
    }

    fn loaded(
        &mut self,
        id: u64,
        answer: Result<(Vec<TagCount>, HashMap<String, u64>), ApiError>,
        cx: &mut Context<Self>,
    ) {
        if !self.loads.is(id) {
            return;
        }
        match answer {
            Ok((tags, nested)) => {
                self.tags = tags;
                self.nested = nested;
                self.error = None;
            }
            Err(e) => self.error = Some(e.message.into()),
        }
        cx.notify();
    }

    /// Shows the notes of `tag`. The notes of the tag before stay until these arrive.
    fn select(&mut self, tag: String, cx: &mut Context<Self>) {
        let id = self.picks.next();
        let workspace = self.workspace.read(cx);
        let call = workspace.api().tag(workspace.id(), &tag);
        self.selected = Some(tag);
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if !this.picks.is(id) {
                    return;
                }
                match answer {
                    Ok(notes) => this.notes = notes,
                    Err(e) => this.error = Some(e.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn toggle(&mut self, tag: &str, cx: &mut Context<Self>) {
        if !self.collapsed.remove(tag) {
            self.collapsed.insert(tag.to_owned());
        }
        cx.notify();
    }

    fn choose_note(&self, path: &str, window: &mut Window, cx: &mut App) {
        open_file(&self.workspace, path, window, cx);
    }

    /// One tag of the tree: its branch mark, and the tag itself, which picks
    /// it. Both take the focus and answer Enter and Space.
    fn tag_row(
        &self,
        index: usize,
        row: &Row,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let active = self.selected.as_deref() == Some(row.full.as_str());
        let hover = p.bg_hover;
        let edge = p.accent.opacity(0.57);
        let mut line = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .h(theme::ROW_H)
            .rounded(theme::RADIUS)
            .pl(px(4. + row.depth as f32 * 14.))
            .when(active, |line| line.bg(p.bg_active))
            .when(!active, |line| line.hover(move |style| style.bg(hover)));

        let branch: AnyElement = match row.branch {
            Some(open) => {
                let full = row.full.clone();
                let key_full = full.clone();
                let focus = focus_for(("tag-branch", index), window, cx);
                div()
                    .id(("tag-branch", index))
                    .track_focus(&focus)
                    .tab_stop(true)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(18.))
                    .h(px(24.))
                    .rounded(theme::RADIUS_SM)
                    .border_1()
                    .border_color(hsla(0., 0., 0., 0.))
                    .cursor_pointer()
                    .focus_visible(move |style| style.border_color(edge))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle(&full, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if activates(event) {
                            this.toggle(&key_full, cx);
                        }
                    }))
                    .child(ui::icon(
                        if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        px(12.),
                        p.icon,
                    ))
                    .into_any_element()
            }
            None => div().flex_none().w(px(18.)).into_any_element(),
        };
        line = line.child(branch);

        let full = row.full.clone();
        let key_full = full.clone();
        let focus = focus_for(("tag", index), window, cx);
        let mut button = div()
            .id(("tag", index))
            .track_focus(&focus)
            .tab_stop(true)
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(6.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(hsla(0., 0., 0., 0.))
            .cursor_pointer()
            .focus_visible(move |style| style.border_color(edge))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.select(full.clone(), cx);
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if activates(event) {
                    this.select(key_full.clone(), cx);
                }
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(p.text)
                    .child(SharedString::from(format!("#{}", row.name))),
            );
        if let Some(count) = row.count {
            button = button.child(
                div()
                    .flex_none()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(p.text_faint)
                    .child(count.to_string()),
            );
        }
        line.child(button)
    }

    /// A note of the tag picked: its title and its path. A click or Enter opens it.
    fn note_row(
        &self,
        index: usize,
        note: &TagNote,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = p.bg_hover;
        let edge = p.accent.opacity(0.57);
        let path = note.path.clone();
        let key_path = path.clone();
        let focus = focus_for(("tag-note", index), window, cx);
        div()
            .id(("tag-note", index))
            .track_focus(&focus)
            .tab_stop(true)
            .flex()
            .flex_col()
            .w_full()
            .px(px(8.))
            .py(px(6.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(hsla(0., 0., 0., 0.))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .focus_visible(move |style| style.border_color(edge))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.choose_note(&path, window, cx);
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if activates(event) {
                    this.choose_note(&key_path, window, cx);
                }
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(note.title.clone())),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(p.text_faint)
                    .child(SharedString::from(note.path.clone())),
            )
    }
}

/// The focus handle of the element `id`, kept across frames.
fn focus_for(id: (&'static str, usize), window: &mut Window, cx: &mut App) -> FocusHandle {
    ui::focus_handle_for(ElementId::from(id), window, cx)
}

/// The tags, then the notes under each parent tag that has none of its own.
async fn load_all(api: &Api, ws: &str) -> Result<(Vec<TagCount>, HashMap<String, u64>), ApiError> {
    let tags = api.tags(ws).await?;
    let parents = parents_without_note(&tags);
    // A call starts when it is made, so these run together, as the web UI's do.
    let calls: Vec<_> = parents.iter().map(|parent| api.tag(ws, parent)).collect();
    let mut nested = HashMap::new();
    for (parent, call) in parents.into_iter().zip(calls) {
        nested.insert(parent, call.await?.len() as u64);
    }
    Ok((tags, nested))
}

impl Render for TagsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let mut body = div().flex().flex_col().gap(px(12.));

        if let Some(error) = &self.error {
            body = body.child(ui::notice(error.clone(), Tone::Danger, None, cx));
        }
        if self.tags.is_empty() {
            body = body.child(
                div()
                    .text_color(p.text_muted)
                    .child("No tags yet. Write #tags in your notes."),
            );
        } else {
            let mut list = Vec::new();
            rows(
                &tree(&self.tags),
                0,
                &self.collapsed,
                &self.nested,
                &mut list,
            );
            let tag_rows: Vec<Div> = list
                .iter()
                .enumerate()
                .map(|(index, row)| self.tag_row(index, row, &p, window, cx))
                .collect();
            body = body.child(
                div()
                    .id("tags-tree")
                    .flex()
                    .flex_col()
                    .max_h(window.viewport_size().height * 0.4)
                    .overflow_y_scrollbar()
                    .children(tag_rows),
            );
        }

        if let Some(selected) = self.selected.clone() {
            let mut section = div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .pt(px(14.))
                .border_t_1()
                .border_color(p.border)
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_muted)
                        .child(SharedString::from(format!("#{selected}"))),
                );
            if self.notes.is_empty() {
                section = section.child(div().text_color(p.text_muted).child("No notes."));
            } else {
                let notes: Vec<Stateful<Div>> = self
                    .notes
                    .iter()
                    .enumerate()
                    .map(|(index, note)| self.note_row(index, note, &p, window, cx))
                    .collect();
                section = section.children(notes);
            }
            body = body.child(section);
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, count: u64) -> TagCount {
        TagCount {
            tag: name.into(),
            count,
        }
    }

    #[test]
    fn nested_tags_hang_under_their_parent_in_natural_order() {
        let nodes = tree(&[
            tag("work/todo", 1),
            tag("idea", 2),
            tag("work", 3),
            tag("file 10", 1),
            tag("file 2", 1),
        ]);
        let names: Vec<&str> = nodes.iter().map(|node| node.name.as_str()).collect();
        assert_eq!(names, ["file 2", "file 10", "idea", "work"]);
        let work = nodes.last().expect("work is there");
        assert_eq!(work.count, Some(3));
        assert_eq!(work.children[0].full, "work/todo");
        assert_eq!(work.children[0].count, Some(1));
    }

    #[test]
    fn a_parent_without_a_note_of_its_own_is_counted_by_asking() {
        let tags = [
            tag("work/todo", 1),
            tag("work/ideas/late", 1),
            tag("work", 2),
        ];
        assert_eq!(parents_without_note(&tags), vec!["work/ideas".to_owned()]);
    }

    #[test]
    fn a_closed_tag_hides_its_children_and_shows_its_count_from_the_list() {
        let nodes = tree(&[tag("work/todo", 1), tag("work", 2)]);
        let nested = HashMap::from([("work".to_owned(), 5u64)]);
        let mut open = Vec::new();
        rows(&nodes, 0, &HashSet::new(), &HashMap::new(), &mut open);
        assert_eq!(open.len(), 2);
        assert_eq!(open[0].count, Some(2));
        assert_eq!(open[1].depth, 1);

        let collapsed = HashSet::from(["work".to_owned()]);
        let mut shut = Vec::new();
        rows(&nodes, 0, &collapsed, &nested, &mut shut);
        assert_eq!(shut.len(), 1);
        assert_eq!(shut[0].branch, Some(false));
        assert_eq!(shut[0].count, Some(2));
    }

    #[test]
    fn natural_order_ignores_case_and_leading_zeros() {
        assert_eq!(natural_cmp("Note 2", "note 10"), Ordering::Less);
        assert_eq!(natural_cmp("note 007", "note 7"), Ordering::Equal);
        assert_eq!(natural_cmp("apple", "Banana"), Ordering::Less);
    }
}
