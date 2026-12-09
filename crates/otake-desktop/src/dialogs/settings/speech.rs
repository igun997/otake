//! Speech to text: local whisper.cpp, an OpenAI-compatible endpoint, or the
//! chat model. From `SpeechForm.svelte`.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, Context, Entity, Subscription, Window};

use super::draft::SettingsDraft;
use super::requirements::Requirements;
use super::terms::TermsEditor;
use super::text_input;
use crate::api::RequirementStatus;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    field_error, icon, notice, setting, setting_with, stack, Select, SelectOption, Switch,
    TextField, Tone,
};
use crate::workspace::Workspace;

/// The modes: value, label and what the mode does.
const MODES: [(&str, &str, &str); 3] = [
    (
        "local",
        "Local (whisper.cpp)",
        "Transcribes on this computer. Nothing leaves it.",
    ),
    (
        "remote",
        "Remote endpoint",
        "Sends the audio to an OpenAI-compatible transcription endpoint.",
    ),
    (
        "chat",
        "Chat model",
        "Sends the audio to the chat model under Chat model.",
    ),
];

const SERVER_SET: &str = "Set by the server";

pub struct SpeechForm {
    draft: Entity<SettingsDraft>,
    requirements: Entity<Requirements>,
    editable: bool,
    language: Entity<InputState>,
    base_url: Entity<InputState>,
    api_key: Entity<InputState>,
    model: Entity<InputState>,
    terms: Entity<TermsEditor>,
    _subscriptions: Vec<Subscription>,
}

