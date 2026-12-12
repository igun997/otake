//! The settings of the workspace and of this app: a dialog with the section
//! list on the left and the active section on the right. From
//! `web/src/lib/dialogs/SettingsDialog.svelte`.

pub mod mcp;
pub mod servers;
pub mod sync;
pub mod tokens;

mod about;
mod agent;
mod appearance;
mod browser;
mod chat;
mod draft;
mod engine;
mod files;
mod mail;
mod media;
mod members;
mod plugin_listing;
mod plugins;
mod requirements;
mod server;
mod speech;
mod storage;
mod terms;
mod vault;
mod workspace_plugins;

use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AnyElement, AnyView, App, ClickEvent, Context, Div, Entity, FocusHandle, Hsla,
    KeyDownEvent, SharedString, Subscription, Window,
};

use crate::api::{ApiError, AppInfo, Settings};
use crate::app::OtakeContext as _;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    close_modal, field_hint, notice, open_modal, show_toast, spinner, Button, Modal, ModalSize,
    Select, SelectOption, ToastKind, Tone,
};
use crate::updates::Updates;
use crate::workspace::Workspace;

use self::draft::{DraftEvent, SettingsDraft};
pub use self::requirements::{card as requirement_card, list as requirement_list, Requirements};

/// The sections, by the id the web UI gives them, in the order of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Section {
    Engine,
    Media,
    Speech,
    Chat,
    Agent,
    Vault,
    Files,
    Sync,
    WorkspacePlugins,
    Members,
    Mail,
    Storage,
    Browser,
    Requirements,
    Tokens,
    Mcp,
    Plugins,
    Servers,
    Appearance,
    About,
}

const GROUPS: [(&str, &[Section]); 3] = [
    (
        "Workspace",
        &[
            Section::Engine,
            Section::Media,
            Section::Speech,
            Section::Chat,
            Section::Agent,
            Section::Vault,
            Section::Files,
            Section::Sync,
            Section::WorkspacePlugins,
        ],
    ),
    // What an Otake server has and this app does not: managed through a connection to one.
    (
        "Server",
        &[Section::Members, Section::Mail, Section::Storage],
    ),
    (
        "This Otake",
        &[
            Section::Browser,
            Section::Requirements,
            Section::Tokens,
            Section::Mcp,
            Section::Plugins,
            Section::Servers,
            Section::Appearance,
            Section::About,
        ],
    ),
];

impl Section {
    fn id(self) -> &'static str {
        match self {
            Section::Engine => "sec-engine",
            Section::Media => "sec-media",
            Section::Speech => "sec-speech",
            Section::Chat => "sec-chat",
            Section::Agent => "sec-agent",
            Section::Vault => "sec-vault",
            Section::Browser => "sec-browser",
            Section::Files => "sec-files",
            Section::WorkspacePlugins => "sec-workspace-plugins",
            Section::Sync => "sec-sync",
            Section::Members => "sec-members",
            Section::Mail => "sec-mail",
            Section::Storage => "sec-storage",
            Section::Requirements => "sec-requirements",
            Section::Tokens => "sec-tokens",
            Section::Plugins => "sec-plugins",
            Section::Mcp => "sec-mcp",
            Section::Servers => "sec-servers",
            Section::Appearance => "sec-appearance",
            Section::About => "sec-about",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Section::Engine => "Knowledge engine",
            Section::Media => "Media",
            Section::Speech => "Speech to text",
            Section::Chat => "Chat model",
            Section::Agent => "Agent",
            Section::Vault => "Vault",
            Section::Browser => "Browser",
            Section::Files => "Files",
            Section::WorkspacePlugins => "Plugins",
            Section::Sync => "Sync",
            Section::Members => "Members",
            Section::Mail => "Email",
            Section::Storage => "Storage",
            Section::Requirements => "Requirements",
            Section::Tokens => "Access tokens",
            Section::Plugins => "Plugin marketplace",
            Section::Mcp => "AI agents (MCP)",
            Section::Servers => "Servers",
            Section::Appearance => "Appearance",
            Section::About => "About",
        }
    }

    fn from_id(id: &str) -> Option<Section> {
        GROUPS
            .iter()
            .flat_map(|(_, sections)| sections.iter().copied())
            .find(|section| section.id() == id)
    }

    /// Appearance and About stay usable for everyone: they are not the workspace's settings.
    fn local(self) -> bool {
        matches!(self, Section::Appearance | Section::About)
    }

    /// The section manages a server this Otake is connected to.
    fn of_server(self) -> bool {
        matches!(self, Section::Members | Section::Mail | Section::Storage)
    }
}

