//! Agent: what the agent of this workspace may reach beyond its files: the browser, and the
//! sites it may open there. Saved with the other settings of the workspace. From
//! `AgentForm.svelte`.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, Context, Entity, Subscription, Window};

use super::draft::SettingsDraft;
use super::text_input;
use crate::ui::{field, field_hint, setting, stack, Switch, TextField};

pub struct AgentForm {
    draft: Entity<SettingsDraft>,
    editable: bool,
    sites: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// The sites as they are typed in one line: apart by commas or spaces.
pub(super) fn sites_of(text: &str) -> Vec<String> {
    text.split([',', ' ', '\n'])
        .map(str::trim)
        .filter(|site| !site.is_empty())
        .map(str::to_owned)
        .collect()
}

impl AgentForm {
    pub fn new(
        draft: Entity<SettingsDraft>,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AgentForm {
        let known = draft
            .read(cx)
            .value()
            .get("agent.sites")
            .as_array()
            .map(|sites| {
                sites
                    .iter()
                    .filter_map(|site| site.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        let (sites, sites_sub) = text_input(
            known,
            "app.example.com, *.example.org",
            false,
            &draft,
            |draft, text| draft.set("agent.sites", sites_of(&text)),
            window,
            cx,
        );
        AgentForm {
            draft,
            editable,
            sites,
            _subscriptions: vec![sites_sub],
        }
    }
}

impl Render for AgentForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editable = self.editable;
        let on = self.draft.read(cx).value().flag("agent.browser");
        let draft = self.draft.clone();
        let mut body = stack().child(setting(
            "Let the agent use a browser",
            "It opens web pages, reads them, fills in forms and takes pictures of what it sees, to do what a request asks. It has its own browser, apart from yours, and starts each request signed out.",
            Switch::new("agent-browser", on)
                .disabled(!editable)
                .on_change(move |on, _, cx| {
                    draft.update(cx, |draft, cx| {
                        draft.set("agent.browser", on);
                        cx.notify();
                    });
                }),
            cx,
        ));
        if on {
            body = body
                .child(field(
                    "Sites it may open",
                    div()
                        .w_full()
                        .child(TextField::new(&self.sites).disabled(!editable)),
                    cx,
                ))
                .child(field_hint(
                    "Apart by commas. *.example.org is every site below example.org. Empty: any site on the internet. The agent never reaches addresses of your own network unless that is allowed under Browser.",
                    cx,
                ))
                .child(field_hint(
                    "Passwords for these sites belong in the vault, where the agent can use them without seeing them.",
                    cx,
                ));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::sites_of;

    #[test]
    fn sites_are_read_apart_by_commas_and_spaces() {
        assert_eq!(
            sites_of(" app.example.com,*.example.org  intranet.example "),
            ["app.example.com", "*.example.org", "intranet.example"]
        );
        assert!(sites_of(" , ").is_empty());
    }
}
