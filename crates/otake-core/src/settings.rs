//! Per-vault settings, stored in `<vault>/.otake/config.toml`.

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
#[serde(rename_all = "lowercase")]
pub enum AudioStrategy {
    /// An `input_audio` part of a chat completion.
    Chat,
    /// `POST /audio/transcriptions`.
    Transcription,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoStrategy {
    /// Key frames and the audio track, extracted with ffmpeg.
    Frames,
    /// The whole file as a `video_url` part.
    VideoUrl,
}

/// An OpenAI-compatible endpoint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmSettings {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub audio_strategy: AudioStrategy,
    pub transcription_model: String,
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
            audio_strategy: AudioStrategy::Chat,
            transcription_model: "whisper-1".into(),
            video_strategy: VideoStrategy::Frames,
            video_frames: 8,
            max_file_mb: 20,
            language: String::new(),
        }
    }
}

/// Model settings fixed by the server's environment (`OTAKE_LLM_BASE_URL`,
/// `OTAKE_LLM_API_KEY`, `OTAKE_LLM_MODEL`), so a server needs no key on disk.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LlmEnv {
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
}

impl LlmEnv {
    pub fn read() -> LlmEnv {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        LlmEnv {
            base_url: var("OTAKE_LLM_BASE_URL").map(|v| v.trim().trim_end_matches('/').to_string()),
            api_key: var("OTAKE_LLM_API_KEY"),
            model: var("OTAKE_LLM_MODEL").map(|v| v.trim().to_string()),
        }
    }

    /// Names of the settings the environment fixes.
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
}

impl LlmSettings {
    /// The stored settings with the environment on top.
    pub fn effective(&self) -> LlmSettings {
        self.with(&LlmEnv::read())
    }

    pub fn with(&self, env: &LlmEnv) -> LlmSettings {
        let mut llm = self.clone();
        if let Some(v) = &env.base_url {
            llm.base_url = v.clone();
        }
        if let Some(v) = &env.api_key {
            llm.api_key = v.clone();
        }
        if let Some(v) = &env.model {
            llm.model = v.clone();
        }
        llm
    }

    /// What a connection test should talk to: the stored settings, the
    /// unsaved values of the form (`base_url`, `api_key`, `model`), then the
    /// environment. Refuses to send a key to an endpoint it was not entered
    /// for: a saved or environment key only ever goes to the saved endpoint.
    pub fn for_test(&self, form: &Value, env: &LlmEnv) -> Result<LlmSettings> {
        let given = |key: &str| form[key].as_str().map(str::trim).filter(|v| !v.is_empty());
        let mut llm = self.clone();
        if let Some(v) = given("base_url") {
            llm.base_url = v.trim_end_matches('/').to_string();
        }
        if let Some(v) = given("model") {
            llm.model = v.to_string();
        }
        let typed_key = given("api_key");
        if let Some(v) = typed_key {
            llm.api_key = v.to_string();
        }
        let llm = llm.with(env);
        let other_endpoint = llm.base_url != self.with(env).base_url;
        if other_endpoint && env.api_key.is_some() {
            return Err(Error::invalid(
                "the API key comes from the server's environment and is only used with the endpoint configured there",
            ));
        }
        if other_endpoint && typed_key.is_none() {
            return Err(Error::invalid(
                "enter the API key for this endpoint: the saved key is only sent to the saved endpoint",
            ));
        }
        Ok(llm)
    }

    /// Identity of what produces the generated text; a stored failure is
    /// retried when it changes.
    pub fn signature(&self) -> String {
        format!(
            "{}|{}|{}|{:?}|{}|{:?}|{}|{}",
            &crate::sha256_hex(self.api_key.as_bytes())[..8],
            self.base_url,
            self.model,
            self.audio_strategy,
            self.transcription_model,
            self.video_strategy,
            self.video_frames,
            self.language
        )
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
    /// Stable id of this vault; namespaces its documents in a shared store.
    pub vault_id: String,
    pub setup_done: bool,
    pub adapter: AdapterSettings,
    pub media: MediaSettings,
    pub llm: LlmSettings,
    pub daily: DailySettings,
    pub attachments: AttachmentSettings,
}

const FILE: &str = "config.toml";

impl Settings {
    /// Load the vault's settings, creating them (with a fresh vault id) on first open.
    pub fn load_or_create(data_dir: &Path) -> Result<Settings> {
        let path = data_dir.join(FILE);
        let mut settings = match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str::<Settings>(&text)
                .map_err(|e| Error::invalid(format!("{}: {e}", path.display())))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
            Err(e) => return Err(e.into()),
        };
        if settings.vault_id.is_empty() {
            settings.vault_id = uuid::Uuid::new_v4().simple().to_string();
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

    /// The settings as the API shows them: secrets replaced by `*_set` flags,
    /// and the model settings as they are in effect.
    pub fn view(&self) -> Value {
        self.view_with(&LlmEnv::read())
    }

    pub fn view_with(&self, env: &LlmEnv) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        if let Some(root) = value.as_object_mut() {
            root.remove("vault_id");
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
            let effective = self.llm.with(env);
            llm.remove("api_key");
            llm.insert(
                "api_key_set".into(),
                Value::Bool(!effective.api_key.is_empty()),
            );
            llm.insert("base_url".into(), Value::String(effective.base_url));
            llm.insert("model".into(), Value::String(effective.model));
            llm.insert("overridden".into(), env.overridden().into());
        }
        value
    }

