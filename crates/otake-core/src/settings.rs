//! Per-workspace settings, stored in `<workspace>/.otake/config.toml`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AdapterKind {
    Uteke,
    Builtin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UtekeMode {
    Managed,
    External,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UtekeSettings {
    pub mode: UtekeMode,
    pub url: String,
    pub token: String,
    pub binary: String,
}

impl Default for UtekeSettings {
    fn default() -> Self {
        UtekeSettings {
            mode: UtekeMode::Managed,
            url: String::new(),
            token: String::new(),
            binary: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdapterSettings {
    pub kind: AdapterKind,
    pub uteke: UtekeSettings,
}

impl Default for AdapterSettings {
    fn default() -> Self {
        AdapterSettings {
            kind: AdapterKind::Uteke,
            uteke: UtekeSettings::default(),
        }
    }
}

/// How image, audio and video files are indexed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaMode {
    /// By file name and by the notes that embed it.
    Reference,
    /// Sent to the multimodal model; its description or transcript is indexed.
    Advanced,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaSettings {
    pub image: MediaMode,
    pub audio: MediaMode,
    pub video: MediaMode,
    pub pdf_text: bool,
}

impl Default for MediaSettings {
    fn default() -> Self {
        MediaSettings {
            image: MediaMode::Reference,
            audio: MediaMode::Reference,
            video: MediaMode::Reference,
            pdf_text: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoStrategy {
    /// Key frames and the audio track, extracted with ffmpeg.
    Frames,
    /// The whole file as a `video_url` part.
    VideoUrl,
}

/// The OpenAI-compatible chat endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmSettings {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub video_strategy: VideoStrategy,
    pub video_frames: u32,
    pub max_file_mb: u64,
    pub language: String,
}

impl Default for LlmSettings {
    fn default() -> Self {
        LlmSettings {
            base_url: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            model: "gpt-4o-mini".into(),
            video_strategy: VideoStrategy::Frames,
            video_frames: 8,
            max_file_mb: 20,
            language: String::new(),
        }
    }
}

/// Where speech becomes text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SttMode {
    /// whisper.cpp on this machine.
    Local,
    /// `POST /audio/transcriptions` of an OpenAI-compatible endpoint of its own.
    Remote,
    /// The audio goes to the multimodal chat model as an `input_audio` part.
    Chat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SttLocal {
    /// A whisper model name (see `whisper::MODELS`).
    pub model: String,
}

impl Default for SttLocal {
    fn default() -> Self {
        SttLocal {
            model: crate::whisper::DEFAULT_MODEL.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SttRemote {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl Default for SttRemote {
    fn default() -> Self {
        SttRemote {
            base_url: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            model: "whisper-1".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SttSettings {
    pub mode: SttMode,
    /// ISO 639-1 code of the spoken language, `""` to detect it.
    pub language: String,
    /// Local mode: Silero voice activity detection skips silence first.
    pub vad: bool,
    /// Local mode: tell the speakers apart (needs the diarization tool).
    pub speakers: bool,
    pub local: SttLocal,
    pub remote: SttRemote,
}

impl Default for SttSettings {
    fn default() -> Self {
        SttSettings {
            mode: SttMode::Chat,
            language: String::new(),
            vad: true,
            speakers: false,
            local: SttLocal::default(),
            remote: SttRemote::default(),
        }
    }
}

/// Values of one endpoint (`base_url`, `api_key`, `model`) that the instance
/// fixes for all its workspaces, so a server needs no key in every workspace.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FixedEndpoint {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
}

/// What the instance fixes: the environment (`OTAKE_LLM_*`, `OTAKE_STT_*`)
/// over the instance configuration given to [`Fixed::set_instance`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fixed {
    pub llm: FixedEndpoint,
    pub stt: FixedEndpoint,
}

static INSTANCE: std::sync::RwLock<Option<Fixed>> = std::sync::RwLock::new(None);

impl FixedEndpoint {
    /// From three plain values; empty ones fix nothing.
    pub fn of(base_url: &str, api_key: &str, model: &str) -> FixedEndpoint {
        let some = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty());
        FixedEndpoint {
            base_url: some(base_url).map(|v| v.trim_end_matches('/').to_string()),
            api_key: some(api_key),
            model: some(model),
        }
    }

    fn from_env(prefix: &str) -> FixedEndpoint {
        let var = |name: &str| std::env::var(format!("{prefix}_{name}")).unwrap_or_default();
        FixedEndpoint::of(&var("BASE_URL"), &var("API_KEY"), &var("MODEL"))
    }

    /// `self` where it fixes a value, else `below`.
    fn over(self, below: &FixedEndpoint) -> FixedEndpoint {
        FixedEndpoint {
            base_url: self.base_url.or_else(|| below.base_url.clone()),
            api_key: self.api_key.or_else(|| below.api_key.clone()),
            model: self.model.or_else(|| below.model.clone()),
        }
    }

    /// Names of the settings this fixes.
    pub fn overridden(&self) -> Vec<&'static str> {
        [
            ("base_url", self.base_url.is_some()),
            ("api_key", self.api_key.is_some()),
            ("model", self.model.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, set)| set.then_some(name))
        .collect()
    }

    /// The three stored values with the fixed ones on top.
    fn apply(&self, base_url: &mut String, api_key: &mut String, model: &mut String) {
        if let Some(v) = &self.base_url {
            base_url.clone_from(v);
        }
        if let Some(v) = &self.api_key {
            api_key.clone_from(v);
        }
        if let Some(v) = &self.model {
            model.clone_from(v);
        }
    }

    /// What a connection test should talk to: `stored`, the unsaved values
    /// of the form (`base_url`, `api_key`, `model`), then the fixed values.
    /// Refuses to send a key to an endpoint it was not entered for: a saved
    /// or fixed key only ever goes to the saved endpoint.
    fn for_test(
        &self,
        stored: (&str, &str, &str),
        form: &Value,
    ) -> Result<(String, String, String)> {
        let given = |key: &str| form[key].as_str().map(str::trim).filter(|v| !v.is_empty());
        let (mut saved_url, mut saved_key, mut saved_model) = (
            stored.0.to_string(),
            stored.1.to_string(),
            stored.2.to_string(),
        );
        let (mut url, mut key, mut model) =
            (saved_url.clone(), saved_key.clone(), saved_model.clone());
        if let Some(v) = given("base_url") {
            url = v.trim_end_matches('/').to_string();
        }
        if let Some(v) = given("model") {
            model = v.to_string();
        }
        let typed_key = given("api_key");
        if let Some(v) = typed_key {
            key = v.to_string();
        }
        self.apply(&mut url, &mut key, &mut model);
        self.apply(&mut saved_url, &mut saved_key, &mut saved_model);
        let other_endpoint = url != saved_url;
        if other_endpoint && self.api_key.is_some() {
            return Err(Error::invalid(
                "the API key is set by the server and is only used with the endpoint configured there",
            ));
        }
        if other_endpoint && typed_key.is_none() {
            return Err(Error::invalid(
                "enter the API key for this endpoint: the saved key is only sent to the saved endpoint",
            ));
        }
        Ok((url, key, model))
    }
}

impl Fixed {
    /// What the instance configuration fixes; the environment still wins.
    pub fn set_instance(fixed: Fixed) {
        *INSTANCE
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fixed);
    }

    pub fn read() -> Fixed {
        let instance = INSTANCE
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .unwrap_or_default();
        Fixed {
            llm: FixedEndpoint::from_env("OTAKE_LLM").over(&instance.llm),
            stt: FixedEndpoint::from_env("OTAKE_STT").over(&instance.stt),
        }
    }
}

impl LlmSettings {
    /// The stored settings with what the instance fixes on top.
    pub fn effective(&self) -> LlmSettings {
        self.with(&Fixed::read().llm)
    }

    pub fn with(&self, fixed: &FixedEndpoint) -> LlmSettings {
        let mut llm = self.clone();
        fixed.apply(&mut llm.base_url, &mut llm.api_key, &mut llm.model);
        llm
    }

    /// See [`FixedEndpoint::for_test`].
    pub fn for_test(&self, form: &Value, fixed: &FixedEndpoint) -> Result<LlmSettings> {
        let (base_url, api_key, model) =
            fixed.for_test((&self.base_url, &self.api_key, &self.model), form)?;
        Ok(LlmSettings {
            base_url,
            api_key,
            model,
            ..self.clone()
        })
    }

    /// True when a chat model can be asked: an endpoint, a model, and a key
    /// unless the endpoint is on this machine.
    pub fn usable(&self) -> bool {
        let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
            .iter()
            .any(|prefix| self.base_url.starts_with(prefix));
        !self.base_url.is_empty() && !self.model.is_empty() && (local || !self.api_key.is_empty())
    }

    /// Identity of what produces the generated text; a stored failure is
    /// retried when it changes.
    pub fn signature(&self) -> String {
        format!(
            "{}|{}|{}|{:?}|{}|{}",
            &crate::sha256_hex(self.api_key.as_bytes())[..8],
            self.base_url,
            self.model,
            self.video_strategy,
            self.video_frames,
            self.language
        )
    }
}

impl SttSettings {
    /// The stored settings with what the instance fixes on top.
    pub fn effective(&self) -> SttSettings {
        self.with(&Fixed::read().stt)
    }

    pub fn with(&self, fixed: &FixedEndpoint) -> SttSettings {
        let mut stt = self.clone();
        let remote = &mut stt.remote;
        fixed.apply(&mut remote.base_url, &mut remote.api_key, &mut remote.model);
        stt
    }

    /// Identity of what produces a transcript, for the same purpose as
    /// [`LlmSettings::signature`].
    pub fn signature(&self) -> String {
        match self.mode {
            SttMode::Local => format!(
                "local|{}|{}|{}|{}",
                self.local.model, self.language, self.vad, self.speakers
            ),
            SttMode::Remote => format!(
                "remote|{}|{}|{}|{}",
                &crate::sha256_hex(self.remote.api_key.as_bytes())[..8],
                self.remote.base_url,
                self.remote.model,
                self.language
            ),
            SttMode::Chat => "chat".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MinutesSettings {
    /// Folder meeting minutes are created in.
    pub folder: String,
    /// A file of the workspace with the minutes of an earlier meeting, in the format the
    /// company uses: new minutes follow its parts, headings and table columns. `""`: the
    /// format Otake has.
    pub example: String,
}

impl Default for MinutesSettings {
    fn default() -> Self {
        MinutesSettings {
            folder: "Meetings".into(),
            example: String::new(),
        }
    }
}

/// How the people of a workspace keep their documents.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulesSettings {
    /// A file of the workspace that says which folders there are, what belongs in each, how
    /// documents are named and which documents come from which. The agent files and makes
    /// documents by it. `""`: no rules.
    pub file: String,
}

/// What the workspace's agent may do beyond reading and proposing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    /// Whether the agent may open web pages and act on them.
    pub browser: bool,
    /// The sites it may open: host names, or `*.example.com`. Empty: any public site.
    pub sites: Vec<String>,
    /// The chat model an agent of a plugin runs with, by the agent's id (`motion:director`):
    /// a model of the workspace's own endpoint. An agent without one runs with the
    /// workspace's chat model.
    pub models: BTreeMap<String, String>,
}

/// The link of this workspace to the same workspace on another Otake.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteLink {
    /// Id of the connection in the instance configuration; `""`: not linked.
    pub connection: String,
    /// Id and name of the workspace on the server.
    pub workspace: String,
    pub name: String,
}

impl RemoteLink {
    pub fn is_linked(&self) -> bool {
        !self.connection.is_empty() && !self.workspace.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DailySettings {
    pub folder: String,
    /// strftime format of the note name.
    pub format: String,
}

impl Default for DailySettings {
    fn default() -> Self {
        DailySettings {
            folder: "Daily".into(),
            format: "%Y-%m-%d".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachmentSettings {
    pub folder: String,
}

impl Default for AttachmentSettings {
    fn default() -> Self {
        AttachmentSettings {
            folder: "attachments".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    /// Stable id of this workspace; namespaces its documents in a shared store.
    pub workspace_id: String,
    pub setup_done: bool,
    pub adapter: AdapterSettings,
    pub media: MediaSettings,
    pub stt: SttSettings,
    pub llm: LlmSettings,
    pub minutes: MinutesSettings,
    pub rules: RulesSettings,
    pub agent: AgentSettings,
    pub daily: DailySettings,
    pub attachments: AttachmentSettings,
    /// Changed through the link routes, not through the settings document.
    pub remote: RemoteLink,
}

pub(crate) const FILE: &str = "config.toml";

/// One secret of a `view`-shaped document: taken out of it, with its
/// read-only `<key>_set` flag. `None`: absent or null, keep what is stored.
fn take_secret(input: &mut Value, parent: &str, key: &str) -> Option<String> {
    let object = input.pointer_mut(parent)?.as_object_mut()?;
    object.remove(&format!("{key}_set"));
    match object.remove(key)? {
        Value::String(s) => Some(s),
        _ => None,
    }
}

/// One endpoint of a settings view: the secret hidden, the values in effect.
fn show_endpoint(object: &mut serde_json::Map<String, Value>, effective: (&str, &str, &str)) {
    object.remove("api_key");
    object.insert("api_key_set".into(), Value::Bool(!effective.1.is_empty()));
    object.insert("base_url".into(), effective.0.into());
    object.insert("model".into(), effective.2.into());
}

impl Settings {
    /// Load the workspace's settings. On first open they are created from
    /// `defaults` (a settings-shaped table of the instance, may be empty)
    /// with a fresh workspace id.
    pub fn load_or_create(data_dir: &Path, defaults: &toml::Table) -> Result<Settings> {
        let path = data_dir.join(FILE);
        let mut settings = match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str::<Settings>(&text)
                .map_err(|e| Error::invalid(format!("{}: {e}", path.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut fresh: Settings = defaults.clone().try_into().map_err(|e| {
                    Error::invalid(format!(
                        "the instance's workspace defaults are not valid settings: {e}"
                    ))
                })?;
                // Defaults describe behaviour, never identity or a link.
                fresh.workspace_id.clear();
                fresh.remote = RemoteLink::default();
                fresh.validate()?;
                fresh
            }
            Err(e) => return Err(e.into()),
        };
        if settings.workspace_id.is_empty() {
            settings.workspace_id = uuid::Uuid::new_v4().simple().to_string();
            settings.save(data_dir)?;
        }
        Ok(settings)
    }

    /// Atomic write; the file holds secrets, so it is private to the user.
    pub fn save(&self, data_dir: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| Error::internal(e.to_string()))?;
        std::fs::create_dir_all(data_dir)?;
        let tmp = data_dir.join(format!("{FILE}.tmp"));
        std::fs::write(&tmp, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(tmp, data_dir.join(FILE))?;
        Ok(())
    }

    /// Identity of everything that produces derived text for media.
    pub fn media_signature(&self) -> String {
        format!(
            "{}||{}",
            self.llm.effective().signature(),
            self.stt.effective().signature()
        )
    }

    /// The settings as the API shows them: secrets replaced by `*_set` flags,
    /// and the model settings as they are in effect.
    pub fn view(&self) -> Value {
        self.view_with(&Fixed::read())
    }

    pub fn view_with(&self, fixed: &Fixed) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Some(root) = value.as_object_mut() {
            root.remove("workspace_id");
            root.remove("remote");
        }
        if let Some(uteke) = value
            .pointer_mut("/adapter/uteke")
            .and_then(Value::as_object_mut)
        {
            uteke.remove("token");
            uteke.insert(
                "token_set".into(),
                Value::Bool(!self.adapter.uteke.token.is_empty()),
            );
        }
        if let Some(llm) = value.pointer_mut("/llm").and_then(Value::as_object_mut) {
            let effective = self.llm.with(&fixed.llm);
            show_endpoint(
                llm,
                (&effective.base_url, &effective.api_key, &effective.model),
            );
            llm.insert("overridden".into(), fixed.llm.overridden().into());
        }
        if let Some(remote) = value
            .pointer_mut("/stt/remote")
            .and_then(Value::as_object_mut)
        {
            let effective = self.stt.with(&fixed.stt).remote;
            show_endpoint(
                remote,
                (&effective.base_url, &effective.api_key, &effective.model),
            );
        }
        if let Some(stt) = value.pointer_mut("/stt").and_then(Value::as_object_mut) {
            stt.insert("overridden".into(), fixed.stt.overridden().into());
        }
        value
    }

    /// Apply a `view`-shaped document. A secret that is absent or null keeps
    /// its stored value; an empty string clears it.
    pub fn updated(&self, input: Value) -> Result<Settings> {
        self.updated_with(input, &Fixed::read())
    }

    pub fn updated_with(&self, mut input: Value, fixed: &Fixed) -> Result<Settings> {
        let token = take_secret(&mut input, "/adapter/uteke", "token");
        let llm_key = take_secret(&mut input, "/llm", "api_key");
        let stt_key = take_secret(&mut input, "/stt/remote", "api_key");
        for parent in ["/llm", "/stt"] {
            if let Some(object) = input.pointer_mut(parent).and_then(Value::as_object_mut) {
                object.remove("overridden");
            }
        }

        let mut next: Settings =
            serde_json::from_value(input).map_err(|e| Error::invalid(format!("settings: {e}")))?;
        next.workspace_id = self.workspace_id.clone();
        next.remote = self.remote.clone();
        next.adapter.uteke.token = token.unwrap_or_else(|| self.adapter.uteke.token.clone());
        next.llm.api_key = llm_key.clone().unwrap_or_else(|| self.llm.api_key.clone());
        next.stt.remote.api_key = stt_key
            .clone()
            .unwrap_or_else(|| self.stt.remote.api_key.clone());
        // What the instance fixes is shown, not edited: keep what is stored.
        if fixed.llm.base_url.is_some() {
            next.llm.base_url = self.llm.base_url.clone();
        }
        if fixed.llm.model.is_some() {
            next.llm.model = self.llm.model.clone();
        }
        if fixed.stt.base_url.is_some() {
            next.stt.remote.base_url = self.stt.remote.base_url.clone();
        }
        if fixed.stt.model.is_some() {
            next.stt.remote.model = self.stt.remote.model.clone();
        }
        next.validate()?;
        // A stored key belongs to the endpoint it was entered for: it is
        // never sent to another one.
        if next.llm.base_url != self.llm.base_url && llm_key.is_none() {
            next.llm.api_key.clear();
        }
        if next.stt.remote.base_url != self.stt.remote.base_url && stt_key.is_none() {
            next.stt.remote.api_key.clear();
        }
        Ok(next)
    }

    fn validate(&mut self) -> Result<()> {
        self.llm.base_url = self.llm.base_url.trim().trim_end_matches('/').to_string();
        self.llm.model = self.llm.model.trim().to_string();
        self.adapter.uteke.url = self
            .adapter
            .uteke
            .url
            .trim()
            .trim_end_matches('/')
            .to_string();
        self.adapter.uteke.binary = self.adapter.uteke.binary.trim().to_string();
        if !(1..=32).contains(&self.llm.video_frames) {
            return Err(Error::invalid("video_frames must be between 1 and 32"));
        }
        if !(1..=2048).contains(&self.llm.max_file_mb) {
            return Err(Error::invalid("max_file_mb must be between 1 and 2048"));
        }
        if self.adapter.kind == AdapterKind::Uteke
            && self.adapter.uteke.mode == UtekeMode::External
            && !self.adapter.uteke.url.starts_with("http://")
            && !self.adapter.uteke.url.starts_with("https://")
        {
            return Err(Error::invalid(
                "the external uteke URL must start with http:// or https://",
            ));
        }
        let remote = &mut self.stt.remote;
        remote.base_url = remote.base_url.trim().trim_end_matches('/').to_string();
        remote.model = remote.model.trim().to_string();
        self.stt.local.model = self.stt.local.model.trim().to_string();
        if !crate::whisper::MODELS
            .iter()
            .any(|m| m.name == self.stt.local.model)
        {
            return Err(Error::invalid(format!(
                "`{}` is not a whisper model Otake knows",
                self.stt.local.model
            )));
        }
        self.stt.language = self.stt.language.trim().to_lowercase();
        let language = &self.stt.language;
        if !(language.is_empty()
            || (2..=3).contains(&language.len())
                && language.chars().all(|c| c.is_ascii_lowercase()))
        {
            return Err(Error::invalid(
                "the speech language must be a language code such as `id` or `en`, or empty to detect it",
            ));
        }
        self.daily.folder = crate::paths::normalize(self.daily.folder.trim())?;
        self.attachments.folder = crate::paths::normalize(self.attachments.folder.trim())?;
        self.minutes.folder = crate::paths::normalize(self.minutes.folder.trim())?;
        self.minutes.example = crate::paths::normalize(self.minutes.example.trim())?;
        self.rules.file = crate::paths::normalize(self.rules.file.trim())?;
        self.agent.sites = crate::sites::clean_all(&self.agent.sites)?;
        let format = self.daily.format.trim();
        let bad_format = format.is_empty()
            || format.contains('/')
            || chrono::format::StrftimeItems::new(format)
                .any(|i| matches!(i, chrono::format::Item::Error));
        if bad_format {
            return Err(Error::invalid(
                "the daily note format is not a valid strftime pattern",
            ));
        }
        self.daily.format = format.to_string();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn view_hides_secrets_and_update_keeps_them() {
        let mut settings = Settings {
            workspace_id: "v1".into(),
            ..Settings::default()
        };
        settings.llm.api_key = "sk-secret".into();
        settings.adapter.uteke.token = "tok".into();

        let view = settings.view();
        let text = view.to_string();
        assert!(
            !text.contains("sk-secret")
                && !text.contains("\"tok\"")
                && !text.contains("workspace_id")
        );
        assert_eq!(view["llm"]["api_key_set"], json!(true));
        assert_eq!(view["adapter"]["uteke"]["token_set"], json!(true));

        // The view sent back unchanged keeps both secrets.
        let same = settings.updated(view.clone()).unwrap();
        assert_eq!(same, settings);

        // "" clears, a value replaces, null keeps.
        let mut edited = view;
        edited["llm"]["api_key"] = json!("");
        edited["adapter"]["uteke"]["token"] = json!(null);
        edited["media"]["video"] = json!("advanced");
        let next = settings.updated(edited).unwrap();
        assert_eq!(next.llm.api_key, "");
        assert_eq!(next.adapter.uteke.token, "tok");
        assert_eq!(next.media.video, MediaMode::Advanced);
        assert_eq!(next.workspace_id, "v1");
    }

    #[test]
    fn update_validates() {
        let settings = Settings::default();
        let mut bad = settings.view();
        bad["llm"]["video_frames"] = json!(0);
        assert!(settings.updated(bad).is_err());
        let mut bad = settings.view();
        bad["daily"]["format"] = json!("%Q-nope");
        assert!(settings.updated(bad).is_err());
        let mut bad = settings.view();
        bad["attachments"]["folder"] = json!("../outside");
        assert!(settings.updated(bad).is_err());
        let mut bad = settings.view();
        bad["adapter"]["uteke"]["mode"] = json!("external");
        assert!(settings.updated(bad).is_err());
    }

    #[test]
    fn the_instance_wins_and_keys_stay_with_their_endpoint() {
        let mut settings = Settings::default();
        settings.llm.base_url = "https://saved.example/v1".into();
        settings.llm.api_key = "saved-key".into();
        let nothing = Fixed::default();
        let fixed = Fixed {
            llm: FixedEndpoint::of("https://env.example/v1/", "env-key", ""),
            stt: FixedEndpoint::default(),
        };

        // The view shows what is in effect and says what cannot be edited.
        let view = settings.view_with(&fixed);
        assert_eq!(view["llm"]["base_url"], "https://env.example/v1");
        assert_eq!(view["llm"]["overridden"], json!(["base_url", "api_key"]));
        // Saving that view back must not store the instance's endpoint.
        let saved = settings.updated_with(view, &fixed).unwrap();
        assert_eq!(saved.llm.base_url, "https://saved.example/v1");
        assert_eq!(saved.llm.api_key, "saved-key");

        // A test with another URL in the form still goes to the fixed endpoint.
        let form = json!({"base_url": "https://api.openai.com/v1", "model": "m"});
        let tested = settings.llm.for_test(&form, &fixed.llm).unwrap();
        assert_eq!(
            (tested.base_url.as_str(), tested.api_key.as_str()),
            ("https://env.example/v1", "env-key")
        );

        // Without a fixed endpoint, neither the instance's key nor the saved
        // key may travel to a URL typed into the form.
        let key_only = FixedEndpoint::of("", "env-key", "");
        assert!(settings.llm.for_test(&form, &key_only).is_err());
        assert!(settings.llm.for_test(&form, &nothing.llm).is_err());
        let typed = json!({"base_url": "https://api.openai.com/v1", "api_key": "typed"});
        assert_eq!(
            settings.llm.for_test(&typed, &nothing.llm).unwrap().api_key,
            "typed"
        );
        assert_eq!(
            settings
                .llm
                .for_test(&json!({}), &nothing.llm)
                .unwrap()
                .api_key,
            "saved-key"
        );

        // Saving a new endpoint without a new key drops the old key.
        let mut moved = settings.view_with(&nothing);
        moved["llm"]["base_url"] = json!("https://other.example/v1");
        assert_eq!(
            settings
                .updated_with(moved.clone(), &nothing)
                .unwrap()
                .llm
                .api_key,
            ""
        );
        moved["llm"]["api_key"] = json!("new-key");
        assert_eq!(
            settings.updated_with(moved, &nothing).unwrap().llm.api_key,
            "new-key"
        );
    }

    #[test]
    fn speech_to_text_has_its_own_endpoint_and_secret() {
        let mut settings = Settings::default();
        settings.stt.mode = SttMode::Remote;
        settings.stt.remote.api_key = "stt-secret".into();
        settings.remote = RemoteLink {
            connection: "c1".into(),
            workspace: "w1".into(),
            name: "W".into(),
        };
        let nothing = Fixed::default();

        let view = settings.view_with(&nothing);
        assert!(!view.to_string().contains("stt-secret"));
        assert_eq!(view["stt"]["remote"]["api_key_set"], json!(true));
        // The link is not part of the settings document, and survives an update.
        assert!(view.get("remote").is_none());
        assert_eq!(
            settings.updated_with(view.clone(), &nothing).unwrap(),
            settings
        );

        // Another STT endpoint without its key drops the stored key; the chat key stays.
        settings.llm.api_key = "chat-key".into();
        let mut moved = settings.view_with(&nothing);
        moved["stt"]["remote"]["base_url"] = json!("http://127.0.0.1:9000/v1");
        let next = settings.updated_with(moved, &nothing).unwrap();
        assert_eq!(
            (next.stt.remote.api_key.as_str(), next.llm.api_key.as_str()),
            ("", "chat-key")
        );

        let mut bad = settings.view_with(&nothing);
        bad["stt"]["local"]["model"] = json!("enormous");
        assert!(settings.updated_with(bad, &nothing).is_err());
        let mut bad = settings.view_with(&nothing);
        bad["stt"]["language"] = json!("Bahasa Indonesia");
        assert!(settings.updated_with(bad, &nothing).is_err());

        // The transcript's identity follows the mode in use only.
        let before = settings.stt.signature();
        settings.stt.local.model = "base".into();
        assert_eq!(settings.stt.signature(), before);
        settings.stt.mode = SttMode::Local;
        assert_ne!(settings.stt.signature(), before);
    }

    #[test]
    fn a_new_workspace_starts_from_the_instance_defaults() {
        let defaults: toml::Table = toml::from_str(
            "setup_done = true\nworkspace_id = \"not-taken\"\n[media]\naudio = \"advanced\"\n[stt]\nmode = \"local\"\n[remote]\nconnection = \"x\"\nworkspace = \"y\"\n",
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let first = Settings::load_or_create(dir.path(), &defaults).unwrap();
        assert!(
            first.setup_done
                && first.media.audio == MediaMode::Advanced
                && first.stt.mode == SttMode::Local
        );
        // Identity and link never come from defaults.
        assert_eq!(first.workspace_id.len(), 32);
        assert!(!first.remote.is_linked());
        // Once created, the workspace's own file is what counts.
        let again = Settings::load_or_create(dir.path(), &toml::Table::new()).unwrap();
        assert_eq!(again, first);

        let bad: toml::Table = toml::from_str("[llm]\nvideo_frames = 99\n").unwrap();
        assert!(Settings::load_or_create(tempfile::tempdir().unwrap().path(), &bad).is_err());
    }
}
