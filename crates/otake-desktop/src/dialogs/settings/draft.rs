//! The settings as the forms edit them: the server's JSON, the secrets typed
//! but not saved yet, and what a save sends. Plain logic, so the rules are
//! tested here without a window.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::api::Settings;
use gpui_kit::EventEmitter;

/// What the settings dialog hears from its forms.
pub enum DraftEvent {
    /// Enter in a text field submits the form, as the web's form does.
    Submit,
}

impl EventEmitter<DraftEvent> for SettingsDraft {}

/// The settings being edited. Secrets are write-only: the server says only
/// whether one is set, so a secret is sent only when the user typed it.
pub struct SettingsDraft {
    value: Settings,
    /// `None`: keep the saved token. `Some("")`: remove it. `Some(text)`: replace it.
    pub token_input: Option<String>,
    /// The chat model key, and the speech to text key below it.
    pub api_key_input: Option<String>,
    pub stt_api_key_input: Option<String>,
    llm_base_url: String,
    stt_base_url: String,
    /// Fields the forms found wrong; a save waits until none is left.
    invalid: BTreeSet<&'static str>,
}

impl SettingsDraft {
    pub fn new(source: Settings) -> SettingsDraft {
        SettingsDraft {
            llm_base_url: source.text("llm.base_url").to_owned(),
            stt_base_url: source.text("stt.remote.base_url").to_owned(),
            value: source,
            token_input: None,
            api_key_input: None,
            stt_api_key_input: None,
            invalid: BTreeSet::new(),
        }
    }

    pub fn value(&self) -> &Settings {
        &self.value
    }

    pub fn set(&mut self, path: &str, value: impl Into<Value>) {
        self.value.set(path, value);
    }

    /// Mark `field` as wrong (or right again). Saving is blocked while any is marked.
    pub fn mark(&mut self, field: &'static str, invalid: bool) {
        if invalid {
            self.invalid.insert(field);
        } else {
            self.invalid.remove(field);
        }
    }

    pub fn can_save(&self) -> bool {
        self.invalid.is_empty()
    }

    /// Whether the forms marked `field` as wrong.
    pub fn is_invalid(&self, field: &str) -> bool {
        self.invalid.contains(field)
    }

    /// Saving drops the saved chat key: the endpoint changed and no new key is typed.
    pub fn llm_key_will_clear(&self) -> bool {
        self.value.flag("llm.api_key_set")
            && self.api_key_input.is_none()
            && self.value.text("llm.base_url") != self.llm_base_url
    }

    /// Saving drops the saved speech to text key: the endpoint changed and no new key is typed.
    pub fn stt_key_will_clear(&self) -> bool {
        self.value.flag("stt.remote.api_key_set")
            && self.stt_api_key_input.is_none()
            && self.value.text("stt.remote.base_url") != self.stt_base_url
    }

    /// The body of a save: the settings, with each secret only when it was typed.
    pub fn to_payload(&self) -> Settings {
        let mut payload = self.value.clone();
        let secrets = [
            ("adapter.uteke.token", &self.token_input),
            ("llm.api_key", &self.api_key_input),
            ("stt.remote.api_key", &self.stt_api_key_input),
        ];
        for (path, typed) in secrets {
            match typed {
                Some(text) => payload.set(path, text.as_str()),
                None => remove(&mut payload, path),
            }
        }
        payload
    }

    /// Whether saving would change the server: the payload differs from `saved`.
    pub fn is_dirty(&self, saved: &Settings) -> bool {
        self.to_payload() != *saved
    }
}

/// Delete the value at a dotted path, if there is one.
fn remove(settings: &mut Settings, path: &str) {
    let (parent, key) = path.rsplit_once('.').unwrap_or(("", path));
    let mut at = &mut settings.0;
    for part in parent.split('.').filter(|part| !part.is_empty()) {
        match at.get_mut(part) {
            Some(next) => at = next,
            None => return,
        }
    }
    if let Some(object) = at.as_object_mut() {
        object.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn saved() -> Settings {
        Settings(json!({
            "adapter": {"kind": "uteke", "uteke": {"mode": "managed", "binary": "", "url": "", "token_set": false}},
            "llm": {"base_url": "https://api.example.com/v1", "api_key_set": true, "model": "vision", "max_file_mb": 20, "overridden": []},
            "stt": {"mode": "remote", "remote": {"base_url": "https://stt.example.com/v1", "api_key_set": false, "model": "whisper-1"}, "overridden": []},
            "media": {"image": "reference", "audio": "reference", "video": "reference", "pdf_text": true},
            "daily": {"folder": "", "format": "YYYY-MM-DD"}
        }))
    }

    #[test]
    fn an_untouched_draft_sends_the_saved_settings_and_is_clean() {
        let saved = saved();
        let draft = SettingsDraft::new(saved.clone());
        assert_eq!(draft.to_payload(), saved);
        assert!(!draft.is_dirty(&saved));
    }

    #[test]
    fn an_edit_makes_the_draft_dirty_and_reverting_it_makes_it_clean() {
        let saved = saved();
        let mut draft = SettingsDraft::new(saved.clone());
        draft.set("media.image", "advanced");
        assert!(draft.is_dirty(&saved));
        draft.set("media.image", "reference");
        assert!(!draft.is_dirty(&saved));
    }

    #[test]
    fn a_saved_secret_is_not_sent_until_it_is_typed() {
        let saved = saved();
        let mut draft = SettingsDraft::new(saved.clone());
        assert!(draft.to_payload().get("llm.api_key").is_null());
        draft.api_key_input = Some("sk-new".into());
        assert_eq!(draft.to_payload().text("llm.api_key"), "sk-new");
        assert!(draft.is_dirty(&saved));
    }

    #[test]
    fn an_emptied_secret_is_sent_as_an_empty_string_to_clear_it() {
        let mut draft = SettingsDraft::new(saved());
        draft.token_input = Some(String::new());
        assert_eq!(draft.to_payload().get("adapter.uteke.token"), &json!(""));
    }

    #[test]
    fn changing_the_chat_endpoint_clears_the_saved_key_unless_a_new_one_is_typed() {
        let mut draft = SettingsDraft::new(saved());
        assert!(!draft.llm_key_will_clear());
        draft.set("llm.base_url", "https://other.example.com/v1");
        assert!(draft.llm_key_will_clear());
        draft.api_key_input = Some("sk".into());
        assert!(!draft.llm_key_will_clear());
    }

    #[test]
    fn changing_the_speech_endpoint_clears_only_its_own_saved_key() {
        let mut draft = SettingsDraft::new(Settings(json!({
            "stt": {"remote": {"base_url": "https://a.example.com", "api_key_set": true}}
        })));
        draft.set("stt.remote.base_url", "https://b.example.com");
        assert!(draft.stt_key_will_clear());
        assert!(!draft.llm_key_will_clear());
    }

    #[test]
    fn a_marked_field_blocks_the_save_until_it_is_right_again() {
        let mut draft = SettingsDraft::new(saved());
        assert!(draft.can_save());
        draft.mark("llm.max_file_mb", true);
        assert!(!draft.can_save());
        draft.mark("llm.max_file_mb", false);
        assert!(draft.can_save());
    }
}
