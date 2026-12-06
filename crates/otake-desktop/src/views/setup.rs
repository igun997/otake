//! The first-run setup of a workspace, shown while its settings say that the
//! setup is not done: the four steps of `web/src/lib/views/Setup.svelte`, with
//! the forms it embeds (`EngineForm`, `MediaForm`, `SpeechForm`, `ChatForm`).
//! Nothing is saved until the last step, or until "Skip setup".

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, relative, App, AsyncApp, AsyncWindowContext, Context, Div, Entity, FontWeight,
    SharedString, Subscription, WeakEntity, Window,
};
use serde_json::{Map, Value};

use crate::api::{Requirement, RequirementStatus, Settings};
use crate::app::{AppModel, OtakeContext};
use crate::assets::IconName;
use crate::dialogs::settings as settings_dialog;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    self, show_toast, Button, Segmented, Select, SelectOption, Switch, TextField, ToastKind, Tone,
};
use crate::workspace::Workspace;

const TITLES: [&str; 4] = [
    "Requirements",
    "Knowledge engine",
    "Media",
    "Ready to start",
];
const NOT_SET_UP: &str = "This workspace is not set up yet. An administrator has to finish its setup before it can be used.";
const SERVER_HINT: &str = "Set by the server";
const ENV_HINT: &str = "Set by the server's environment";

/// Which knowledge engine the settings choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Managed,
    External,
    Builtin,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Managed, Engine::External, Engine::Builtin];

    pub fn label(self) -> &'static str {
        match self {
            Engine::Managed => "uteke (managed)",
            Engine::External => "uteke (external server)",
            Engine::Builtin => "Built-in keyword search",
        }
    }
}

/// The engine the settings name.
pub fn engine_of(settings: &Settings) -> Engine {
    if settings.text("adapter.kind") == "builtin" {
        Engine::Builtin
    } else if settings.text("adapter.uteke.mode") == "external" {
        Engine::External
    } else {
        Engine::Managed
    }
}

/// Writes the choice of the engine: `builtin`, or `uteke` in the chosen mode.
pub fn choose_engine(settings: &mut Settings, engine: Engine) {
    match engine {
        Engine::Builtin => settings.set("adapter.kind", "builtin"),
        Engine::Managed | Engine::External => {
            settings.set("adapter.kind", "uteke");
            let mode = if engine == Engine::External {
                "external"
            } else {
                "managed"
            };
            settings.set("adapter.uteke.mode", mode);
        }
    }
}

/// The kinds of file that the media settings choose for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Image,
    Audio,
    Video,
}

impl Media {
    pub const ALL: [Media; 3] = [Media::Image, Media::Audio, Media::Video];

    pub fn key(self) -> &'static str {
        match self {
            Media::Image => "media.image",
            Media::Audio => "media.audio",
            Media::Video => "media.video",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Media::Image => "Images",
            Media::Audio => "Audio",
            Media::Video => "Video",
        }
    }

    /// What the choice does, as the setting row says it.
    pub fn detail(self, advanced: bool) -> &'static str {
        match (self, advanced) {
            (Media::Image, false) => "Indexed by file name and by the notes that embed the picture.",
            (Media::Image, true) => "The model describes each picture, and the description is indexed.",
            (Media::Audio, false) | (Media::Video, false) => {
                "Indexed by file name and by the notes that embed the file."
            }
            (Media::Audio, true) => {
                "Transcribed with the speech to text. With a chat model set, the transcript is also summarised."
            }
            (Media::Video, true) => {
                "Key frames go to the chat model, and the audio track is transcribed with the speech to text."
            }
        }
    }
}

/// Whether a kind of file is sent to the chat model (`advanced`), or only
/// indexed by its name (`reference`).
pub fn is_advanced(settings: &Settings, media: Media) -> bool {
    settings.text(media.key()) == "advanced"
}

/// Writes the choice of a kind of file.
pub fn set_advanced(settings: &mut Settings, media: Media, advanced: bool) {
    let mode = if advanced { "advanced" } else { "reference" };
    settings.set(media.key(), mode);
}

/// The mode of the speech to text: the local engine, a remote endpoint, or the
/// chat model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SttMode {
    Local,
    Remote,
    Chat,
}

impl SttMode {
    pub const ALL: [SttMode; 3] = [SttMode::Local, SttMode::Remote, SttMode::Chat];

    pub fn value(self) -> &'static str {
        match self {
            SttMode::Local => "local",
            SttMode::Remote => "remote",
            SttMode::Chat => "chat",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SttMode::Local => "Local (whisper.cpp)",
            SttMode::Remote => "Remote endpoint",
            SttMode::Chat => "Chat model",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            SttMode::Local => "Transcribes on this computer. Nothing leaves it.",
            SttMode::Remote => "Sends the audio to an OpenAI-compatible transcription endpoint.",
            SttMode::Chat => "Sends the audio to the chat model under Chat model.",
        }
    }
}

/// The speech to text mode the settings name. Local is the default.
pub fn stt_mode_of(settings: &Settings) -> SttMode {
    match settings.text("stt.mode") {
        "remote" => SttMode::Remote,
        "chat" => SttMode::Chat,
        _ => SttMode::Local,
    }
}

/// Whether the setup needs a chat model: a file is sent to it, or the speech to
/// text runs on it.
pub fn needs_chat(settings: &Settings) -> bool {
    Media::ALL.iter().any(|media| is_advanced(settings, *media))
        || stt_mode_of(settings) == SttMode::Chat
}

