//! Settings: who may open a workspace of the server, as `MembersSection.svelte`:
//! the members and their roles, the invitations waiting, the form that invites,
//! and the links the server hands back, with whether a mail carried them.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AnyElement, App, AsyncApp, Context, Div, Entity, FontWeight, Subscription, WeakEntity,
    Window,
};

use crate::api::{Call, HandedLink, Invite, Member, MemberRole, Members, RemoteWorkspace};
use crate::app::OtakeContext;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::times::format_time;
use crate::ui::{
    ask_confirm, chip, code_block, empty_note, field, field_hint, icon_button, notice, row, rows,
    setting, show_toast, spinner, stack, Button, ConfirmPrompt, Select, SelectOption, TextField,
    ToastKind, Tone,
};

use super::server::{self, Managed, ServerTarget};
use super::tokens::copy_text;

/// The server and workspace the section shows.
#[derive(Clone, Debug, PartialEq)]
struct Scope {
    connection: String,
    workspace: String,
}

/// An action on the server. One runs at a time, and its buttons wait for it.
#[derive(Clone, Debug, PartialEq)]
enum Pending {
    Invite,
    Resend(String),
    Revoke(String),
    Role(String),
    Remove(String),
    Reset(String),
}

/// The last link the server handed back, with what its mail did.
struct Shown {
    title: String,
    link: String,
    note: String,
}

/// The body of the section, without its title: the settings dialog lays
/// it out among the others.
pub struct MembersSection {
    target: Entity<ServerTarget>,
    /// The server and workspace the state below belongs to.
    scope: Option<Scope>,
    /// Counts the changes of scope: an answer for an earlier scope is dropped.
    generation: u64,
    members: Option<Members>,
    load_error: String,
    members_error: String,
    invites_error: String,
    invite_error: String,
    shown: Option<Shown>,
    busy: Option<Pending>,
    email: Entity<InputState>,
    role: MemberRole,
    _observing: Subscription,
    _submit: Subscription,
}

