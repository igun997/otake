//! Chat model: the endpoint that answers for the advanced media, the chat
//! speech to text and the minutes. From `ChatForm.svelte`.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, Subscription, Window};
use serde_json::{json, Map, Value};

use super::draft::SettingsDraft;
use super::{description, text_input, valid_url};
use crate::api::{Settings, Status};
use crate::app::OtakeContext as _;
use crate::assets::IconName;
use crate::theme::ActivePalette as _;
use crate::ui::{
    field_error, field_hint, notice, setting, setting_with, stack, Button, Select, SelectOption,
    TextField, Tone,
};
use crate::workspace::Workspace;

const SERVER_SET: &str = "Set by the server's environment";

/// The outcome of the last connection test.
#[derive(Clone)]
struct TestResult {
    ok: bool,
    message: String,
}

pub struct ChatForm {
    draft: Entity<SettingsDraft>,
    workspace: Entity<Workspace>,
    workspace_id: String,
    editable: bool,
    base_url: Entity<InputState>,
    api_key: Entity<InputState>,
    model: Entity<InputState>,
    frames: Entity<InputState>,
    max_mb: Entity<InputState>,
    language: Entity<InputState>,
    testing: bool,
    result: Option<TestResult>,
    _subscriptions: Vec<Subscription>,
}

impl ChatForm {
    pub fn new(
        draft: Entity<SettingsDraft>,
        workspace: Entity<Workspace>,
        workspace_id: String,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChatForm {
        let (url, model, frames, max_mb, language, key_set) = {
            let value = draft.read(cx).value();
            (
                value.text("llm.base_url").to_owned(),
                value.text("llm.model").to_owned(),
                value.number("llm.video_frames").to_string(),
                value.number("llm.max_file_mb").to_string(),
                value.text("llm.language").to_owned(),
                value.flag("llm.api_key_set"),
            )
        };
        let (base_url, url_sub) = text_input(
            url,
            "https://api.openai.com/v1",
            false,
            &draft,
            |draft, text| {
                draft.mark("llm.base_url", !valid_url(&text));
                draft.set("llm.base_url", text);
            },
            window,
            cx,
        );
        let placeholder = if key_set {
            "Saved. Type to replace."
        } else {
            "Not set"
        };
        let (api_key, key_sub) = text_input(
            String::new(),
            placeholder,
            true,
            &draft,
            |draft, text| draft.api_key_input = Some(text),
            window,
            cx,
        );
        let (model, model_sub) = text_input(
            model,
            "A multimodal chat model",
            false,
            &draft,
            |draft, text| draft.set("llm.model", text),
            window,
            cx,
        );
        let (frames, frames_sub) = text_input(
            frames,
            "",
            false,
            &draft,
            |draft, text| {
                let count = text
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .filter(|n| (1..=32).contains(n));
                draft.mark("llm.video_frames", count.is_none());
                if let Some(count) = count {
                    draft.set("llm.video_frames", count);
                }
            },
            window,
            cx,
        );
        let (max_mb, max_sub) = text_input(
            max_mb,
            "",
            false,
            &draft,
            |draft, text| {
                let mb = text.trim().parse::<u64>().ok().filter(|n| *n >= 1);
                draft.mark("llm.max_file_mb", mb.is_none());
                if let Some(mb) = mb {
                    draft.set("llm.max_file_mb", mb);
                }
            },
            window,
            cx,
        );
        let (language, language_sub) = text_input(
            language,
            "The model decides",
            false,
            &draft,
            |draft, text| draft.set("llm.language", text),
            window,
            cx,
        );
        ChatForm {
            draft,
            workspace,
            workspace_id,
            editable,
            base_url,
            api_key,
            model,
            frames,
            max_mb,
            language,
            testing: false,
            result: None,
            _subscriptions: vec![
                url_sub,
                key_sub,
                model_sub,
                frames_sub,
                max_sub,
                language_sub,
            ],
        }
    }

    /// Ask the endpoint for one word, with the unsaved endpoint fields on top.
    fn test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut overrides = Map::new();
        {
            let draft = self.draft.read(cx);
            let value = draft.value();
            if !value.overridden("llm", "base_url") {
                overrides.insert("base_url".into(), json!(value.text("llm.base_url")));
            }
            if !value.overridden("llm", "model") {
                overrides.insert("model".into(), json!(value.text("llm.model")));
            }
            if !value.overridden("llm", "api_key") {
                if let Some(key) = &draft.api_key_input {
                    overrides.insert("api_key".into(), json!(key));
                }
            }
        }
        self.testing = true;
        self.result = None;
        let call = cx
            .api()
            .test_llm(&self.workspace_id, Value::Object(overrides));
        let this = cx.weak_entity();
        cx.notify();
        window
            .spawn(cx, async move |cx| {
                let answer = call.await;
                this.update_in(cx, |this, _, cx| {
                    this.testing = false;
                    this.result = Some(match answer {
                        Ok(test) if test.ok => TestResult {
                            ok: true,
                            message: format!("{}: {}", test.model, test.message),
                        },
                        Ok(test) => TestResult {
                            ok: false,
                            message: test.message,
                        },
                        Err(e) => TestResult {
                            ok: false,
                            message: e.message,
                        },
                    });
                    cx.notify();
                })
                .ok();
            })
            .detach();
    }
}

