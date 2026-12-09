//! A folder's page, a tab of its own: the band with the folder's name and its
//! status, a tab row of Overview, Files and Graph. Overview is the folder's
//! summary, three counts, what changed lately, and "Ask about this folder",
//! which scopes the agent to the folder and focuses the command line. Files
//! lists what is in the folder. Graph is the graph limited to its notes.

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AnyView, App, AsyncApp, ClickEvent, Context, Div, Entity, FontWeight, SharedString,
    Subscription, WeakEntity, Window,
};

use crate::actions::FocusCommand;
use crate::agent::Agent;
use crate::api::{FolderPage, Kind};
use crate::assets::IconName;
use crate::paths;
use crate::theme::{self, ActivePalette as _, Palette};
use crate::ui::{self, Segmented};
use crate::views::graph::GraphView;
use crate::views::home::{band, card, heading, revision_row};
use crate::workspace::{Changed, Workspace};

/// The tabs of a folder's page, in the order they are shown.
const TABS: [&str; 3] = ["Overview", "Files", "Graph"];

pub struct FolderView {
    workspace: Entity<Workspace>,
    agent: Entity<Agent>,
    path: String,
    /// `None` until the page comes in.
    page: Option<FolderPage>,
    error: Option<SharedString>,
    /// Which tab is shown: an index of [`TABS`].
    tab: usize,
    /// The graph of the folder's notes, made when its tab is first shown.
    graph: Option<AnyView>,
    asked: u64,
    _subscriptions: Vec<Subscription>,
}

impl FolderView {
    pub fn new(
        path: String,
        workspace: Entity<Workspace>,
        agent: Entity<Agent>,
        cx: &mut Context<Self>,
    ) -> FolderView {
        let following = cx.subscribe(&workspace, |this: &mut Self, _, change: &Changed, cx| {
            if matches!(
                change,
                Changed::Tree | Changed::File { .. } | Changed::Meta { .. }
            ) {
                this.load(cx);
            }
        });
        let mut view = FolderView {
            workspace,
            agent,
            path,
            page: None,
            error: None,
            tab: 0,
            graph: None,
            asked: 0,
            _subscriptions: vec![following],
        };
        view.load(cx);
        view
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().folder(workspace.id(), &self.path)
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                match answer {
                    Ok(page) => {
                        this.page = Some(page);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.message.into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The files and folders directly in this folder, folders first.
    fn entries(&self, cx: &App) -> Vec<(Kind, String, String, u64)> {
        let workspace = self.workspace.read(cx);
        let mut rows: Vec<(Kind, String, String, u64)> = workspace
            .entries
            .iter()
            .filter(|entry| paths::dirname(&entry.path) == self.path)
            .map(|entry| {
                (
                    entry.kind,
                    entry.path.clone(),
                    entry.name.clone(),
                    entry.size,
                )
            })
            .collect();
        rows.sort_by(|a, b| {
            (a.0 != Kind::Folder)
                .cmp(&(b.0 != Kind::Folder))
                .then_with(|| a.2.to_lowercase().cmp(&b.2.to_lowercase()))
        });
        rows
    }

    /// Scopes the agent to this folder and puts the keys in the command line.
    fn ask_about(&self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.path.clone();
        self.agent.update(cx, |agent, cx| {
            agent.scope = path;
            cx.notify();
        });
        window.dispatch_action(Box::new(FocusCommand), cx);
    }

    fn overview(&self, page: &FolderPage, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let mut column = div().flex().flex_col().gap(px(20.));
        if !page.summary.is_empty() {
            column = column.child(
                card(palette).child(
                    div()
                        .max_w(px(560.))
                        .text_size(theme::TEXT_UI)
                        .line_height(gpui_kit::relative(1.5))
                        .text_color(palette.text)
                        .child(SharedString::from(page.summary.clone())),
                ),
            );
        }
        let counts = [
            ("Notes", page.counts.notes),
            ("Recordings", page.counts.recordings),
            ("Minutes", page.counts.minutes),
        ];
        let mut row = div().flex().gap(px(12.));
        for (label, value) in counts {
            row = row.child(
                card(palette)
                    .flex_1()
                    .min_w_0()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(theme::TEXT_FIGURE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.text)
                            .child(SharedString::from(value.to_string())),
                    )
                    .child(
                        div()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(palette.text_muted)
                            .child(label),
                    ),
            );
        }
        column = column.child(row);

        let mut rows = div().flex().flex_col();
        for (index, revision) in page.recent.iter().enumerate() {
            rows = rows.child(revision_row(index, revision, palette));
        }
        column = column.child(
            card(palette)
                .child(heading("Recent activity", palette))
                .child(div().mt(px(8.)).child(rows)),
        );

        let view = cx.entity().downgrade();
        column.child(
            ui::Button::new("ask-folder")
                .label("Ask about this folder")
                .ghost()
                .on_click(move |window, cx| {
                    view.update(cx, |this, cx| this.ask_about(window, cx)).ok();
                }),
        )
    }

    fn files(&self, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let rows = self.entries(cx);
        let mut list = div().flex().flex_col();
        if rows.is_empty() {
            list = list.child(
                div()
                    .py(px(12.))
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.text_muted)
                    .child("Nothing in this folder yet."),
            );
        }
        for (index, (kind, path, name, size)) in rows.into_iter().enumerate() {
            let open = path.clone();
            let workspace = self.workspace.clone();
            let meta = if kind == Kind::Folder {
                String::new()
            } else {
                crate::media::format::format_bytes(size)
            };
            list = list.child(
                div()
                    .id(("folder-entry", index))
                    .w_full()
                    .min_h(theme::ROW_H)
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(theme::RADIUS)
                    .cursor_pointer()
                    .hover({
                        let hover = palette.bg_hover;
                        move |style| style.bg(hover)
                    })
                    .border_b_1()
                    .border_color(palette.border_table)
                    .on_click(move |_: &ClickEvent, _, cx| {
                        workspace.update(cx, |workspace, cx| {
                            if kind == Kind::Folder {
                                workspace.open_folder(&open, cx);
                            } else {
                                workspace.open_path(&open, cx);
                            }
                        });
                    })
                    .child(ui::icon(ui::kind_icon(kind, false), px(18.), palette.icon))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme::TEXT_UI)
                            .text_color(palette.text)
                            .child(SharedString::from(name)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(palette.text_muted)
                            .child(SharedString::from(meta)),
                    ),
            );
        }
        div().flex().flex_col().child(list)
    }