    /// Apply a `view`-shaped document. A secret that is absent or null keeps
    /// its stored value; an empty string clears it.
    pub fn updated(&self, input: Value) -> Result<Settings> {
        self.updated_with(input, &LlmEnv::read())
    }

    pub fn updated_with(&self, mut input: Value, env: &LlmEnv) -> Result<Settings> {
        let take_secret = |input: &mut Value, parent: &str, key: &str| -> Option<String> {
            let object = input.pointer_mut(parent)?.as_object_mut()?;
            object.remove(&format!("{key}_set"));
            match object.remove(key)? {
                Value::String(s) => Some(s),
                _ => None,
            }
        };
        let token = take_secret(&mut input, "/adapter/uteke", "token");
        let api_key = take_secret(&mut input, "/llm", "api_key");

        let mut next: Settings =
            serde_json::from_value(input).map_err(|e| Error::invalid(format!("settings: {e}")))?;
        next.vault_id = self.vault_id.clone();
        next.adapter.uteke.token = token.unwrap_or_else(|| self.adapter.uteke.token.clone());
        next.llm.api_key = api_key.clone().unwrap_or_else(|| self.llm.api_key.clone());
        // What the environment fixes is shown, not edited: keep what is stored.
        if env.base_url.is_some() {
            next.llm.base_url = self.llm.base_url.clone();
        }
        if env.model.is_some() {
            next.llm.model = self.llm.model.clone();
        }
        next.validate()?;
        // A stored key belongs to the endpoint it was entered for: it is
        // never sent to another one.
        if next.llm.base_url != self.llm.base_url && api_key.is_none() {
            next.llm.api_key.clear();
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
        self.daily.folder = crate::paths::normalize(self.daily.folder.trim())?;
        self.attachments.folder = crate::paths::normalize(self.attachments.folder.trim())?;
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
            vault_id: "v1".into(),
            ..Settings::default()
        };
        settings.llm.api_key = "sk-secret".into();
        settings.adapter.uteke.token = "tok".into();

        let view = settings.view();
        let text = view.to_string();
        assert!(
            !text.contains("sk-secret") && !text.contains("\"tok\"") && !text.contains("vault_id")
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
        assert_eq!(next.vault_id, "v1");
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
    fn environment_wins_and_keys_stay_with_their_endpoint() {
        let mut settings = Settings::default();
        settings.llm.base_url = "https://saved.example/v1".into();
        settings.llm.api_key = "saved-key".into();
        let env = LlmEnv {
            base_url: Some("https://env.example/v1".into()),
            api_key: Some("env-key".into()),
            model: None,
        };

        // The view shows what is in effect and says what cannot be edited.
        let view = settings.view_with(&env);
        assert_eq!(view["llm"]["base_url"], "https://env.example/v1");
        assert_eq!(view["llm"]["overridden"], json!(["base_url", "api_key"]));
        // Saving that view back must not store the environment's endpoint.
        let saved = settings.updated_with(view, &env).unwrap();
        assert_eq!(saved.llm.base_url, "https://saved.example/v1");
        assert_eq!(saved.llm.api_key, "saved-key");

        // A test with another URL in the form still goes to the environment's endpoint.
        let form = json!({"base_url": "https://api.openai.com/v1", "model": "m"});
        let tested = settings.llm.for_test(&form, &env).unwrap();
        assert_eq!(
            (tested.base_url.as_str(), tested.api_key.as_str()),
            ("https://env.example/v1", "env-key")
        );

        // Without an environment endpoint, neither the environment's key nor
        // the saved key may travel to a URL typed into the form.
        let key_only = LlmEnv {
            api_key: Some("env-key".into()),
            ..LlmEnv::default()
        };
        assert!(settings.llm.for_test(&form, &key_only).is_err());
        assert!(settings.llm.for_test(&form, &LlmEnv::default()).is_err());
        let typed = json!({"base_url": "https://api.openai.com/v1", "api_key": "typed"});
        assert_eq!(
            settings
                .llm
                .for_test(&typed, &LlmEnv::default())
                .unwrap()
                .api_key,
            "typed"
        );
        assert_eq!(
            settings
                .llm
                .for_test(&json!({}), &LlmEnv::default())
                .unwrap()
                .api_key,
            "saved-key"
        );

        // Saving a new endpoint without a new key drops the old key.
        let mut moved = settings.view_with(&LlmEnv::default());
        moved["llm"]["base_url"] = json!("https://other.example/v1");
        assert_eq!(
            settings
                .updated_with(moved.clone(), &LlmEnv::default())
                .unwrap()
                .llm
                .api_key,
            ""
        );
        moved["llm"]["api_key"] = json!("new-key");
        assert_eq!(
            settings
                .updated_with(moved, &LlmEnv::default())
                .unwrap()
                .llm
                .api_key,
            "new-key"
        );
    }

    #[test]
    fn load_creates_vault_id_once() {
        let dir = tempfile::tempdir().unwrap();
        let first = Settings::load_or_create(dir.path()).unwrap();
        assert_eq!(first.vault_id.len(), 32);
        assert_eq!(
            Settings::load_or_create(dir.path()).unwrap().vault_id,
            first.vault_id
        );
    }
}