impl Render for ChatForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let editable = self.editable;
        let draft = self.draft.read(cx);
        let value: &Settings = draft.value();
        let strategy = value.text("llm.video_strategy").to_owned();
        let frames_strategy = strategy != "video_url";
        let url_locked = value.overridden("llm", "base_url");
        let key_locked = value.overridden("llm", "api_key");
        let model_locked = value.overridden("llm", "model");
        let key_saved = value.flag("llm.api_key_set");
        let key_typed = draft.api_key_input.is_some();
        let key_will_clear = draft.llm_key_will_clear();
        let url_invalid = draft.is_invalid("llm.base_url");
        let frames_invalid = draft.is_invalid("llm.video_frames");
        let mb_invalid = draft.is_invalid("llm.max_file_mb");
        let ffmpeg_missing = self
            .workspace
            .read(cx)
            .status
            .as_ref()
            .is_some_and(|status: &Status| !status.ffmpeg);
        let testing = self.testing;
        let result = self.result.clone();

        let mut stack = stack().child(field_hint(
            "Used for advanced media, chat speech to text, and the summaries of meeting minutes.",
            cx,
        ));
        if ffmpeg_missing {
            stack = stack.child(notice(
                "ffmpeg was not found. Video frames and format conversion need ffmpeg.",
                Tone::Warn,
                Some(IconName::TriangleAlert),
                cx,
            ));
        }

        stack = stack.child(setting(
            "Base URL",
            if url_locked {
                SERVER_SET
            } else {
                "OpenAI-compatible endpoint."
            },
            div()
                .w_full()
                .child(TextField::new(&self.base_url).disabled(!editable || url_locked)),
            cx,
        ));
        if url_invalid {
            stack = stack.child(field_error(
                "Enter a full address, starting with http:// or https://.",
                cx,
            ));
        }

        let key_text = if key_locked {
            SERVER_SET.to_owned()
        } else if key_will_clear {
            "The URL changed: the saved key is removed unless you type a new one.".into()
        } else if key_saved && !key_typed {
            "Saved.".into()
        } else {
            "Not set.".into()
        };
        let key_color = if key_will_clear {
            p.danger
        } else {
            p.text_muted
        };
        let key_control = if key_locked {
            div().into_any_element()
        } else {
            div()
                .w_full()
                .child(TextField::new(&self.api_key).disabled(!editable))
                .into_any_element()
        };
        stack = stack.child(setting_with(
            "API key",
            description(key_text, key_color),
            key_control,
            cx,
        ));

        stack = stack.child(setting(
            "Model",
            if model_locked {
                SERVER_SET
            } else {
                "A multimodal chat model."
            },
            div()
                .w_full()
                .child(TextField::new(&self.model).disabled(!editable || model_locked)),
            cx,
        ));

        let options = [
            ("frames", "Key frames and audio track"),
            ("video_url", "Whole file"),
        ]
        .iter()
        .map(|(next, label)| {
            let draft = self.draft.clone();
            let next: &'static str = next;
            SelectOption::new(
                *label,
                (next == "frames") == frames_strategy,
                move |_, cx| {
                    draft.update(cx, |draft, cx| {
                        draft.set("llm.video_strategy", next);
                        cx.notify();
                    });
                },
            )
        })
        .collect();
        let strategy_label = if frames_strategy {
            "Key frames and audio track"
        } else {
            "Whole file"
        };
        stack = stack.child(setting(
            "Video strategy",
            if frames_strategy {
                "Sends a few key frames and the audio track."
            } else {
                "Sends the whole file."
            },
            Select::new("llm-video", strategy_label, options).disabled(!editable),
            cx,
        ));

        if frames_strategy {
            stack = stack.child(setting(
                "Frames per video",
                "",
                div()
                    .w_full()
                    .child(TextField::new(&self.frames).disabled(!editable)),
                cx,
            ));
            if frames_invalid {
                stack = stack.child(field_error("Enter a whole number from 1 to 32.", cx));
            }
        }

        stack = stack.child(setting(
            "Max file size (MB)",
            "Larger files are downscaled or refused.",
            div()
                .w_full()
                .child(TextField::new(&self.max_mb).disabled(!editable)),
            cx,
        ));
        if mb_invalid {
            stack = stack.child(field_error("Enter a whole number of at least 1.", cx));
        }

        stack = stack.child(setting(
            "Language of generated text",
            "",
            div()
                .w_full()
                .child(TextField::new(&self.language).disabled(!editable)),
            cx,
        ));

        let (connection_text, connection_color) = match &result {
            Some(result) if result.ok => (result.message.clone(), p.ok),
            Some(result) => (result.message.clone(), p.danger),
            None => (
                "Checks that the endpoint answers with the model above.".into(),
                p.text_muted,
            ),
        };
        let test_control = Button::new("llm-test")
            .label("Test connection")
            // The web's button has no icon; the spinner shows while it runs.
            .busy(testing)
            .disabled(!editable || testing)
            .on_click({
                let this = cx.weak_entity();
                move |window, cx| {
                    let _ = this.update(cx, |form, cx| form.test(window, cx));
                }
            });
        stack.child(setting_with(
            "Connection",
            description(connection_text, connection_color),
            test_control,
            cx,
        ))
    }
}