    /// The graph limited to the notes under this folder, made when the tab is first shown.
    fn graph(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyView {
        if let Some(graph) = &self.graph {
            return graph.clone();
        }
        let workspace = self.workspace.clone();
        let folder = self.path.clone();
        let view: AnyView = cx
            .new(|cx| GraphView::new(workspace, Some(folder), window, cx))
            .into();
        self.graph = Some(view.clone());
        view
    }
}

impl Render for FolderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let Some(page) = self.page.clone() else {
            return match &self.error {
                Some(error) => div()
                    .p(px(24.))
                    .text_color(palette.danger)
                    .child(error.clone())
                    .into_any_element(),
                None => div()
                    .p(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(palette.text_muted)
                    .child(ui::spinner(px(12.), palette.accent))
                    .child("Loading…")
                    .into_any_element(),
            };
        };

        let mut header = band(&palette).flex().items_center().gap(px(14.)).child(
            div()
                .size(px(44.))
                .flex_none()
                .rounded(theme::RADIUS_LG)
                .bg(palette.on_band.opacity(0.12))
                .flex()
                .items_center()
                .justify_center()
                .child(ui::icon(IconName::Folder, px(22.), palette.on_band)),
        );
        let mut title = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(theme::TEXT_TITLE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(page.name.clone())),
            );
        if let Some(status) = page.status.clone().filter(|status| !status.is_empty()) {
            title = title.child(
                div()
                    .self_start()
                    .px(px(10.))
                    .py(px(2.))
                    .rounded(theme::RADIUS_PILL)
                    .bg(palette.accent_tint_strong)
                    .text_size(theme::TEXT_SMALL)
                    .text_color(palette.accent_text)
                    .child(SharedString::from(status)),
            );
        }
        header = header.child(title);

        let selected = self.tab;
        let view = cx.entity().downgrade();
        let tabs = Segmented::new(
            "folder-tabs",
            TABS.iter().map(|tab| SharedString::from(*tab)).collect(),
            selected,
        )
        .on_change(move |index, _, cx| {
            view.update(cx, |this, cx| {
                this.tab = index;
                cx.notify();
            })
            .ok();
        });

        let body = match selected {
            0 => self.overview(&page, &palette, cx).into_any_element(),
            1 => self.files(&palette, cx).into_any_element(),
            _ => self.graph(window, cx).into_any_element(),
        };
        let body = if selected == 2 {
            div().flex_1().min_h_0().child(body).into_any_element()
        } else {
            div()
                .id("folder-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .max_w(theme::CARD_PAGE_W)
                        .mx_auto()
                        .p(px(24.))
                        .child(body),
                )
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(24.))
                    .pb_0()
                    .max_w(theme::CARD_PAGE_W)
                    .mx_auto()
                    .w_full()
                    .child(header),
            )
            .child(
                div()
                    .max_w(theme::CARD_PAGE_W)
                    .mx_auto()
                    .w_full()
                    .px(px(24.))
                    .pt(px(16.))
                    .child(tabs),
            )
            .child(body)
            .into_any_element()
    }
}
