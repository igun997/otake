//! Media: how images, audio and video are indexed, and whether PDFs have
//! their text read. From `MediaForm.svelte`.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window};

use super::draft::SettingsDraft;
use super::tokens::{hint_text_line, Ink};
use crate::ui::{setting, stack, Segmented, Switch};

/// The media kinds: the setting's path, its name, and what each mode does.
const KINDS: [(&str, &str, &str, &str, &str); 3] = [
    (
        "media.image",
        "Images",
        "Indexed by file name and by the notes that embed the picture.",
        "The model describes each picture, and the description is indexed.",
        "media-image",
    ),
    (
        "media.audio",
        "Audio",
        "Indexed by file name and by the notes that embed the file.",
        "Transcribed with the speech to text. With a chat model set, the transcript is also summarised.",
        "media-audio",
    ),
    (
        "media.video",
        "Video",
        "Indexed by file name and by the notes that embed the file.",
        "Key frames go to the chat model, and the audio track is transcribed with the speech to text.",
        "media-video",
    ),
];

pub struct MediaForm {
    draft: Entity<SettingsDraft>,
    editable: bool,
}

impl MediaForm {
    pub fn new(draft: Entity<SettingsDraft>, editable: bool) -> MediaForm {
        MediaForm { draft, editable }
    }
}

impl Render for MediaForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editable = self.editable;
        let mut stack = stack().child(hint_text_line(
            &[
                ("Reference only", Ink::Italic),
                (" indexes files by name and by the notes that embed them. ", Ink::Plain),
                ("Advanced", Ink::Italic),
                (" sends the file to the chat model, and its description or transcript is indexed.", Ink::Plain),
            ],
            cx,
        ));
        for (path, label, reference, advanced, name) in KINDS {
            let advanced_on = self.draft.read(cx).value().text(path) == "advanced";
            let text = if advanced_on { advanced } else { reference };
            let draft = self.draft.clone();
            let segmented = Segmented::new(
                name,
                vec!["Reference only".into(), "Advanced".into()],
                usize::from(advanced_on),
            )
            .disabled(!editable)
            .on_change(move |index, _, cx| {
                draft.update(cx, |draft, cx| {
                    draft.set(path, if index == 0 { "reference" } else { "advanced" });
                    cx.notify();
                });
            });
            stack = stack.child(setting(label, text, segmented, cx));
        }

        let pdf_on = self.draft.read(cx).value().flag("media.pdf_text");
        let draft = self.draft.clone();
        stack.child(setting(
            "Extract text from documents",
            "The text of PDF, Word and PowerPoint files is indexed, so search finds words inside them.",
            Switch::new("media-pdf", pdf_on)
                .disabled(!editable)
                .on_change(move |on, _, cx| {
                    draft.update(cx, |draft, cx| {
                        draft.set("media.pdf_text", on);
                        cx.notify();
                    });
                }),
            cx,
        ))
    }
}
