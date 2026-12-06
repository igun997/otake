//! Files: where the daily notes, pasted attachments and meeting minutes go.
//! From `FilesForm.svelte`.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, Subscription, Window};

use super::draft::SettingsDraft;
use super::text_input;
use crate::ui::{setting, stack, TextField};

pub struct FilesForm {
    editable: bool,
    daily_folder: Entity<InputState>,
    daily_format: Entity<InputState>,
    attachments: Entity<InputState>,
    minutes: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl FilesForm {
    pub fn new(
        draft: Entity<SettingsDraft>,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FilesForm {
        let (folder, format, attachments, minutes) = {
            let value = draft.read(cx).value();
            (
                value.text("daily.folder").to_owned(),
                value.text("daily.format").to_owned(),
                value.text("attachments.folder").to_owned(),
                value.text("minutes.folder").to_owned(),
            )
        };
        let (daily_folder, folder_sub) = text_input(
            folder,
            "Workspace root",
            false,
            &draft,
            |draft, text| draft.set("daily.folder", text),
            window,
            cx,
        );
        let (daily_format, format_sub) = text_input(
            format,
            "",
            false,
            &draft,
            |draft, text| draft.set("daily.format", text),
            window,
            cx,
        );
        let (attachments, attachments_sub) = text_input(
            attachments,
            "",
            false,
            &draft,
            |draft, text| draft.set("attachments.folder", text),
            window,
            cx,
        );
        let (minutes, minutes_sub) = text_input(
            minutes,
            "Meetings",
            false,
            &draft,
            |draft, text| draft.set("minutes.folder", text),
            window,
            cx,
        );
        FilesForm {
            editable,
            daily_folder,
            daily_format,
            attachments,
            minutes,
            _subscriptions: vec![folder_sub, format_sub, attachments_sub, minutes_sub],
        }
    }
}

impl Render for FilesForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editable = self.editable;
        stack()
            .child(setting(
                "Daily notes folder",
                "Empty: the workspace root.",
                div()
                    .w_full()
                    .child(TextField::new(&self.daily_folder).disabled(!editable)),
                cx,
            ))
            .child(setting(
                "Daily note file name format",
                "",
                div()
                    .w_full()
                    .child(TextField::new(&self.daily_format).disabled(!editable)),
                cx,
            ))
            .child(setting(
                "Attachments folder",
                "Where files pasted or dropped into notes are stored.",
                div()
                    .w_full()
                    .child(TextField::new(&self.attachments).disabled(!editable)),
                cx,
            ))
            .child(setting(
                "Meeting minutes folder",
                "Minutes of recordings are written here, using the chat model.",
                div()
                    .w_full()
                    .child(TextField::new(&self.minutes).disabled(!editable)),
                cx,
            ))
    }
}