/// The label and tone of a requirement's state.
pub fn status_chip(status: RequirementStatus) -> (&'static str, Tone) {
    match status {
        RequirementStatus::Ok => ("Ready", Tone::Ok),
        RequirementStatus::Missing => ("Missing", Tone::Warn),
        RequirementStatus::Outdated => ("Outdated", Tone::Warn),
        RequirementStatus::Installing => ("Installing", Tone::Accent),
        RequirementStatus::Failed => ("Failed", Tone::Danger),
    }
}

/// The whisper models the local speech to text offers: the installed ones,
/// and the one the settings name even when it is not installed, so that saving
/// keeps it.
pub fn model_options(current: &str, installed: &[String]) -> Vec<String> {
    let mut options = installed.to_vec();
    if !current.is_empty() && !installed.iter().any(|name| name == current) {
        options.insert(0, current.to_owned());
    }
    options
}

/// The values the write-only fields hold. `None`: the user did not type in the
/// field, so the saved value stays. `Some("")`: the saved value is removed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Secrets {
    pub uteke: Option<String>,
    pub llm: Option<String>,
    pub stt: Option<String>,
}

/// What a save sends: the draft, with each typed secret in it and each
/// untouched one left out, so that the server keeps what it has.
pub fn payload(draft: &Settings, secrets: &Secrets) -> Settings {
    let mut body = draft.clone();
    put_secret(&mut body, "adapter.uteke.token", secrets.uteke.as_deref());
    put_secret(&mut body, "llm.api_key", secrets.llm.as_deref());
    put_secret(&mut body, "stt.remote.api_key", secrets.stt.as_deref());
    body
}

fn put_secret(settings: &mut Settings, path: &str, typed: Option<&str>) {
    match typed {
        Some(value) => settings.set(path, value),
        None => remove(settings, path),
    }
}

/// Takes a value out of the settings.
fn remove(settings: &mut Settings, path: &str) {
    let (parent, key) = path.rsplit_once('.').unwrap_or(("", path));
    let mut at = &mut settings.0;
    for part in parent.split('.').filter(|part| !part.is_empty()) {
        let Some(next) = at.get_mut(part) else {
            return;
        };
        at = next;
    }
    if let Some(object) = at.as_object_mut() {
        object.remove(key);
    }
}

/// Whether saving drops the saved key of an endpoint: the endpoint's address
/// changed and no new key is typed.
pub fn key_clears(key_set: bool, typed: Option<&str>, url: &str, saved_url: &str) -> bool {
    key_set && typed.is_none() && url != saved_url
}

/// The body of the chat model test: the endpoint fields the server does not
/// fix, and the key when one was typed.
pub fn llm_test_body(settings: &Settings, typed_key: Option<&str>) -> Value {
    let mut body = Map::new();
    if !settings.overridden("llm", "base_url") {
        body.insert("base_url".into(), settings.text("llm.base_url").into());
    }
    if !settings.overridden("llm", "model") {
        body.insert("model".into(), settings.text("llm.model").into());
    }
    if let (false, Some(key)) = (settings.overridden("llm", "api_key"), typed_key) {
        body.insert("api_key".into(), key.into());
    }
    Value::Object(body)
}

/// The lines of the last step: each choice as the user will read it.
pub fn summary(settings: &Settings) -> Vec<(&'static str, String)> {
    let advanced = |media: Media| {
        if is_advanced(settings, media) {
            "Advanced (multimodal AI)"
        } else {
            "Reference only"
        }
    };
    let model = settings.text("llm.model");
    let ai_model = match (needs_chat(settings), model.is_empty()) {
        (false, _) => "Not needed".to_owned(),
        (true, true) => "Not set yet (change it in Settings)".to_owned(),
        (true, false) => model.to_owned(),
    };
    vec![
        ("Knowledge engine", engine_of(settings).label().to_owned()),
        ("Images", advanced(Media::Image).to_owned()),
        ("Audio", advanced(Media::Audio).to_owned()),
        ("Video", advanced(Media::Video).to_owned()),
        ("Speech to text", stt_mode_of(settings).label().to_owned()),
        (
            "PDF text",
            if settings.flag("media.pdf_text") {
                "Extracted and indexed"
            } else {
                "Not extracted"
            }
            .to_owned(),
        ),
        ("AI model", ai_model),
    ]
}

/// The requirements as they were read from the server.
enum Checks {
    Pending,
    Loaded(Vec<Requirement>),
    Failed(SharedString),
}

/// Where a typed value goes.
#[derive(Clone, Copy)]
enum Bound {
    Text(&'static str),
    Number(&'static str),
    Secret(SecretKind),
}

#[derive(Clone, Copy)]
enum SecretKind {
    Uteke,
    Llm,
    Stt,
}

/// The text fields of the forms.
struct Fields {
    engine_binary: Entity<InputState>,
    engine_url: Entity<InputState>,
    uteke_token: Entity<InputState>,
    stt_language: Entity<InputState>,
    stt_url: Entity<InputState>,
    stt_key: Entity<InputState>,
    stt_model: Entity<InputState>,
    llm_url: Entity<InputState>,
    llm_key: Entity<InputState>,
    llm_model: Entity<InputState>,
    llm_frames: Entity<InputState>,
    llm_max_mb: Entity<InputState>,
    llm_language: Entity<InputState>,
}

/// The first-run setup of one workspace. It edits its own copy of the settings.
pub struct Setup {
    app: Entity<AppModel>,
    workspace: Entity<Workspace>,
    draft: Settings,
    secrets: Secrets,
    /// The endpoint addresses as the settings first had them: changing one
    /// drops the saved key.
    llm_base: String,
    stt_base: String,
    fields: Fields,
    checks: Checks,
    step: usize,
    saving: bool,
    testing: bool,
    /// Whether the chat model test passed, and what it said.
    test: Option<(bool, String)>,
    _subscriptions: Vec<Subscription>,
}

/// A text field, bound to where its text goes. The text is read on every change.
fn input(
    subscriptions: &mut Vec<Subscription>,
    value: &str,
    placeholder: &str,
    masked: bool,
    bound: Bound,
    window: &mut Window,
    cx: &mut Context<Setup>,
) -> Entity<InputState> {
    let state = cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(value)
            .placeholder(placeholder)
            .masked(masked)
    });
    subscriptions.push(cx.subscribe_in(
        &state,
        window,
        move |this: &mut Setup, state: &Entity<InputState>, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                let text = state.read(cx).value().to_string();
                this.bind(bound, &text, cx);
            }
        },
    ));
    state
}

