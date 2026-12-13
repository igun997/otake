//! The home screen: the place a workspace opens to, and what shows when no tab
//! is open. From the top: the band (the day, the greeting, three figures), three
//! quick actions for people who can write, the pinned views, what waits for a
//! person, and what changed since yesterday. Follows the briefing of
//! `GET /briefing`.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, relative, AnyElement, App, AsyncApp, ClickEvent, Context, Div, Entity, FontWeight,
    PathPromptOptions, SharedString, Subscription, WeakEntity, Window,
};

use crate::agent::{Agent, AgentChanged};
use crate::api::{Briefing, Kind, Revision, ViewPlace, Waiting};
use crate::assets::IconName;
use crate::paths;
use crate::plugins::{PluginView, Shape, ViewPick};
use crate::theme::{self, ActivePalette as _, Palette};
use crate::times::{now_ms, relative_time};
use crate::ui::agent::{self as parts, Arrivals, Handlers};
use crate::ui::{self, Button};
use crate::workspace::{Changed, Workspace};

pub struct HomeView {
    workspace: Entity<Workspace>,
    handlers: Handlers,
    /// `None` until the briefing comes in.
    briefing: Option<Briefing>,
    error: Option<SharedString>,
    /// The name the person is signed in as on the server, when the workspace is a remote one.
    person: Option<String>,
    /// Counts the reads, so that an old answer does not overwrite a newer one.
    asked: u64,
    /// The plugin views that show on home, and the plugin and view each one is.
    cards: Vec<Entity<PluginView>>,
    card_keys: Vec<(String, String)>,
    _subscriptions: Vec<Subscription>,
}

impl HomeView {
    pub fn new(
        workspace: Entity<Workspace>,
        agent: Entity<Agent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HomeView {
        let following = cx.subscribe(&workspace, |this: &mut Self, _, change: &Changed, cx| {
            if matches!(
                change,
                Changed::Tree
                    | Changed::Meta { .. }
                    | Changed::File { .. }
                    | Changed::Agent { .. }
                    | Changed::Status
            ) {
                this.load(cx);
            }
        });
        let watching = cx.subscribe(&agent, |this: &mut Self, _, _: &AgentChanged, cx| {
            this.load(cx);
        });
        let plugins = cx.subscribe_in(
            &workspace,
            window,
            |this: &mut Self, _, change: &Changed, window, cx| {
                if matches!(change, Changed::Plugins) {
                    this.sync_cards(window, cx);
                }
            },
        );
        let handlers = parts::handlers(
            &workspace,
            &agent,
            Rc::new(|_, _, _, _, _| {}),
            Rc::new(|_, _, _, _| {}),
        );
        let mut view = HomeView {
            workspace,
            handlers,
            briefing: None,
            error: None,
            person: None,
            asked: 0,
            cards: Vec::new(),
            card_keys: Vec::new(),
            _subscriptions: vec![following, watching, plugins],
        };
        view.load(cx);
        view.load_person(cx);
        view.sync_cards(window, cx);
        view
    }

    /// Makes the cards of the plugin views that show on home, when the plugins change.
    fn sync_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picks: Vec<ViewPick> = self
            .workspace
            .read(cx)
            .plugins
            .iter()
            .filter(|plugin| plugin.enabled)
            .flat_map(|plugin| {
                plugin
                    .views
                    .iter()
                    .filter(|view| view.place == ViewPlace::Home)
                    .map(|view| ViewPick {
                        plugin: plugin.id.clone(),
                        view: view.id.clone(),
                        title: view.title.clone(),
                        path: None,
                    })
            })
            .collect();
        let keys: Vec<(String, String)> = picks
            .iter()
            .map(|pick| (pick.plugin.clone(), pick.view.clone()))
            .collect();
        if keys == self.card_keys {
            return;
        }
        let workspace = self.workspace.clone();
        self.cards = picks
            .into_iter()
            .map(|pick| {
                cx.new(|cx| PluginView::new(workspace.clone(), pick, Shape::Card, window, cx))
            })
            .collect();
        self.card_keys = keys;
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let asked = self.asked;
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().briefing(workspace.id())
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                match answer {
                    Ok(briefing) => {
                        this.briefing = Some(briefing);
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

    /// The name of the person on the server, for a workspace that is on one.
    fn load_person(&mut self, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            let Some(remote) = workspace.info.remote.as_ref() else {
                return;
            };
            workspace.api().server_info(&remote.connection)
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            if let Ok(info) = call.await {
                this.update(cx, |this, cx| {
                    this.person = info.user.map(|user| user.name);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Asks for the transcript of a recording that waits, then reads the briefing again.
    fn transcribe(&mut self, path: String, cx: &mut Context<Self>) {
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().process_media(workspace.id(), &path)
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if let Err(error) = answer {
                    this.workspace.update(cx, |_, cx| {
                        cx.emit(Changed::Failed {
                            message: error.message.into(),
                        });
                    });
                }
                this.load(cx);
            })
            .ok();
        })
        .detach();
    }
}

/// The greeting of the hour: "Good morning", "Good afternoon" or "Good evening".
pub fn greeting(hour: u32) -> &'static str {
    match hour {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

/// The kind of a file by its name, for the icons of the lists that name files by path.
pub fn kind_of_path(path: &str) -> Kind {
    let extension = paths::basename(path)
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "md" | "markdown" => Kind::Note,
        "mp3" | "wav" | "m4a" | "ogg" | "flac" | "aac" => Kind::Audio,
        "mp4" | "mov" | "webm" | "mkv" => Kind::Video,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => Kind::Image,
        "pdf" => Kind::Pdf,
        "docx" | "pptx" | "xlsx" | "xlsm" | "csv" | "tsv" | "txt" => Kind::Document,
        _ if path.is_empty() => Kind::Folder,
        _ => Kind::Other,
    }
}

/// The band of home and of a folder's page: the deepest teal, with text on it.
pub fn band(palette: &Palette) -> Div {
    div()
        .w_full()
        .p(px(24.))
        .rounded(theme::RADIUS_LG)
        .bg(palette.band)
        .text_color(palette.on_band)
}

/// A rule over the band, and the figures of a band below it.
///
/// A figure that is not known yet (the briefing has not come in, or failed) shows a dash.
pub fn figures(figures: &[(String, Option<u64>)], palette: &Palette) -> Div {
    let mut row = div()
        .flex()
        .gap(px(24.))
        .pt(px(16.))
        .border_t_1()
        .border_color(palette.on_band_muted.opacity(0.3));
    for (label, value) in figures {
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(theme::TEXT_FIGURE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.05))
                        .child(SharedString::from(
                            value.map_or_else(|| "–".to_owned(), |value| value.to_string()),
                        )),
                )
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.on_band_muted)
                        .child(SharedString::from(label.clone())),
                ),
        );
    }
    row
}