/// Open the settings, on the section with the id `section` (as in the web
/// UI: `sec-engine`, `sec-sync`, ...) when one is given.
pub fn open(
    workspace: &Entity<Workspace>,
    section: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) {
    let active = section
        .and_then(Section::from_id)
        .unwrap_or(Section::Engine);
    let body = cx.new(|cx| SettingsDialog::new(workspace.clone(), active, window, cx));
    open_modal(
        window,
        cx,
        Modal::new("Settings")
            .size(ModalSize::Settings)
            .bare()
            .body(body),
    );
}

/// The settings dialog. It reads the settings once per opening; Cancel
/// closes it and drops what was edited.
pub struct SettingsDialog {
    workspace: Entity<Workspace>,
    requirements: Entity<Requirements>,
    active: Section,
    /// `None` until the app and the settings answered.
    loaded: Option<Loaded>,
    error: Option<SharedString>,
    saving: bool,
    /// The sections that are views of their own, created when first shown.
    views: HashMap<Section, AnyView>,
    /// The server the Members, Email and Storage sections act on, once one of them was shown.
    server: Option<Entity<server::ServerTarget>>,
    /// The section drawn last: coming to a server section reads the connections again.
    shown: Option<Section>,
    nav_focus: HashMap<Section, FocusHandle>,
    _observing: Vec<Subscription>,
}

struct Loaded {
    app: AppInfo,
    /// The settings as the server has them: the form is dirty when its payload differs.
    saved: Settings,
    draft: Entity<SettingsDraft>,
    engine: Entity<engine::EngineForm>,
    media: Entity<media::MediaForm>,
    speech: Entity<speech::SpeechForm>,
    chat: Entity<chat::ChatForm>,
    agent: Entity<agent::AgentForm>,
    files: Entity<files::FilesForm>,
    _draft: Vec<Subscription>,
}