impl Setup {
    pub fn new(
        workspace: Entity<Workspace>,
        app: Entity<AppModel>,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Setup {
        let mut subscriptions = vec![cx.observe(&workspace, |_, _, cx| cx.notify())];
        let s = &settings;
        let fields = Fields {
            engine_binary: input(
                &mut subscriptions,
                s.text("adapter.uteke.binary"),
                "Find it automatically",
                false,
                Bound::Text("adapter.uteke.binary"),
                window,
                cx,
            ),
            engine_url: input(
                &mut subscriptions,
                s.text("adapter.uteke.url"),
                "http://127.0.0.1:8767",
                false,
                Bound::Text("adapter.uteke.url"),
                window,
                cx,
            ),
            uteke_token: input(
                &mut subscriptions,
                "",
                saved_or(s.flag("adapter.uteke.token_set")),
                true,
                Bound::Secret(SecretKind::Uteke),
                window,
                cx,
            ),
            stt_language: input(
                &mut subscriptions,
                s.text("stt.language"),
                "Detect",
                false,
                Bound::Text("stt.language"),
                window,
                cx,
            ),
            stt_url: input(
                &mut subscriptions,
                s.text("stt.remote.base_url"),
                "https://api.openai.com/v1",
                false,
                Bound::Text("stt.remote.base_url"),
                window,
                cx,
            ),
            stt_key: input(
                &mut subscriptions,
                "",
                saved_or(s.flag("stt.remote.api_key_set")),
                true,
                Bound::Secret(SecretKind::Stt),
                window,
                cx,
            ),
            stt_model: input(
                &mut subscriptions,
                s.text("stt.remote.model"),
                "e.g. whisper-1",
                false,
                Bound::Text("stt.remote.model"),
                window,
                cx,
            ),
            llm_url: input(
                &mut subscriptions,
                s.text("llm.base_url"),
                "https://api.openai.com/v1",
                false,
                Bound::Text("llm.base_url"),
                window,
                cx,
            ),
            llm_key: input(
                &mut subscriptions,
                "",
                saved_or(s.flag("llm.api_key_set")),
                true,
                Bound::Secret(SecretKind::Llm),
                window,
                cx,
            ),
            llm_model: input(
                &mut subscriptions,
                s.text("llm.model"),
                "A multimodal chat model",
                false,
                Bound::Text("llm.model"),
                window,
                cx,
            ),
            llm_frames: input(
                &mut subscriptions,
                &s.number("llm.video_frames").to_string(),
                "",
                false,
                Bound::Number("llm.video_frames"),
                window,
                cx,
            ),
            llm_max_mb: input(
                &mut subscriptions,
                &s.number("llm.max_file_mb").to_string(),
                "",
                false,
                Bound::Number("llm.max_file_mb"),
                window,
                cx,
            ),
            llm_language: input(
                &mut subscriptions,
                s.text("llm.language"),
                "The model decides",
                false,
                Bound::Text("llm.language"),
                window,
                cx,
            ),
        };
        let llm_base = s.text("llm.base_url").to_owned();
        let stt_base = s.text("stt.remote.base_url").to_owned();

        let call = cx.api().requirements();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                this.checks = match answer {
                    Ok(list) => Checks::Loaded(list),
                    Err(e) => Checks::Failed(e.message.into()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();

        Setup {
            app,
            workspace,
            draft: settings,
            secrets: Secrets::default(),
            llm_base,
            stt_base,
            fields,
            checks: Checks::Pending,
            step: 0,
            saving: false,
            testing: false,
            test: None,
            _subscriptions: subscriptions,
        }
    }

    /// A text field's text went to `bound`.
    fn bind(&mut self, bound: Bound, text: &str, cx: &mut Context<Self>) {
        match bound {
            Bound::Text(path) => self.draft.set(path, text),
            Bound::Number(path) => {
                if let Ok(number) = text.trim().parse::<u64>() {
                    self.draft.set(path, number);
                }
            }
            Bound::Secret(SecretKind::Uteke) => self.secrets.uteke = Some(text.to_owned()),
            Bound::Secret(SecretKind::Llm) => self.secrets.llm = Some(text.to_owned()),
            Bound::Secret(SecretKind::Stt) => self.secrets.stt = Some(text.to_owned()),
        }
        cx.notify();
    }

    /// Writes a value of the draft at `path`, and shows it.
    fn put(&mut self, path: &str, value: impl Into<Value>, cx: &mut Context<Self>) {
        self.draft.set(path, value);
        cx.notify();
    }

    fn choose(&mut self, engine: Engine, cx: &mut Context<Self>) {
        choose_engine(&mut self.draft, engine);
        cx.notify();
    }

    fn set_media(&mut self, media: Media, advanced: bool, cx: &mut Context<Self>) {
        set_advanced(&mut self.draft, media, advanced);
        cx.notify();
    }

    fn move_to(&mut self, step: usize, cx: &mut Context<Self>) {
        self.step = step.min(TITLES.len() - 1);
        cx.notify();
    }

    fn requirement(&self, id: &str) -> Option<&Requirement> {
        match &self.checks {
            Checks::Loaded(list) => list.iter().find(|req| req.id == id),
            _ => None,
        }
    }

    fn is_ready(&self, id: &str) -> bool {
        self.requirement(id)
            .is_some_and(|req| req.status == RequirementStatus::Ok)
    }

    /// Asks the chat model for one word, with the endpoint of the form.
    fn test_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.testing {
            return;
        }
        self.testing = true;
        self.test = None;
        let id = self.workspace.read(cx).id().to_owned();
        let body = llm_test_body(&self.draft, self.secrets.llm.as_deref());
        let call = cx.api().test_llm(&id, body);
        cx.notify();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                this.update(cx, |this, cx| {
                    this.testing = false;
                    this.test = Some(match answer {
                        Ok(res) if res.ok => (true, format!("{}: {}", res.model, res.message)),
                        Ok(res) => (false, res.message),
                        Err(e) => (false, e.message),
                    });
                    cx.notify();
                })
                .ok();
            },
        )
        .detach();
    }