/// A card that is a row of a list: what it is, its title, and what it says under it.
pub fn revision_row(index: usize, revision: &Revision, palette: &Palette) -> AnyElement {
    let path = revision.path.clone().unwrap_or_default();
    let title = if path.is_empty() {
        "A file".to_owned()
    } else {
        paths::note_title(&path).to_owned()
    };
    let who = revision
        .by
        .as_ref()
        .map_or("Changed outside Otake".to_owned(), |by| {
            format!("{} by {}", action_word(&revision.action), by.name)
        });
    let line = format!("{who} · {}", relative_time(revision.time, now_ms()));
    let icon = ui::icon(
        ui::kind_icon(kind_of_path(&path), false),
        px(18.),
        palette.icon,
    );
    div()
        .id(("since", index))
        .w_full()
        .min_h(theme::ROW_H)
        .py(px(8.))
        .flex()
        .items_center()
        .gap(px(12.))
        .cursor_pointer()
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(theme::TEXT_UI)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.text)
                        .child(SharedString::from(title)),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.text_muted)
                        .child(SharedString::from(line)),
                ),
        )
        .into_any_element()
}

/// The word for what a change did, as a person reads it before "by".
fn action_word(action: &str) -> &'static str {
    match action {
        "created" => "Created",
        "moved" => "Moved",
        "deleted" => "Deleted",
        "restored" => "Restored",
        _ => "Edited",
    }
}

/// A card with a rounded surface and the raised elevation.
pub fn card(palette: &Palette) -> Div {
    div()
        .w_full()
        .p(px(20.))
        .rounded(theme::RADIUS_LG)
        .bg(palette.bg_elev)
        .shadow(palette.shadow())
}

/// A section's title above its card: 15px, weight 600.
pub fn heading(text: &str, palette: &Palette) -> Div {
    div()
        .text_size(theme::TEXT_UI)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.text)
        .child(SharedString::from(text.to_owned()))
}