impl SpeechForm {
    pub fn new(
        draft: Entity<SettingsDraft>,
        requirements: Entity<Requirements>,
        editable: bool,
        workspace: Entity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SpeechForm {
        let (language_text, url_text, model_text, key_set) = {
            let value = draft.read(cx).value();
            (
                value.text("stt.language").to_owned(),
                value.text("stt.remote.base_url").to_owned(),
                value.text("stt.remote.model").to_owned(),
                value.flag("stt.remote.api_key_set"),
            )
        };
        let (language, language_sub) = text_input(
            language_text,
            "Detect",
            false,
            &draft,
            |draft, text| draft.set("stt.language", text),
            window,
            cx,
        );
        let (base_url, url_sub) = text_input(
            url_text,
            "https://api.openai.com/v1",
            false,
            &draft,
            |draft, text| {
                draft.mark("stt.remote.base_url", !super::valid_url(&text));
                draft.set("stt.remote.base_url", text);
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
            |draft, text| draft.stt_api_key_input = Some(text),
            window,
            cx,
        );
        let (model, model_sub) = text_input(
            model_text,
            "e.g. whisper-1",
            false,
            &draft,
            |draft, text| draft.set("stt.remote.model", text),
            window,
            cx,
        );
        let terms = cx.new(|cx| TermsEditor::new(workspace, window, cx));
        let observing = cx.observe(&requirements, |_, _, cx| cx.notify());
        SpeechForm {
            draft,
            requirements,
            editable,
            language,
            base_url,
            api_key,
            model,
            terms,
            _subscriptions: vec![language_sub, url_sub, key_sub, model_sub, observing],
        }
    }
}

impl Render for SpeechForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let editable = self.editable;
        let draft = self.draft.read(cx);
        let value = draft.value();
        let mode = value.text("stt.mode").to_owned();
        let mode_index = MODES
            .iter()
            .position(|(value, _, _)| *value == mode)
            .unwrap_or(0);
        let (_, mode_label, mode_detail) = MODES[mode_index];
        let overridden = |field: &str| value.overridden("stt", field);
        let key_saved = value.flag("stt.remote.api_key_set");
        let key_typed = draft.stt_api_key_input.is_some();
        let key_will_clear = draft.stt_key_will_clear();
        let speakers = value.flag("stt.speakers");
        let vad = value.flag("stt.vad");
        let local_model = value.text("stt.local.model").to_owned();
        let url_invalid = draft.is_invalid("stt.remote.base_url");

        let options = MODES
            .iter()
            .map(|(next, label, _)| {
                let draft = self.draft.clone();
                let next: &'static str = next;
                SelectOption::new(*label, *next == mode, move |_, cx| {
                    draft.update(cx, |draft, cx| {
                        draft.set("stt.mode", next);
                        cx.notify();
                    });
                })
            })
            .collect();
        let mut stack = stack()
            .child(setting(
                "Mode",
                mode_detail,
                Select::new("stt-mode", mode_label, options).disabled(!editable),
                cx,
            ))
            .child(setting(
                "Language",
                "ISO 639-1 code, for example id. Empty: detect it.",
                div()
                    .w_full()
                    .child(TextField::new(&self.language).disabled(!editable)),
                cx,
            ));

        match mode.as_str() {
            "remote" => {
                let url_locked = overridden("base_url");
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

                let key_text = if overridden("api_key") {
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
                let key_description = super::description(key_text, key_color);
                if overridden("api_key") {
                    stack = stack.child(setting_with("API key", key_description, div(), cx));
                } else {
                    stack = stack.child(setting_with(
                        "API key",
                        key_description,
                        div()
                            .w_full()
                            .child(TextField::new(&self.api_key).disabled(!editable)),
                        cx,
                    ));
                }

                let model_locked = overridden("model");
                stack = stack.child(setting(
                    "Model",
                    if model_locked {
                        SERVER_SET
                    } else {
                        "For example whisper-1."
                    },
                    div()
                        .w_full()
                        .child(TextField::new(&self.model).disabled(!editable || model_locked)),
                    cx,
                ));
            }
            "chat" => {
                stack = stack.child(notice(
                    "The audio goes to the chat model set under Chat model. Its audio input must be supported by that model.",
                    Tone::Neutral,
                    None,
                    cx,
                ));
            }
            _ => {
                let whisper = self.requirements.read(cx).get("whisper").cloned();
                let whisper_model = self.requirements.read(cx).get("whisper_model").cloned();
                let diarization = self.requirements.read(cx).get("diarization").cloned();
                let installed: Vec<String> = whisper_model
                    .map(|req| req.models)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|model| model.installed)
                    .map(|model| model.name)
                    .collect();
                // A model the file names stays in the list even when it is not installed, so a save keeps it.
                let model_options: Vec<String> =
                    if !local_model.is_empty() && !installed.contains(&local_model) {
                        std::iter::once(local_model.clone())
                            .chain(installed)
                            .collect()
                    } else {
                        installed
                    };
                let options = model_options
                    .iter()
                    .map(|name| {
                        let draft = self.draft.clone();
                        let chosen = name.clone();
                        SelectOption::new(name.clone(), *name == local_model, move |_, cx| {
                            draft.update(cx, |draft, cx| {
                                draft.set("stt.local.model", chosen.clone());
                                cx.notify();
                            });
                        })
                    })
                    .collect();
                let none = model_options.is_empty();
                stack = stack.child(setting(
                    "Whisper model",
                    "The model that transcribes on this computer.",
                    Select::new("stt-model", local_model.clone(), options)
                        .disabled(!editable || none),
                    cx,
                ));
                let whisper_ready = whisper
                    .as_ref()
                    .is_some_and(|req| req.status == RequirementStatus::Ok);
                if !whisper_ready {
                    stack = stack.child(warning(
                        "whisper.cpp is not installed. Install it under Requirements, then choose a model here.",
                        cx,
                    ));
                } else if none {
                    stack = stack.child(warning(
                        "No model is installed yet. Download one under Requirements.",
                        cx,
                    ));
                }

                let diarization_ready = diarization
                    .as_ref()
                    .is_some_and(|req| req.status == RequirementStatus::Ok);
                let draft = self.draft.clone();
                stack = stack.child(setting(
                    "Tell the speakers apart",
                    if diarization_ready {
                        "Each part of the transcript is labelled with its speaker."
                    } else {
                        "Needs the diarization requirement. Until it is installed, the transcript has no speaker names."
                    },
                    Switch::new("stt-speakers", speakers)
                        .disabled(!editable)
                        .on_change(move |on, _, cx| {
                            draft.update(cx, |draft, cx| {
                                draft.set("stt.speakers", on);
                                cx.notify();
                            });
                        }),
                    cx,
                ));

                let draft = self.draft.clone();
                stack = stack.child(setting(
                    "Skip silence (Silero VAD)",
                    "Faster, and fewer invented words in quiet parts of a recording.",
                    Switch::new("stt-vad", vad)
                        .disabled(!editable)
                        .on_change(move |on, _, cx| {
                            draft.update(cx, |draft, cx| {
                                draft.set("stt.vad", on);
                                cx.notify();
                            });
                        }),
                    cx,
                ));
            }
        }
        stack.child(self.terms.clone())
    }
}

/// A warning line with the warning icon, as the web's `.notice-warn`.
fn warning(text: &str, cx: &App) -> gpui_kit::Div {
    let p = cx.palette();
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .min_w_0()
        .text_size(theme::TEXT_SMALL)
        .line_height(px(18.))
        .text_color(p.warn)
        .child(icon(IconName::TriangleAlert, px(14.), p.warn))
        .child(div().flex_1().min_w_0().child(text.to_owned()))
}