    /// Saves the draft with the setup marked as done. The workspace then shows
    /// its frame, as the window sees the settings change.
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        let mut body = payload(&self.draft, &self.secrets);
        body.set("setup_done", true);
        let id = self.workspace.read(cx).id().to_owned();
        let call = cx.api().save_settings(&id, &body);
        cx.notify();
        cx.spawn_in(
            window,
            async move |this: WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let answer = call.await;
                this.update_in(cx, |this, window, cx| match answer {
                    Ok(saved) => this
                        .workspace
                        .update(cx, |workspace, cx| workspace.set_settings(saved, cx)),
                    Err(e) => {
                        this.saving = false;
                        show_toast(window, cx, ToastKind::Error, e.message);
                        cx.notify();
                    }
                })
                .ok();
            },
        )
        .detach();
    }
}

/// The placeholder of a secret field: whether one is saved.
fn saved_or(saved: bool) -> &'static str {
    if saved {
        "Saved. Type to replace."
    } else {
        "Not set"
    }
}

/// A text field as the control of a setting: it takes the width of the control column.
fn text_control(field: TextField) -> Div {
    div().w_full().child(field)
}

/// A handler that runs `change` on the setup view.
fn edit(
    me: &Entity<Setup>,
    change: impl Fn(&mut Setup, &mut Context<Setup>) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let me = me.clone();
    move |_, cx| me.update(cx, |this, cx| change(this, cx))
}

impl Render for Setup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let me = cx.entity();
        let admin = self
            .app
            .read(cx)
            .info
            .as_ref()
            .is_some_and(|info| info.admin);
        let body = if !admin {
            ui::notice(NOT_SET_UP, Tone::Warn, None, cx).into_any_element()
        } else {
            match self.step {
                0 => self.requirements_step(cx).into_any_element(),
                1 => self.engine_step(&me, cx).into_any_element(),
                2 => self.media_step(&me, cx).into_any_element(),
                _ => self.summary_step(cx).into_any_element(),
            }
        };
        let column = div()
            .w_full()
            .max_w(px(640.))
            .min_h(relative(1.))
            .mx_auto()
            .px(px(24.))
            .pt(px(80.))
            .pb(px(40.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(head(self.step, cx))
            .child(body)
            .when(admin, |column| column.child(self.footer(&me)));
        div()
            .id("setup")
            .size_full()
            .bg(palette.bg)
            .overflow_y_scrollbar()
            .child(column)
    }
}