impl Render for HomeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let (name, can_write) = {
            let workspace = self.workspace.read(cx);
            (workspace.info.name.clone(), workspace.info.can_write())
        };
        let now = chrono::Local::now();
        let date = now.format("%A, %B %-d").to_string();
        let hour = now.format("%H").to_string().parse().unwrap_or(12);
        let hello = match &self.person {
            Some(person) => format!("{}, {person}", greeting(hour)),
            None => greeting(hour).to_owned(),
        };
        let mut column = div()
            .w_full()
            .max_w(theme::CARD_PAGE_W)
            .mx_auto()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(24.));

        // The band always shows; before the briefing comes in, its figures are dashes.
        let figures_row: Vec<(String, Option<u64>)> = match &self.briefing {
            Some(briefing) => briefing
                .figures
                .iter()
                .map(|figure| (figure.label.clone(), Some(figure.value)))
                .collect(),
            None => FIGURES
                .iter()
                .map(|label| ((*label).to_owned(), None))
                .collect(),
        };
        column = column.child(
            band(&palette)
                .child(
                    div()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(palette.on_band_muted)
                        .child(SharedString::from(format!("{date} · {name}"))),
                )
                .child(
                    div()
                        .mt(px(6.))
                        .text_size(theme::TEXT_TITLE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .line_height(relative(1.2))
                        .child(SharedString::from(hello)),
                )
                .child(div().mt(px(20.)).child(figures(&figures_row, &palette))),
        );

        if let Some(error) = &self.error {
            column = column.child(ui::notice(error.clone(), ui::Tone::Danger, None, cx));
        }
        let Some(briefing) = self.briefing.clone() else {
            if self.error.is_none() {
                column = column.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(palette.text_muted)
                        .child(ui::spinner(px(12.), palette.accent))
                        .child("Loading…"),
                );
            }
            return div()
                .id("home")
                .size_full()
                .overflow_y_scroll()
                .child(column);
        };

        if can_write {
            column = column.child(self.quick_actions(&palette));
        }

        // The file being transcribed or described now, stage by stage.
        let job = self
            .workspace
            .read(cx)
            .status
            .as_ref()
            .map(|status| status.media.clone())
            .filter(|media| media.processing.is_some());
        if let Some(media) = job {
            let path = media.processing.clone().unwrap_or_default();
            column = column.child(card(&palette).child(heading("Working on", &palette)).child(
                div().mt(px(12.)).child(parts::job(
                    paths::basename(&path),
                    media.progress,
                    &media.stages,
                    media.stage,
                    &palette,
                )),
            ));
        }

        for (index, run) in briefing.views.iter().enumerate() {
            let shown = parts::card(
                run,
                &[],
                &Default::default(),
                false,
                &self.handlers,
                &Arrivals::default(),
                cx,
            );
            column = column.child(div().id(("view", index)).child(shown));
        }
        for (index, card) in self.cards.iter().enumerate() {
            column = column.child(div().id(("plugin-card", index)).child(card.clone()));
        }

        if !briefing.tasks.is_empty() {
            column = column.child(self.needs(&briefing, &palette));
        }
        if !briefing.waiting.is_empty() {
            column = column.child(self.waiting(&briefing, &palette, cx));
        }

        if !briefing.since.is_empty() {
            let since_title = if briefing.recent {
                "Since yesterday"
            } else {
                "Latest changes"
            };
            let mut rows = div().flex().flex_col();
            for (index, revision) in briefing.since.iter().enumerate() {
                rows = rows.child(revision_row(index, revision, &palette));
            }
            column = column.child(
                card(&palette)
                    .child(heading(since_title, &palette))
                    .child(div().mt(px(8.)).child(rows)),
            );
        } else if briefing.waiting.is_empty() {
            // No history yet: a new, empty workspace, or a folder of notes that was just opened.
            let (line, more) = if self.workspace.read(cx).entries.is_empty() {
                (
                    "Nothing here yet.",
                    "Write a note or upload a file, and this page starts to fill.",
                )
            } else {
                (
                    "Nothing has changed yet.",
                    "What is written, uploaded or transcribed from now on is listed here.",
                )
            };
            column = column.child(
                card(&palette)
                    .child(div().text_color(palette.text).child(line))
                    .child(div().mt(px(4.)).text_color(palette.text_muted).child(more)),
            );
        }
        div()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            .child(column)
    }
}

/// The three figures of the band, in the order `GET /briefing` gives them.
const FIGURES: [&str; 3] = ["Action items", "Spellings to check", "Not transcribed"];