impl SettingsDialog {
    fn new(
        workspace: Entity<Workspace>,
        active: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SettingsDialog {
        let requirements = cx.new(Requirements::new);
        let observing = vec![
            cx.observe(&requirements, |_, _, cx| cx.notify()),
            cx.observe(&workspace, |_, _, cx| cx.notify()),
            cx.observe_global::<Updates>(|_, cx| cx.notify()),
        ];
        let mut dialog = SettingsDialog {
            workspace,
            requirements,
            active,
            loaded: None,
            error: None,
            saving: false,
            views: HashMap::new(),
            server: None,
            shown: None,
            nav_focus: GROUPS
                .iter()
                .flat_map(|(_, sections)| sections.iter().copied())
                .map(|section| (section, cx.focus_handle()))
                .collect(),
            _observing: observing,
        };
        dialog.load(window, cx);
        dialog
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let api = cx.api();
        let workspace_id = self.workspace.read(cx).id().to_owned();
        let app = api.app();
        let settings = api.settings(&workspace_id);
        let this = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let answer: Result<(AppInfo, Settings), ApiError> =
                    async { Ok((app.await?, settings.await?)) }.await;
                this.update_in(cx, |this, window, cx| {
                    match answer {
                        Ok((app, settings)) => this.ready(app, settings, window, cx),
                        Err(e) => this.error = Some(e.message.into()),
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
    }

    fn ready(
        &mut self,
        app: AppInfo,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editable = app.admin;
        let saved = settings.clone();
        let draft = cx.new(|_| SettingsDraft::new(settings));
        let observing = vec![
            cx.observe(&draft, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &draft,
                window,
                |this: &mut Self, _, _: &DraftEvent, window, cx| {
                    this.save(window, cx);
                },
            ),
        ];
        let requirements = self.requirements.clone();
        let workspace = self.workspace.clone();
        let workspace_id = workspace.read(cx).id().to_owned();
        let engine = cx.new(|cx| {
            engine::EngineForm::new(draft.clone(), requirements.clone(), editable, window, cx)
        });
        let media = cx.new(|_| media::MediaForm::new(draft.clone(), editable));
        let speech = cx.new(|cx| {
            speech::SpeechForm::new(
                draft.clone(),
                requirements.clone(),
                editable,
                workspace.clone(),
                window,
                cx,
            )
        });
        let chat = cx.new(|cx| {
            chat::ChatForm::new(draft.clone(), workspace, workspace_id, editable, window, cx)
        });
        let agent = cx.new(|cx| agent::AgentForm::new(draft.clone(), editable, window, cx));
        let files = cx.new(|cx| files::FilesForm::new(draft.clone(), editable, window, cx));
        if let Some(handle) = self.nav_focus.get(&self.active) {
            window.focus(handle, cx);
        }
        self.loaded = Some(Loaded {
            app,
            saved,
            draft,
            engine,
            media,
            speech,
            chat,
            agent,
            files,
            _draft: observing,
        });
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(loaded) = self.loaded.as_ref() else {
            return;
        };
        let draft = loaded.draft.read(cx);
        if self.saving || !draft.can_save() || !draft.is_dirty(&loaded.saved) {
            return;
        }
        let payload = draft.to_payload();
        self.saving = true;
        let workspace = self.workspace.clone();
        let workspace_id = workspace.read(cx).id().to_owned();
        let call = cx.api().save_settings(&workspace_id, &payload);
        let this = cx.weak_entity();
        cx.notify();
        window
            .spawn(cx, async move |cx| {
                let answer = call.await;
                this.update_in(cx, |this, window, cx| match answer {
                    Ok(saved) => {
                        workspace.update(cx, |workspace, cx| workspace.set_settings(saved, cx));
                        show_toast(window, cx, ToastKind::Ok, "Settings saved.");
                        close_modal(window, cx);
                    }
                    Err(e) => {
                        this.saving = false;
                        show_toast(window, cx, ToastKind::Error, e.message);
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
    }

    /// Create the view of a section that is shown for the first time.
    fn ensure_view(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if self.views.contains_key(&section) {
            return;
        }
        let workspace = self.workspace.clone();
        let view: AnyView = match section {
            Section::Members => {
                let target = self.server_target(window, cx);
                cx.new(|cx| members::MembersSection::new(target, window, cx))
                    .into()
            }
            Section::Mail => {
                let target = self.server_target(window, cx);
                cx.new(|cx| mail::MailSection::new(target, window, cx))
                    .into()
            }
            Section::Storage => {
                let target = self.server_target(window, cx);
                cx.new(|cx| storage::StorageSection::new(target, window, cx))
                    .into()
            }
            Section::Sync => cx
                .new(|cx| sync::SyncSection::new(workspace, window, cx))
                .into(),
            Section::Mcp => cx
                .new(|cx| mcp::McpSection::new(workspace, window, cx))
                .into(),
            Section::Plugins => cx
                .new(|cx| plugins::PluginsSection::new(workspace, window, cx))
                .into(),
            Section::WorkspacePlugins => cx
                .new(|cx| workspace_plugins::WorkspacePluginsSection::new(workspace, window, cx))
                .into(),
            Section::Servers => cx
                .new(|cx| servers::ServersSection::new(workspace, window, cx))
                .into(),
            Section::Tokens => cx
                .new(|cx| tokens::TokensSection::new(workspace, window, cx))
                .into(),
            Section::Vault => cx
                .new(|cx| vault::VaultSection::new(workspace, window, cx))
                .into(),
            Section::Browser => {
                let requirements = self.requirements.clone();
                cx.new(|cx| browser::BrowserSection::new(workspace, requirements, window, cx))
                    .into()
            }
            _ => return,
        };
        self.views.insert(section, view);
    }

    /// The server the server sections share. Its "connect" buttons lead to Servers.
    fn server_target(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<server::ServerTarget> {
        if let Some(target) = &self.server {
            return target.clone();
        }
        let workspace = self.workspace.clone();
        let target = cx.new(|cx| server::ServerTarget::new(&workspace, cx));
        self._observing.push(cx.subscribe_in(
            &target,
            window,
            |this: &mut Self, _, _: &server::ShowServers, _, cx| {
                this.active = Section::Servers;
                cx.notify();
            },
        ));
        self.server = Some(target.clone());
        target
    }

    fn nav_item(
        section: Section,
        active: Section,
        focus: FocusHandle,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = cx.palette().clone();
        let selected = section == active;
        div()
            .id(("nav", section as usize))
            .flex()
            .items_center()
            .h(px(28.))
            .px(px(10.))
            .rounded(theme::RADIUS)
            .text_size(theme::TEXT_UI)
            .font_weight(if selected {
                gpui_kit::FontWeight::SEMIBOLD
            } else {
                gpui_kit::FontWeight::MEDIUM
            })
            .text_color(if selected { p.text } else { p.text_sidebar })
            .when(selected, |item| item.bg(p.bg_active))
            .when(!selected, |item| item.hover(|item| item.bg(p.bg_hover)))
            .cursor_pointer()
            .truncate()
            .track_focus(&focus.tab_stop(true))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.active = section;
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    this.active = section;
                    cx.notify();
                }
            }))
            .child(section.label())
    }

    fn section_body(
        &self,
        section: Section,
        loaded: &Loaded,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let admin = loaded.app.admin;
        match section {
            Section::Engine => loaded.engine.clone().into_any_element(),
            Section::Media => loaded.media.clone().into_any_element(),
            Section::Speech => loaded.speech.clone().into_any_element(),
            Section::Chat => loaded.chat.clone().into_any_element(),
            Section::Agent => loaded.agent.clone().into_any_element(),
            Section::Files => loaded.files.clone().into_any_element(),
            Section::Requirements => {
                requirements::list(&self.requirements, admin, cx).into_any_element()
            }
            Section::Appearance => appearance::render(cx).into_any_element(),
            Section::About => about::render(&self.workspace, cx).into_any_element(),
            Section::Sync
            | Section::Mcp
            | Section::WorkspacePlugins
            | Section::Plugins
            | Section::Servers
            | Section::Tokens
            | Section::Vault
            | Section::Browser
            | Section::Members
            | Section::Mail
            | Section::Storage => match self.views.get(&section) {
                Some(view) => view.clone().into_any_element(),
                None => div().into_any_element(),
            },
        }
    }
}

impl Render for SettingsDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if let Some(error) = self.error.clone() {
            div()
                .px(px(40.))
                .py(px(36.))
                .child(notice(error, Tone::Danger, None, cx))
                .into_any_element()
        } else if self.loaded.is_none() {
            let muted = cx.palette().text_muted;
            div()
                .px(px(40.))
                .py(px(36.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(spinner(px(12.), muted))
                        .child(field_hint("Loading settings…", cx)),
                )
                .into_any_element()
        } else {
            let admin = self.loaded.as_ref().is_some_and(|loaded| loaded.app.admin);
            if !self.active.local() && (admin || self.active == Section::WorkspacePlugins) {
                // A server may have been added or removed under Servers since.
                if self.shown != Some(self.active) && self.active.of_server() {
                    if let Some(target) = &self.server {
                        target.update(cx, |target, cx| target.load(cx));
                    }
                }
                self.ensure_view(self.active, window, cx);
            }
            self.shown = Some(self.active);
            self.layout(window, cx).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(body)
    }
}

impl SettingsDialog {
    /// The frame of a loaded dialog: the section list (or a select when the
    /// window is narrow), the active section, and the save bar.
    fn layout(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = cx.palette().clone();
        let width = ModalSize::Settings.width(window.viewport_size());
        let narrow = width < px(720.);
        let pad_x = if width >= px(960.) { px(60.) } else { px(40.) };
        let active = self.active;
        let Some(loaded) = self.loaded.as_ref() else {
            return div();
        };
        let admin = loaded.app.admin;
        let draft = loaded.draft.read(cx);
        let can_save = !self.saving && draft.can_save() && draft.is_dirty(&loaded.saved);
        let saving = self.saving;
        let this = cx.weak_entity();

        let mut nav = div()
            .id("settings-nav")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(240.))
            .min_h_0()
            .px(px(8.))
            .py(px(12.))
            .bg(p.bg_sidebar)
            .overflow_y_scrollbar();
        for (index, (group, sections)) in GROUPS.iter().enumerate() {
            nav = nav.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(30.))
                    .px(px(10.))
                    .text_size(theme::TEXT_SMALL)
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(p.text_faint)
                    .when(index > 0, |group_row| group_row.mt(px(12.)))
                    .child(*group),
            );
            for section in sections.iter().copied() {
                nav = nav.child(Self::nav_item(
                    section,
                    active,
                    self.nav_focus[&section].clone(),
                    cx,
                ));
            }
        }

        let mut column = div().flex().flex_col().gap(px(12.)).min_w_0();
        if !admin && !active.local() {
            column = column.child(notice(
                "Only an administrator can change these settings, so they are shown read-only.",
                Tone::Neutral,
                None,
                cx,
            ));
        }
        let section_box = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .min_w_0()
            .child(crate::ui::section_title(active.label(), cx))
            .child(self.section_body(active, loaded, cx));
        column = column.child(section_box);

        let pane = div()
            .id("settings-pane")
            .flex_1()
            .min_h_0()
            .px(pad_x)
            .pt(px(36.))
            .pb(px(32.))
            .overflow_y_scrollbar()
            .child(column);

        let savebar = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .px(pad_x)
            .py(px(12.))
            .border_t_1()
            .border_color(p.border)
            .child(
                Button::new("settings-cancel")
                    .label(if admin { "Cancel" } else { "Close" })
                    .on_click(close_modal),
            )
            .when(admin, |bar| {
                bar.child(
                    Button::new("settings-save")
                        .label("Save")
                        .primary()
                        .busy(saving)
                        .disabled(!can_save)
                        .on_click(move |window, cx| {
                            let _ = this.update(cx, |dialog, cx| dialog.save(window, cx));
                        }),
                )
            });

        let content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(p.bg_modal)
            .child(pane)
            .child(savebar);

        if narrow {
            let options = GROUPS
                .iter()
                .flat_map(|(_, sections)| sections.iter().copied())
                .map(|section| {
                    let this = cx.weak_entity();
                    SelectOption::new(section.label(), section == active, move |_, cx| {
                        let _ = this.update(cx, |dialog, cx| {
                            dialog.active = section;
                            cx.notify();
                        });
                    })
                })
                .collect();
            let choice = Select::new("settings-section", active.label(), options);
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(div().mt(px(12.)).mr(px(56.)).ml(pad_x).child(choice))
                .child(content)
        } else {
            div().flex().flex_1().min_h_0().child(nav).child(content)
        }
    }
}

/// A field that edits the draft. The text of the field goes to `write` on
/// every change. The state and its subscription are returned: the caller
/// keeps both for as long as the field is shown.
pub(super) fn text_input<T: 'static>(
    value: String,
    placeholder: impl Into<SharedString>,
    masked: bool,
    draft: &Entity<SettingsDraft>,
    write: impl Fn(&mut SettingsDraft, String) + 'static,
    window: &mut Window,
    cx: &mut Context<T>,
) -> (Entity<InputState>, Subscription) {
    let placeholder = placeholder.into();
    let state = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(value)
            .placeholder(placeholder)
            .masked(masked)
            .submit_on_enter(true)
    });
    let draft = draft.clone();
    let subscription = cx.subscribe_in(
        &state,
        window,
        move |_: &mut T, state: &Entity<InputState>, event: &InputEvent, _, cx| match event {
            InputEvent::Change => {
                let text = state.read(cx).value().to_string();
                draft.update(cx, |draft, cx| {
                    write(draft, text);
                    cx.notify();
                });
            }
            InputEvent::PressEnter { .. } => {
                draft.update(cx, |_, cx| cx.emit(DraftEvent::Submit));
            }
            _ => {}
        },
    );
    (state, subscription)
}