impl MembersSection {
    pub fn new(
        target: Entity<ServerTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MembersSection {
        let _observing = cx.observe(&target, |this, _, cx| {
            this.sync(cx);
            cx.notify();
        });
        let email = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("name@example.com")
                .submit_on_enter(true)
        });
        let _submit = cx.subscribe_in(
            &email,
            window,
            |this: &mut MembersSection, _: &Entity<InputState>, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.invite(window, cx);
                }
            },
        );
        let mut section = MembersSection {
            target,
            scope: None,
            generation: 0,
            members: None,
            load_error: String::new(),
            members_error: String::new(),
            invites_error: String::new(),
            invite_error: String::new(),
            shown: None,
            busy: None,
            email,
            role: MemberRole::Editor,
            _observing,
            _submit,
        };
        section.sync(cx);
        section
    }

    /// Follows the managed server the target shows: loads the members of the
    /// chosen workspace when the server or the workspace changed, and drops
    /// what was loaded when there is no server to manage.
    fn sync(&mut self, cx: &mut Context<Self>) {
        let managed = self.target.read(cx).managed();
        let scope = managed.and_then(|managed| {
            let chosen = self
                .scope
                .as_ref()
                .filter(|scope| scope.connection == managed.connection.id)
                .map(|scope| scope.workspace.as_str());
            pick_workspace(chosen, managed.linked.as_deref(), &managed.info.workspaces).map(
                |workspace| Scope {
                    connection: managed.connection.id.clone(),
                    workspace,
                },
            )
        });
        if scope != self.scope {
            self.switch(scope, cx);
        }
    }

    /// Another server or workspace is shown: what was loaded for the last one
    /// goes, and its answers are dropped when they come.
    fn switch(&mut self, scope: Option<Scope>, cx: &mut Context<Self>) {
        self.generation += 1;
        self.scope = scope;
        self.members = None;
        self.load_error.clear();
        self.members_error.clear();
        self.invites_error.clear();
        self.invite_error.clear();
        self.shown = None;
        self.busy = None;
        if self.scope.is_some() {
            self.load(cx);
        }
        cx.notify();
    }

    fn choose(&mut self, workspace: String, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        if self.busy.is_some() || scope.workspace == workspace {
            return;
        }
        self.switch(
            Some(Scope {
                connection: scope.connection,
                workspace,
            }),
            cx,
        );
    }

    /// Reads the members and the invitations of the shown workspace.
    fn load(&self, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        let generation = self.generation;
        let call = cx.api().server_members(&scope.connection, &scope.workspace);
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match answer {
                    Ok(members) => {
                        this.members = Some(members);
                        this.load_error.clear();
                    }
                    Err(e) => this.load_error = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Runs `call` as `pending`. Its answer goes to `done` while the same
    /// workspace is shown; a failure is shown where `pending` puts it.
    fn run<T: 'static>(
        &mut self,
        pending: Pending,
        call: Call<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.busy = Some(pending.clone());
        self.errors(&pending).clear();
        let generation = self.generation;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                if this.generation != generation {
                    return;
                }
                this.busy = None;
                match answer {
                    Ok(value) => done(this, value, window, cx),
                    Err(e) => *this.errors(&pending) = e.message,
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The message slot of an action: the invite form, the invitations or the members.
    fn errors(&mut self, pending: &Pending) -> &mut String {
        match pending {
            Pending::Invite => &mut self.invite_error,
            Pending::Resend(_) | Pending::Revoke(_) => &mut self.invites_error,
            Pending::Role(_) | Pending::Remove(_) | Pending::Reset(_) => &mut self.members_error,
        }
    }

    /// Asks `prompt` over the dialog; when the admin says yes, runs `then`
    /// unless the shown workspace or the busy state changed meanwhile.
    fn confirmed(
        &mut self,
        prompt: ConfirmPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let generation = self.generation;
        let answer = ask_confirm(window, cx, prompt);
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            this.update_in(cx, |this, window, cx| {
                if this.generation == generation && this.busy.is_none() {
                    then(this, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn invite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.email.read(cx).value().trim().to_owned();
        let Some(scope) = self.scope.clone() else {
            return;
        };
        if address.is_empty() || self.busy.is_some() {
            return;
        }
        let call = cx
            .api()
            .invite_member(&scope.connection, &scope.workspace, &address, self.role);
        self.run(
            Pending::Invite,
            call,
            window,
            cx,
            move |this, link: HandedLink, window, cx| {
                this.email
                    .update(cx, |input, cx| input.set_value("", window, cx));
                this.shown = Some(Shown {
                    title: format!("Invitation for {address}"),
                    note: invite_note(&address, link.mailed, link.mail_error.as_deref()),
                    link: link.link,
                });
                this.load(cx);
            },
        );
    }

    fn resend(&mut self, invite: &Invite, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let call = cx
            .api()
            .resend_invite(&scope.connection, &scope.workspace, &invite.id);
        let address = invite.email.clone();
        self.run(
            Pending::Resend(invite.id.clone()),
            call,
            window,
            cx,
            move |this, link: HandedLink, _, cx| {
                this.shown = Some(Shown {
                    title: format!("Invitation for {address}"),
                    note: invite_note(&address, link.mailed, link.mail_error.as_deref()),
                    link: link.link,
                });
                this.load(cx);
            },
        );
    }

    fn revoke(&mut self, invite: &Invite, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let id = invite.id.clone();
        let prompt = ConfirmPrompt::new(
            "Revoke invitation?",
            format!("The link for {} stops working at once.", invite.email),
        )
        .ok("Revoke")
        .danger();
        self.confirmed(prompt, window, cx, move |this, window, cx| {
            let call = cx
                .api()
                .revoke_invite(&scope.connection, &scope.workspace, &id);
            this.run(
                Pending::Revoke(id.clone()),
                call,
                window,
                cx,
                |this, _, window, cx| {
                    show_toast(window, cx, ToastKind::Ok, "Invitation revoked.");
                    this.load(cx);
                },
            );
        });
    }

    fn set_role(
        &mut self,
        member: &Member,
        role: MemberRole,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        if self.busy.is_some() || member.role == role {
            return;
        }
        let call = cx
            .api()
            .set_member_role(&scope.connection, &scope.workspace, &member.id, role);
        self.run(
            Pending::Role(member.id.clone()),
            call,
            window,
            cx,
            |this, _: Member, _, cx| this.load(cx),
        );
    }

    fn reset(&mut self, member: &Member, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let call = cx
            .api()
            .reset_member_password(&scope.connection, &scope.workspace, &member.id);
        let address = member.email.clone();
        self.run(
            Pending::Reset(member.id.clone()),
            call,
            window,
            cx,
            move |this, link: HandedLink, _, _| {
                this.shown = Some(Shown {
                    title: format!("Password reset for {address}"),
                    note: reset_note(&address, link.mailed, link.mail_error.as_deref()),
                    link: link.link,
                });
            },
        );
    }

    fn remove(&mut self, member: &Member, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.scope.clone() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let id = member.id.clone();
        let prompt = ConfirmPrompt::new(
            format!("Remove {}?", member.name),
            format!(
                "{} loses access to this workspace. Someone left in no workspace loses their account, with its tokens.",
                member.email
            ),
        )
        .ok("Remove")
        .danger();
        self.confirmed(prompt, window, cx, move |this, window, cx| {
            let call = cx
                .api()
                .remove_member(&scope.connection, &scope.workspace, &id);
            this.run(
                Pending::Remove(id.clone()),
                call,
                window,
                cx,
                |this, _, window, cx| {
                    show_toast(window, cx, ToastKind::Ok, "Member removed.");
                    this.load(cx);
                },
            );
        });
    }

    fn workspace_choice(&self, managed: &Managed, this: &WeakEntity<Self>, cx: &App) -> Div {
        let workspaces = &managed.info.workspaces;
        let current = self.scope.as_ref().map(|scope| scope.workspace.as_str());
        let control: AnyElement = if let [only] = workspaces.as_slice() {
            div()
                .text_size(theme::TEXT_UI)
                .text_color(cx.palette().text)
                .truncate()
                .child(only.name.clone())
                .into_any_element()
        } else {
            let name = workspaces
                .iter()
                .find(|workspace| Some(workspace.id.as_str()) == current)
                .map(|workspace| workspace.name.clone())
                .unwrap_or_default();
            let options = workspaces
                .iter()
                .map(|workspace| {
                    let this = this.clone();
                    let id = workspace.id.clone();
                    SelectOption::new(
                        workspace.name.clone(),
                        current == Some(workspace.id.as_str()),
                        move |_, cx| {
                            this.update(cx, |this, cx| this.choose(id.clone(), cx)).ok();
                        },
                    )
                })
                .collect();
            Select::new("members-workspace", name, options)
                .disabled(self.busy.is_some())
                .into_any_element()
        };
        setting("Workspace", "The members who may open it.", control, cx)
    }

    fn members_block(&self, page: &Members, this: &WeakEntity<Self>, cx: &App) -> Div {
        let busy = self.busy.as_ref();
        let items: Vec<Div> = page
            .members
            .iter()
            .enumerate()
            .map(|(i, member)| member_row(i, member, busy, this, cx))
            .collect();
        let items = if items.is_empty() {
            vec![muted_row("No members yet.", cx)]
        } else {
            items
        };
        let mut block = stack().child(block_title("Members", cx));
        if !self.members_error.is_empty() {
            block = block.child(notice(self.members_error.clone(), Tone::Danger, None, cx));
        }
        block.child(rows(cx).children(items))
    }

    fn invites_block(&self, page: &Members, this: &WeakEntity<Self>, cx: &App) -> Div {
        let busy = self.busy.as_ref();
        let items: Vec<Div> = page
            .invites
            .iter()
            .enumerate()
            .map(|(i, invite)| invite_row(i, invite, busy, this, cx))
            .collect();
        let items = if items.is_empty() {
            vec![muted_row("No invitations waiting.", cx)]
        } else {
            items
        };
        let mut block = stack().child(block_title("Pending invitations", cx));
        if !self.invites_error.is_empty() {
            block = block.child(notice(self.invites_error.clone(), Tone::Danger, None, cx));
        }
        block.child(rows(cx).children(items))
    }

    fn invite_form(&self, this: &WeakEntity<Self>, cx: &App) -> Div {
        let email_empty = self.email.read(cx).value().trim().is_empty();
        let roles = [MemberRole::Editor, MemberRole::Viewer]
            .into_iter()
            .map(|role| {
                let this = this.clone();
                SelectOption::new(role_label(role), self.role == role, move |_, cx| {
                    this.update(cx, |this, cx| {
                        this.role = role;
                        cx.notify();
                    })
                    .ok();
                })
            })
            .collect();
        let invite = this.clone();
        let form = div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(px(12.))
            .child(div().flex_1().min_w(px(200.)).child(field(
                "Email",
                TextField::new(&self.email),
                cx,
            )))
            .child(div().w(px(140.)).child(field(
                "Role",
                Select::new("invite-role", role_label(self.role), roles),
                cx,
            )))
            .child(
                Button::new("invite")
                    .label("Invite")
                    .primary()
                    .disabled(email_empty || self.busy.is_some())
                    .busy(self.busy == Some(Pending::Invite))
                    .on_click(move |window, cx| {
                        invite.update(cx, |this, cx| this.invite(window, cx)).ok();
                    }),
            );
        let mut block = stack()
            .child(block_title("Invite by email", cx))
            .child(form);
        if !self.invite_error.is_empty() {
            block = block.child(notice(self.invite_error.clone(), Tone::Danger, None, cx));
        }
        block
    }
}

/// The workspace the section shows: the one shown before on the same server
/// while it is still there, else the linked one, else the first.
fn pick_workspace(
    chosen: Option<&str>,
    linked: Option<&str>,
    listed: &[RemoteWorkspace],
) -> Option<String> {
    let has = |id: &str| listed.iter().any(|workspace| workspace.id == id);
    chosen
        .filter(|id| has(id))
        .or(linked.filter(|id| has(id)))
        .or(listed.first().map(|workspace| workspace.id.as_str()))
        .map(str::to_owned)
}

impl Render for MembersSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let mut body = stack().child(server::header(&self.target, cx));
        let Some(managed) = self.target.read(cx).managed() else {
            return body;
        };
        if managed.info.workspaces.is_empty() {
            return body.child(empty_note(
                "This server has no workspaces yet. Create one on the server, then invite people into it.",
                cx,
            ));
        }
        body = body
            .child(self.workspace_choice(&managed, &this, cx))
            .child(field_hint("Editor: can read and change", cx))
            .child(field_hint("Viewer: can read", cx));
        if !self.load_error.is_empty() {
            body = body.child(notice(self.load_error.clone(), Tone::Danger, None, cx));
        }
        let Some(page) = &self.members else {
            let waiting = if self.load_error.is_empty() {
                loading(cx)
            } else {
                let retry = this.clone();
                div()
                    .flex()
                    .child(Button::new("members-retry").label("Try again").on_click(
                        move |_, cx| {
                            retry.update(cx, |this, cx| this.load(cx)).ok();
                        },
                    ))
            };
            return body.child(waiting);
        };
        if !page.mail {
            body = body.child(field_hint(
                "The server has no mail server set up. Invitations and reset links are handed over here, for you to pass on. Set one up under Email.",
                cx,
            ));
        }
        body = body
            .child(self.members_block(page, &this, cx))
            .child(self.invites_block(page, &this, cx))
            .child(self.invite_form(&this, cx));
        if let Some(shown) = &self.shown {
            body = body.child(shown_block(shown, cx));
        }
        body
    }
}

/// One member: name, and email with the last sign-in; the role, a password
/// reset and a removal.
fn member_row(
    i: usize,
    member: &Member,
    busy: Option<&Pending>,
    this: &WeakEntity<MembersSection>,
    cx: &App,
) -> Div {
    let muted = cx.palette().text_muted;
    let locked = busy.is_some();
    let resetting = matches!(busy, Some(Pending::Reset(id)) if *id == member.id);
    let roles = [MemberRole::Editor, MemberRole::Viewer]
        .into_iter()
        .map(|role| {
            let this = this.clone();
            let member = member.clone();
            SelectOption::new(role_label(role), role == member.role, move |window, cx| {
                this.update(cx, |this, cx| this.set_role(&member, role, window, cx))
                    .ok();
            })
        })
        .collect();
    let reset_this = this.clone();
    let reset_member = member.clone();
    let remove_this = this.clone();
    let remove_member = member.clone();
    row(cx)
        .flex_wrap()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w(px(200.))
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .text_size(theme::TEXT_UI)
                        .font_weight(FontWeight::MEDIUM)
                        .child(member.name.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(muted)
                        .child(member_meta(member)),
                ),
        )
        .child(div().w(px(120.)).child(
            Select::new(("member-role", i), role_label(member.role), roles).disabled(locked),
        ))
        .child(
            Button::new(("reset-member", i))
                .label("Reset password")
                .ghost()
                .small()
                .disabled(locked)
                .busy(resetting)
                .on_click(move |window, cx| {
                    reset_this
                        .update(cx, |this, cx| this.reset(&reset_member, window, cx))
                        .ok();
                }),
        )
        .child(
            icon_button(("remove-member", i), IconName::Trash, "Remove", px(28.), cx).on_click(
                move |_, window, cx| {
                    remove_this
                        .update(cx, |this, cx| this.remove(&remove_member, window, cx))
                        .ok();
                },
            ),
        )
}

/// One invitation: the address, the role and the dates, whether it was mailed,
/// and the buttons to send it again or revoke it.
fn invite_row(
    i: usize,
    invite: &Invite,
    busy: Option<&Pending>,
    this: &WeakEntity<MembersSection>,
    cx: &App,
) -> Div {
    let muted = cx.palette().text_muted;
    let locked = busy.is_some();
    let resending = matches!(busy, Some(Pending::Resend(id)) if *id == invite.id);
    let revoking = matches!(busy, Some(Pending::Revoke(id)) if *id == invite.id);
    let resend_this = this.clone();
    let resend_invite = invite.clone();
    let revoke_this = this.clone();
    let revoke_invite = invite.clone();
    let (mailed, tone) = if invite.mailed {
        ("Mailed", Tone::Neutral)
    } else {
        ("Not mailed", Tone::Warn)
    };
    row(cx)
        .flex_wrap()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w(px(200.))
                .min_w_0()
                .child(
                    div()
                        .min_w_0()
                        .text_size(theme::TEXT_UI)
                        .font_weight(FontWeight::MEDIUM)
                        .child(invite.email.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(muted)
                        .child(format!(
                            "{} · sent {} · expires {}",
                            role_label(invite.role),
                            format_time(invite.created),
                            format_time(invite.expires)
                        )),
                ),
        )
        .child(chip(mailed, tone, cx))
        .child(
            Button::new(("resend-invite", i))
                .label("Send again")
                .ghost()
                .small()
                .disabled(locked)
                .busy(resending)
                .on_click(move |window, cx| {
                    resend_this
                        .update(cx, |this, cx| this.resend(&resend_invite, window, cx))
                        .ok();
                }),
        )
        .child(
            Button::new(("revoke-invite", i))
                .label("Revoke")
                .ghost()
                .small()
                .disabled(locked)
                .busy(revoking)
                .on_click(move |window, cx| {
                    revoke_this
                        .update(cx, |this, cx| this.revoke(&revoke_invite, window, cx))
                        .ok();
                }),
        )
}

/// The link the server handed back, for whom it is, with a copy button and
/// what its mail did.
fn shown_block(shown: &Shown, cx: &App) -> Div {
    let copy = shown.link.clone();
    stack()
        .child(code_block(
            Some(shown.title.clone().into()),
            Some(
                Button::new("copy-link")
                    .label("Copy")
                    .icon(IconName::Copy)
                    .small()
                    .on_click(move |window, cx| {
                        copy_text(copy.clone(), "Link copied.", window, cx);
                    })
                    .into_any_element(),
            ),
            shown.link.clone(),
            cx,
        ))
        .child(field_hint(shown.note.clone(), cx))
}

/// What the admin is told about the mail of an invitation link.
fn invite_note(address: &str, mailed: bool, mail_error: Option<&str>) -> String {
    if mailed {
        format!("The invitation was mailed to {address}. The link works too.")
    } else if let Some(error) = mail_error {
        format!("The mail was not sent: {error}. Pass this link on yourself.")
    } else {
        "Mail is not set up, so pass this link on yourself.".to_owned()
    }
}

/// What the admin is told about the mail of a password reset link.
fn reset_note(address: &str, mailed: bool, mail_error: Option<&str>) -> String {
    if mailed {
        format!("The link was mailed to {address}. It works once, for 1 hour.")
    } else if let Some(error) = mail_error {
        format!("The mail was not sent: {error}. Pass this link on yourself. It works once, for 1 hour.")
    } else {
        "Pass this link on yourself. It works once, for 1 hour.".to_owned()
    }
}

/// The word that names a role in a select and a line.
fn role_label(role: MemberRole) -> &'static str {
    match role {
        MemberRole::Editor => "Editor",
        MemberRole::Viewer => "Viewer",
    }
}

/// `email · last seen <time>`, or `email · joined <time> · never signed in`.
fn member_meta(member: &Member) -> String {
    match member.last_seen {
        Some(seen) => format!("{} · last seen {}", member.email, format_time(seen)),
        None => format!(
            "{} · joined {} · never signed in",
            member.email,
            format_time(member.joined)
        ),
    }
}

fn block_title(text: &'static str, cx: &App) -> Div {
    div()
        .text_size(theme::TEXT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.palette().text_muted)
        .child(text)
}

fn muted_row(text: &str, cx: &App) -> Div {
    row(cx).child(
        div()
            .text_size(theme::TEXT_UI)
            .text_color(cx.palette().text_muted)
            .child(text.to_owned()),
    )
}

fn loading(cx: &App) -> Div {
    let muted = cx.palette().text_muted;
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(spinner(px(12.), muted))
        .child(
            div()
                .text_size(theme::TEXT_SMALL)
                .text_color(muted)
                .child("Loading members…"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace(id: &str) -> RemoteWorkspace {
        RemoteWorkspace {
            id: id.to_owned(),
            name: id.to_owned(),
        }
    }

    #[test]
    fn the_shown_workspace_is_the_chosen_one_then_the_linked_one_then_the_first() {
        let listed = [workspace("a"), workspace("b"), workspace("c")];
        assert_eq!(
            pick_workspace(Some("b"), Some("c"), &listed).as_deref(),
            Some("b")
        );
        assert_eq!(
            pick_workspace(Some("gone"), Some("c"), &listed).as_deref(),
            Some("c")
        );
        assert_eq!(
            pick_workspace(None, Some("gone"), &listed).as_deref(),
            Some("a")
        );
        assert_eq!(pick_workspace(None, None, &[]), None);
    }
}