impl HomeView {
    /// Three cards: New note, Upload and Today.
    fn quick_actions(&self, palette: &Palette) -> Div {
        let actions: [(&str, IconName); 3] = [
            ("New note", IconName::FilePlus),
            ("Upload", IconName::Upload),
            ("Today", IconName::CalendarDays),
        ];
        let mut row = div().flex().gap(px(12.));
        for (index, (label, icon)) in actions.into_iter().enumerate() {
            let workspace = self.workspace.clone();
            let tile = div()
                .id(("quick", index))
                .flex_1()
                .min_w_0()
                .p(px(16.))
                .rounded(theme::RADIUS_LG)
                .bg(palette.bg_elev)
                .shadow(palette.shadow())
                .cursor_pointer()
                .flex()
                .flex_col()
                .gap(px(14.))
                .hover(|style| style.bg(palette.bg_hover))
                .on_click(move |_: &ClickEvent, window, cx| match index {
                    0 => {
                        workspace.update(cx, |workspace, cx| workspace.create_note("", window, cx))
                    }
                    1 => upload(&workspace, window, cx),
                    _ => workspace.update(cx, |workspace, cx| workspace.open_daily(window, cx)),
                })
                .child(
                    div()
                        .size(px(32.))
                        .rounded(theme::RADIUS)
                        .bg(palette.accent_soft)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(ui::icon(icon, px(18.), palette.accent_text)),
                )
                .child(
                    div()
                        .text_size(theme::TEXT_UI)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.text)
                        .child(label),
                );
            row = row.child(tile);
        }
        row
    }

    /// The card of what the agent needs a person for: a row per run, and the way to the tasks.
    fn needs(&self, briefing: &Briefing, palette: &Palette) -> Div {
        let mut rows = div().flex().flex_col();
        for (index, task) in briefing.tasks.iter().enumerate() {
            let what = task
                .question
                .as_ref()
                .map(|question| question.text.clone())
                .or_else(|| task.error.clone())
                .or_else(|| task.needs.clone())
                .unwrap_or_default();
            let line = match &task.schedule {
                Some(schedule) => format!("{} · {what}", schedule.title),
                None => what,
            };
            let workspace = self.workspace.clone();
            rows = rows.child(
                div()
                    .w_full()
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(palette.border_table)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(theme::TEXT_UI)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(palette.text)
                                    .child(SharedString::from(task.name().to_owned())),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(theme::TEXT_CAPTION)
                                    .text_color(palette.text_muted)
                                    .child(SharedString::from(line)),
                            ),
                    )
                    .child(
                        Button::new(("needs-open", index))
                            .label("Open")
                            .ghost()
                            .on_click(move |_, cx| {
                                workspace.update(cx, |workspace, cx| workspace.open_tasks(cx));
                            }),
                    ),
            );
        }
        card(palette)
            .child(heading("The agent needs you", palette))
            .child(div().mt(px(8.)).child(rows))
    }

    /// "Waiting for you": the files with a spellings check or a transcript to make. Review opens
    /// the file; Transcribe starts the transcript.
    fn waiting(&self, briefing: &Briefing, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let view = cx.entity().downgrade();
        let workspace = self.workspace.clone();
        let act: WaitingAct = Rc::new(move |path: &str, act: &str, cx: &mut App| {
            if act == "transcribe" {
                let path = path.to_owned();
                view.update(cx, |this, cx| this.transcribe(path, cx)).ok();
            } else {
                workspace.update(cx, |workspace, cx| workspace.open_path(path, cx));
            }
        });
        waiting_card(&briefing.waiting, palette, act)
    }
}

/// What a row of "Waiting for you" does: the path of its file, and `review` or `transcribe`.
pub type WaitingAct = Rc<dyn Fn(&str, &str, &mut App)>;

/// The card of "Waiting for you": a row per file, with its action.
pub fn waiting_card(items: &[Waiting], palette: &Palette, act: WaitingAct) -> Div {
    let mut rows = div().flex().flex_col();
    for (index, item) in items.iter().enumerate() {
        let (label, kind) = if item.act == "transcribe" {
            ("Transcribe", "transcribe")
        } else {
            ("Review", "review")
        };
        let (path, act) = (item.path.clone(), act.clone());
        let action = Button::new(("waiting-act", index))
            .label(label)
            .ghost()
            .on_click(move |_, cx| act(&path, kind, cx));
        rows = rows.child(
            div()
                .w_full()
                .py(px(10.))
                .flex()
                .items_center()
                .gap(px(12.))
                .border_b_1()
                .border_color(palette.border_table)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(theme::TEXT_UI)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(palette.text)
                                .child(SharedString::from(item.title.clone())),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(theme::FONT_MONO)
                                .text_size(theme::TEXT_CAPTION)
                                .text_color(palette.text_muted)
                                .child(SharedString::from(item.path.clone())),
                        ),
                )
                .child(action),
        );
    }
    card(palette)
        .child(heading("Waiting for you", palette))
        .child(div().mt(px(8.)).child(rows))
}

/// Picks files on this computer and uploads them to the root of the workspace.
fn upload(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: true,
        prompt: None,
    });
    let workspace = workspace.clone();
    window
        .spawn(cx, async move |cx| {
            if let Ok(Ok(Some(files))) = picked.await {
                workspace
                    .update_in(cx, |workspace, window, cx| {
                        workspace.upload_files(files, Some(String::new()), window, cx);
                    })
                    .ok();
            }
        })
        .detach();
}