/// "Step 2 of 4" and the title of the step.
fn head(step: usize, cx: &App) -> Div {
    let palette = cx.palette();
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .mb(px(12.))
        .child(
            div()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child(format!("Step {} of {}", step + 1, TITLES.len())),
        )
        .child(
            div()
                .text_size(px(22.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(28.6))
                .child(TITLES[step]),
        )
}

impl Setup {
    /// Back, Next or Finish, and Skip setup, which saves what is there now.
    fn footer(&self, me: &Entity<Setup>) -> Div {
        let saving = self.saving;
        let last = self.step + 1 == TITLES.len();
        let skip_me = me.clone();
        let back_me = me.clone();
        let next_me = me.clone();
        let finish_me = me.clone();
        let step = self.step;

        let mut nav = div().flex().gap(px(8.));
        if self.step > 0 {
            nav = nav.child(
                Button::new("setup-back")
                    .label("Back")
                    .icon(IconName::ArrowLeft)
                    .disabled(saving)
                    .on_click(move |_, cx| {
                        back_me.update(cx, |this, cx| this.move_to(step - 1, cx))
                    }),
            );
        }
        nav = nav.child(if last {
            Button::new("setup-finish")
                .label("Finish")
                .primary()
                .busy(saving)
                .on_click(move |window, cx| {
                    finish_me.update(cx, |this, cx| this.finish(window, cx))
                })
        } else {
            Button::new("setup-next")
                .label("Next")
                .primary()
                .on_click(move |_, cx| next_me.update(cx, |this, cx| this.move_to(step + 1, cx)))
        });

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .mt_auto()
            .pt(px(24.))
            .child(
                Button::new("setup-skip")
                    .label("Skip setup")
                    .ghost()
                    .disabled(saving)
                    .on_click(move |window, cx| {
                        skip_me.update(cx, |this, cx| this.finish(window, cx))
                    }),
            )
            .child(nav)
    }

    /// The requirements, read only: the cards with the install buttons are in
    /// Settings.
    fn requirements_step(&self, cx: &App) -> Div {
        let palette = cx.palette();
        let list = match &self.checks {
            Checks::Pending => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(ui::spinner(px(12.), palette.text_muted))
                .child(ui::field_hint("Checking what is installed…", cx)),
            Checks::Failed(message) => ui::notice(message.clone(), Tone::Danger, None, cx),
            Checks::Loaded(list) => div()
                .flex()
                .flex_col()
                .children(list.iter().map(|req| requirement_row(req, cx))),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(list)
            .child(open_requirements(self))
            .child(ui::field_hint(
                "Anything missing can be installed later from Settings. Continue without it if you do not need it yet.",
                cx,
            ))
    }

    /// The knowledge engine, and the settings of the engine it names.
    fn engine_step(&self, me: &Entity<Setup>, cx: &App) -> Div {
        let current = engine_of(&self.draft);
        let options = Engine::ALL
            .iter()
            .map(|&engine| {
                SelectOption::new(
                    engine.label(),
                    engine == current,
                    edit(me, move |this, cx| this.choose(engine, cx)),
                )
            })
            .collect();
        let mut column = div().flex().flex_col().gap(px(16.)).child(ui::setting(
            "Engine",
            "Search by meaning and similar notes need an engine. Keyword search works without one.",
            Select::new("engine-kind", current.label(), options),
            cx,
        ));
        match current {
            Engine::Managed => {
                column = column
                    .child(match self.requirement("uteke") {
                        Some(req) => div()
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .child(requirement_row(req, cx))
                            .child(open_requirements(self)),
                        None => div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(ui::spinner(px(12.), cx.palette().text_muted))
                            .child(ui::field_hint("Checking uteke…", cx)),
                    })
                    .child(ui::setting(
                        "uteke-serve path",
                        "Empty: find it automatically.",
                        text_control(TextField::new(&self.fields.engine_binary)),
                        cx,
                    ));
            }
            Engine::External => {
                column = column
                    .child(ui::setting(
                        "Server URL",
                        "",
                        text_control(TextField::new(&self.fields.engine_url)),
                        cx,
                    ))
                    .child(self.token_setting(me, cx));
            }
            Engine::Builtin => {
                column = column.child(ui::notice(
                    "Keyword search over the text of your notes. Search by meaning and similar notes are off.",
                    Tone::Neutral,
                    None,
                    cx,
                ));
            }
        }
        column
    }

    /// The access token of an external server. A saved one can be removed.
    fn token_setting(&self, me: &Entity<Setup>, cx: &App) -> Div {
        let saved = self.draft.flag("adapter.uteke.token_set");
        let note = match self.secrets.uteke.as_deref() {
            Some("") => "The saved token will be removed.",
            None if saved => "A token is saved. Leave this empty to keep it.",
            _ => "Stored on this server and never shown again.",
        };
        let mut column = div().flex().flex_col().gap(px(8.)).child(ui::setting(
            "Access token",
            note,
            text_control(TextField::new(&self.fields.uteke_token)),
            cx,
        ));
        if saved && self.secrets.uteke.is_none() {
            let me = me.clone();
            let token = self.fields.uteke_token.clone();
            column = column.child(
                div().flex().child(
                    Button::new("engine-token-remove")
                        .label("Remove saved token")
                        .small()
                        .ghost()
                        .on_click(move |window, cx| {
                            me.update(cx, |this, cx| {
                                this.secrets.uteke = Some(String::new());
                                cx.notify();
                            });
                            token.update(cx, |state, cx| state.set_value("", window, cx));
                        }),
                ),
            );
        }
        column
    }

    /// The media choices, the speech to text, and the chat model when either
    /// needs one.
    fn media_step(&self, me: &Entity<Setup>, cx: &App) -> Div {
        let mut column = div().flex().flex_col().gap(px(16.)).child(ui::field_hint(
            "Reference only indexes files by name and by the notes that embed them. Advanced sends the file to the chat model, and its description or transcript is indexed.",
            cx,
        ));
        for media in Media::ALL {
            let advanced = is_advanced(&self.draft, media);
            let me_choice = me.clone();
            let control = Segmented::new(
                format!("media-{}", media.key()),
                vec!["Reference only".into(), "Advanced".into()],
                usize::from(advanced),
            )
            .on_change(move |index: usize, _: &mut Window, cx: &mut App| {
                me_choice.update(cx, |this, cx| this.set_media(media, index == 1, cx));
            });
            column = column.child(ui::setting(
                media.title(),
                media.detail(advanced),
                control,
                cx,
            ));
        }
        let pdf_me = me.clone();
        column = column.child(ui::setting(
            "Extract text from PDFs",
            "The text of PDF files is indexed, so search finds words inside them.",
            Switch::new("media-pdf", self.draft.flag("media.pdf_text")).on_change(
                move |on, _: &mut Window, cx: &mut App| {
                    pdf_me.update(cx, |this, cx| this.put("media.pdf_text", on, cx));
                },
            ),
            cx,
        ));

        column = column
            .child(ui::section_title("Speech to text", cx))
            .child(self.speech(me, cx));
        if needs_chat(&self.draft) {
            column = column
                .child(ui::section_title("Chat model", cx))
                .child(self.chat(me, cx));
        }
        column
    }

    /// The speech to text: its mode, language, and the settings of the mode.
    fn speech(&self, me: &Entity<Setup>, cx: &App) -> Div {
        let mode = stt_mode_of(&self.draft);
        let options = SttMode::ALL
            .iter()
            .map(|&choice| {
                SelectOption::new(
                    choice.label(),
                    choice == mode,
                    edit(me, move |this, cx| this.put("stt.mode", choice.value(), cx)),
                )
            })
            .collect();
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(ui::setting(
                "Mode",
                mode.detail(),
                Select::new("stt-mode", mode.label(), options),
                cx,
            ))
            .child(ui::setting(
                "Language",
                "ISO 639-1 code, for example id. Empty: detect it.",
                text_control(TextField::new(&self.fields.stt_language)),
                cx,
            ));
        column = match mode {
            SttMode::Local => column.child(self.local_speech(me, cx)),
            SttMode::Remote => column.child(self.remote_speech(cx)),
            SttMode::Chat => column.child(ui::notice(
                "The audio goes to the chat model set under Chat model. Its audio input must be supported by that model.",
                Tone::Neutral,
                None,
                cx,
            )),
        };
        column
    }

    /// Speech to text on this computer: the whisper model and the switches.
    fn local_speech(&self, me: &Entity<Setup>, cx: &App) -> Div {
        let installed: Vec<String> = self
            .requirement("whisper_model")
            .map(|req| {
                req.models
                    .iter()
                    .filter(|model| model.installed)
                    .map(|model| model.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        let current = self.draft.text("stt.local.model").to_owned();
        let models = model_options(&current, &installed);
        let options = models
            .iter()
            .map(|name| {
                let chosen = name.clone();
                SelectOption::new(
                    name.clone(),
                    *name == current,
                    edit(me, move |this, cx| {
                        this.put("stt.local.model", chosen.clone(), cx)
                    }),
                )
            })
            .collect();
        let mut column = div().flex().flex_col().gap(px(16.)).child(ui::setting(
            "Whisper model",
            "The model that transcribes on this computer.",
            Select::new("stt-model", current.clone(), options).disabled(models.is_empty()),
            cx,
        ));
        if !self.is_ready("whisper") {
            column = column.child(ui::notice(
                "whisper.cpp is not installed. Install it under Requirements, then choose a model here.",
                Tone::Warn,
                Some(IconName::TriangleAlert),
                cx,
            ));
        } else if models.is_empty() {
            column = column.child(ui::notice(
                "No model is installed yet. Download one under Requirements.",
                Tone::Warn,
                Some(IconName::TriangleAlert),
                cx,
            ));
        }

        let speakers_me = me.clone();
        let vad_me = me.clone();
        let speakers_note = if self.is_ready("diarization") {
            "Each part of the transcript is labelled with its speaker."
        } else {
            "Needs the diarization requirement. Until it is installed, the transcript has no speaker names."
        };
        column
            .child(ui::setting(
                "Tell the speakers apart",
                speakers_note,
                Switch::new("stt-speakers", self.draft.flag("stt.speakers")).on_change(
                    move |on, _: &mut Window, cx: &mut App| {
                        speakers_me.update(cx, |this, cx| this.put("stt.speakers", on, cx));
                    },
                ),
                cx,
            ))
            .child(ui::setting(
                "Skip silence (Silero VAD)",
                "Faster, and fewer invented words in quiet parts of a recording.",
                Switch::new("stt-vad", self.draft.flag("stt.vad")).on_change(
                    move |on, _: &mut Window, cx: &mut App| {
                        vad_me.update(cx, |this, cx| this.put("stt.vad", on, cx));
                    },
                ),
                cx,
            ))
    }

    /// Speech to text on a remote endpoint: its address, key and model.
    fn remote_speech(&self, cx: &App) -> Div {
        let url_fixed = self.draft.overridden("stt", "base_url");
        let key_fixed = self.draft.overridden("stt", "api_key");
        let model_fixed = self.draft.overridden("stt", "model");
        let key_set = self.draft.flag("stt.remote.api_key_set");
        let key_note = if key_fixed {
            SERVER_HINT
        } else if key_clears(
            key_set,
            self.secrets.stt.as_deref(),
            self.draft.text("stt.remote.base_url"),
            &self.stt_base,
        ) {
            "The URL changed: the saved key is removed unless you type a new one."
        } else if key_set && self.secrets.stt.is_none() {
            "Saved."
        } else {
            "Not set."
        };
        let key_control = if key_fixed {
            div().into_any_element()
        } else {
            text_control(TextField::new(&self.fields.stt_key)).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(ui::setting(
                "Base URL",
                if url_fixed {
                    SERVER_HINT
                } else {
                    "OpenAI-compatible endpoint."
                },
                text_control(TextField::new(&self.fields.stt_url).disabled(url_fixed)),
                cx,
            ))
            .child(ui::setting("API key", key_note, key_control, cx))
            .child(ui::setting(
                "Model",
                if model_fixed {
                    SERVER_HINT
                } else {
                    "For example whisper-1."
                },
                text_control(TextField::new(&self.fields.stt_model).disabled(model_fixed)),
                cx,
            ))
    }

    /// The chat model: its endpoint, key, model, and how videos are sent.
    fn chat(&self, me: &Entity<Setup>, cx: &App) -> Div {
        let url_fixed = self.draft.overridden("llm", "base_url");
        let key_fixed = self.draft.overridden("llm", "api_key");
        let model_fixed = self.draft.overridden("llm", "model");
        let key_set = self.draft.flag("llm.api_key_set");
        let frames = self.draft.text("llm.video_strategy") == "frames";

        let mut column = div().flex().flex_col().gap(px(16.)).child(ui::field_hint(
            "Used for advanced media, chat speech to text, and the summaries of meeting minutes.",
            cx,
        ));
        if self
            .workspace
            .read(cx)
            .status
            .as_ref()
            .map(|status| status.ffmpeg)
            == Some(false)
        {
            column = column.child(ui::notice(
                "ffmpeg was not found. Video frames and format conversion need ffmpeg.",
                Tone::Warn,
                Some(IconName::TriangleAlert),
                cx,
            ));
        }

        let key_note = if key_fixed {
            ENV_HINT
        } else if key_clears(
            key_set,
            self.secrets.llm.as_deref(),
            self.draft.text("llm.base_url"),
            &self.llm_base,
        ) {
            "The URL changed: the saved key is removed unless you type a new one."
        } else if key_set && self.secrets.llm.is_none() {
            "Saved."
        } else {
            "Not set."
        };
        let key_control = if key_fixed {
            div().into_any_element()
        } else {
            text_control(TextField::new(&self.fields.llm_key)).into_any_element()
        };

        let video_options = [
            ("frames", "Key frames and audio track"),
            ("video_url", "Whole file"),
        ]
        .into_iter()
        .map(|(value, label)| {
            let selected = self.draft.text("llm.video_strategy") == value;
            SelectOption::new(
                label,
                selected,
                edit(me, move |this, cx| {
                    this.put("llm.video_strategy", value, cx)
                }),
            )
        })
        .collect();
        let video_label = if frames {
            "Key frames and audio track"
        } else {
            "Whole file"
        };

        column = column
            .child(ui::setting(
                "Base URL",
                if url_fixed {
                    ENV_HINT
                } else {
                    "OpenAI-compatible endpoint."
                },
                text_control(TextField::new(&self.fields.llm_url).disabled(url_fixed)),
                cx,
            ))
            .child(ui::setting("API key", key_note, key_control, cx))
            .child(ui::setting(
                "Model",
                if model_fixed {
                    ENV_HINT
                } else {
                    "A multimodal chat model."
                },
                text_control(TextField::new(&self.fields.llm_model).disabled(model_fixed)),
                cx,
            ))
            .child(ui::setting(
                "Video strategy",
                if frames {
                    "Sends a few key frames and the audio track."
                } else {
                    "Sends the whole file."
                },
                Select::new("llm-video", video_label, video_options),
                cx,
            ));
        if frames {
            column = column.child(ui::setting(
                "Frames per video",
                "",
                text_control(TextField::new(&self.fields.llm_frames)),
                cx,
            ));
        }
        column = column
            .child(ui::setting(
                "Max file size (MB)",
                "Larger files are downscaled or refused.",
                text_control(TextField::new(&self.fields.llm_max_mb)),
                cx,
            ))
            .child(ui::setting(
                "Language of generated text",
                "",
                text_control(TextField::new(&self.fields.llm_language)),
                cx,
            ));

        let test_note = match &self.test {
            Some((_, message)) => message.clone(),
            None => "Checks that the endpoint answers with the model above.".to_owned(),
        };
        let test_me = me.clone();
        let testing = self.testing;
        column.child(ui::setting(
            "Connection",
            test_note,
            Button::new("llm-test")
                .label("Test connection")
                .busy(testing)
                .disabled(testing)
                .on_click(move |window, cx| {
                    test_me.update(cx, |this, cx| this.test_connection(window, cx))
                }),
            cx,
        ))
    }

    /// What was chosen, in one list.
    fn summary_step(&self, cx: &App) -> Div {
        let items: Vec<(&str, SharedString)> = summary(&self.draft)
            .into_iter()
            .map(|(label, value)| (label, value.into()))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(ui::key_values(&items, cx))
            .child(ui::field_hint(
                "You can change all of this later in Settings.",
                cx,
            ))
    }
}

/// A requirement, read only: its name, its state, what it is for and what it
/// has now.
fn requirement_row(req: &Requirement, cx: &App) -> Div {
    let palette = cx.palette();
    let (label, tone) = status_chip(req.status);
    let mut row = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .py(px(10.))
        .border_b_1()
        .border_color(palette.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(theme::TEXT_UI)
                        .font_weight(FontWeight::MEDIUM)
                        .child(req.title.clone()),
                )
                .child(ui::chip(label, tone, cx)),
        )
        .child(
            div()
                .text_size(theme::TEXT_SMALL)
                .line_height(px(18.))
                .text_color(palette.text_muted)
                .child(req.purpose.clone()),
        );
    for line in [&req.detail, &req.hint] {
        if !line.is_empty() {
            row = row.child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .line_height(px(18.))
                    .text_color(palette.text_muted)
                    .child(line.clone()),
            );
        }
    }
    row
}

/// The button that opens the requirements in Settings, where they are installed.
fn open_requirements(setup: &Setup) -> Div {
    let workspace = setup.workspace.clone();
    div().flex().child(
        Button::new("setup-open-requirements")
            .label("Open in Settings")
            .on_click(move |window, cx| {
                settings_dialog::open(&workspace, Some("sec-requirements"), window, cx)
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings(value: Value) -> Settings {
        Settings(value)
    }

    #[test]
    fn the_engine_choice_writes_the_adapter_kind_and_mode() {
        let mut s = settings(json!({"adapter": {"kind": "uteke", "uteke": {"mode": "managed"}}}));
        choose_engine(&mut s, Engine::Builtin);
        assert_eq!(s.text("adapter.kind"), "builtin");
        choose_engine(&mut s, Engine::External);
        assert_eq!(s.text("adapter.kind"), "uteke");
        assert_eq!(s.text("adapter.uteke.mode"), "external");
        assert_eq!(engine_of(&s), Engine::External);
        choose_engine(&mut s, Engine::Managed);
        assert_eq!(s.text("adapter.uteke.mode"), "managed");
        assert_eq!(engine_of(&s), Engine::Managed);
    }

    #[test]
    fn a_media_choice_writes_reference_or_advanced() {
        let mut s = settings(json!({"media": {"image": "reference"}}));
        set_advanced(&mut s, Media::Image, true);
        assert_eq!(s.text("media.image"), "advanced");
        assert!(is_advanced(&s, Media::Image));
        set_advanced(&mut s, Media::Image, false);
        assert_eq!(s.text("media.image"), "reference");
    }

    #[test]
    fn an_advanced_medium_or_the_chat_speech_to_text_needs_a_chat_model() {
        let plain = settings(json!({"media": {"audio": "reference"}, "stt": {"mode": "local"}}));
        assert!(!needs_chat(&plain));
        let video = settings(json!({"media": {"video": "advanced"}, "stt": {"mode": "local"}}));
        assert!(needs_chat(&video));
        let chat = settings(json!({"media": {}, "stt": {"mode": "chat"}}));
        assert!(needs_chat(&chat));
    }

    #[test]
    fn the_speech_to_text_mode_defaults_to_local() {
        assert_eq!(stt_mode_of(&settings(json!({}))), SttMode::Local);
        assert_eq!(
            stt_mode_of(&settings(json!({"stt": {"mode": "remote"}}))),
            SttMode::Remote
        );
    }

    #[test]
    fn a_saved_secret_is_kept_unless_typed_and_a_blank_one_is_removed() {
        let draft = settings(json!({
            "adapter": {"uteke": {"token": "old", "token_set": true}},
            "llm": {"api_key_set": true},
            "stt": {"remote": {"api_key": "old"}},
        }));
        let untouched = payload(&draft, &Secrets::default());
        assert!(untouched.get("adapter.uteke.token").is_null());
        assert!(untouched.get("llm.api_key").is_null());
        assert!(untouched.get("stt.remote.api_key").is_null());
        assert!(untouched.flag("llm.api_key_set"));

        let cleared = payload(
            &draft,
            &Secrets {
                uteke: Some(String::new()),
                llm: Some("sk-new".into()),
                stt: None,
            },
        );
        assert_eq!(cleared.text("adapter.uteke.token"), "");
        assert_eq!(cleared.text("llm.api_key"), "sk-new");
    }

    #[test]
    fn changing_an_endpoint_drops_its_saved_key_unless_a_key_is_typed() {
        assert!(key_clears(true, None, "https://b", "https://a"));
        assert!(!key_clears(true, Some("k"), "https://b", "https://a"));
        assert!(!key_clears(true, None, "https://a", "https://a"));
        assert!(!key_clears(false, None, "https://b", "https://a"));
    }

    #[test]
    fn the_connection_test_leaves_out_fixed_fields_and_untyped_keys() {
        let draft = settings(json!({
            "llm": {"base_url": "https://a", "model": "m", "overridden": ["model"]},
        }));
        assert_eq!(
            llm_test_body(&draft, None),
            json!({"base_url": "https://a"})
        );
        assert_eq!(
            llm_test_body(&draft, Some("k")),
            json!({"base_url": "https://a", "api_key": "k"})
        );
    }

    #[test]
    fn the_whisper_model_the_settings_name_stays_in_the_list() {
        let installed = vec!["small".to_owned(), "base".to_owned()];
        assert_eq!(model_options("small", &installed), installed);
        assert_eq!(
            model_options("tiny", &installed),
            vec!["tiny".to_owned(), "small".into(), "base".into()]
        );
        assert_eq!(model_options("", &installed), installed);
    }

    #[test]
    fn a_requirement_state_has_its_label_and_tone() {
        assert_eq!(status_chip(RequirementStatus::Ok), ("Ready", Tone::Ok));
        assert_eq!(
            status_chip(RequirementStatus::Missing),
            ("Missing", Tone::Warn)
        );
        assert_eq!(
            status_chip(RequirementStatus::Failed),
            ("Failed", Tone::Danger)
        );
    }

    #[test]
    fn the_summary_reads_back_each_choice() {
        let s = settings(json!({
            "adapter": {"kind": "builtin"},
            "media": {"image": "advanced", "audio": "reference", "video": "reference", "pdf_text": true},
            "stt": {"mode": "remote"},
            "llm": {"model": ""},
        }));
        let lines = summary(&s);
        assert_eq!(
            lines[0],
            ("Knowledge engine", "Built-in keyword search".to_owned())
        );
        assert_eq!(lines[1], ("Images", "Advanced (multimodal AI)".to_owned()));
        assert_eq!(lines[4], ("Speech to text", "Remote endpoint".to_owned()));
        assert_eq!(lines[5], ("PDF text", "Extracted and indexed".to_owned()));
        assert_eq!(
            lines[6],
            ("AI model", "Not set yet (change it in Settings)".to_owned())
        );
    }
}