/// Whether `text` is an absolute address, as the web's `type="url"` fields
/// take it. Empty is allowed: the field is optional.
pub(super) fn valid_url(text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() {
        return true;
    }
    match text.split_once("://") {
        Some((scheme, rest)) => {
            !scheme.is_empty()
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
                && !rest.is_empty()
                && !text.contains(char::is_whitespace)
        }
        None => false,
    }
}

/// The text under a setting's name: 12 px, muted, or in `color`.
pub(super) fn description(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .min_w_0()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .text_color(color)
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::{valid_url, Section};

    #[test]
    fn urls_are_absolute_or_empty() {
        assert!(valid_url(""));
        assert!(valid_url("http://127.0.0.1:8767"));
        assert!(valid_url("https://api.openai.com/v1"));
        assert!(!valid_url("api.openai.com/v1"));
        assert!(!valid_url("https://"));
        assert!(!valid_url("https://with space.example.com"));
    }

    #[test]
    fn sections_are_found_by_the_web_ids() {
        assert_eq!(Section::from_id("sec-engine"), Some(Section::Engine));
        assert_eq!(Section::from_id("sec-about"), Some(Section::About));
        assert_eq!(Section::from_id("sec-nothing"), None);
    }

    #[test]
    fn only_this_browsers_sections_stay_editable_for_a_non_admin() {
        assert!(Section::Appearance.local());
        assert!(Section::About.local());
        assert!(!Section::from_id("sec-engine").unwrap().local());
        assert!(!Section::from_id("sec-sync").unwrap().local());
        assert!(!Section::from_id("sec-servers").unwrap().local());
    }
}
