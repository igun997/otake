//! Browser: which browser the agents of this Otake drive: Obscura, which Otake downloads and
//! keeps, or a Chrome that is installed on this machine. Each workspace switches the browser
//! on for its own agent (Agent); this is only about the program. From `BrowserSection.svelte`.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{div, px, Context, Entity, Subscription, WeakEntity, Window};

use super::requirements::{card as requirement_card, Requirements};
use crate::api::{Api, BrowserInfo};
use crate::theme::ActivePalette as _;
use crate::ui::{
    chip, field, field_hint, notice, setting, show_toast, stack, Button, Segmented, Switch,
    TextField, ToastKind, Tone,
};
use crate::workspace::Workspace;

pub struct BrowserSection {
    api: Api,
    requirements: Entity<Requirements>,
    /// `None` until the answer comes in.
    info: Option<BrowserInfo>,
    load_error: String,
    /// 0: Obscura; 1: Chrome.
    engine: usize,
    path: Entity<InputState>,
    private_network: bool,
    saving: bool,
    _subscriptions: Vec<Subscription>,
}

impl BrowserSection {
    pub fn new(
        workspace: Entity<Workspace>,
        requirements: Entity<Requirements>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> BrowserSection {
        let api = workspace.read(cx).api().clone();
        let path = cx.new(|cx| InputState::new(window, cx).placeholder("Found by itself"));
        // An install that ended, or a browser found since: what was found is asked for again.
        let watching = cx.observe_in(&requirements, window, |this: &mut Self, _, window, cx| {
            this.load(false, window, cx);
        });
        let typed = cx.observe(&path, |_, _, cx| cx.notify());
        let mut section = BrowserSection {
            api,
            requirements,
            info: None,
            load_error: String::new(),
            engine: 0,
            path,
            private_network: false,
            saving: false,
            _subscriptions: vec![watching, typed],
        };
        section.load(true, window, cx);
        section
    }

    /// Reads which browser is set and whether it was found. `fill`: the form takes the answer;
    /// otherwise only what was found is taken, and what is being typed stays.
    fn load(&mut self, fill: bool, window: &mut Window, cx: &mut Context<Self>) {
        let call = self.api.browser();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(info) => {
                        if fill || this.info.is_none() {
                            this.take(&info, window, cx);
                        }
                        this.info = Some(info);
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

    fn take(&mut self, info: &BrowserInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.engine = usize::from(info.engine == "chrome");
        self.private_network = info.private_network;
        let path = info.path.clone();
        self.path
            .update(cx, |input, cx| input.set_value(path, window, cx));
    }

    fn dirty(&self, cx: &Context<Self>) -> bool {
        self.info.as_ref().is_some_and(|info| {
            (self.engine == 1) != (info.engine == "chrome")
                || self.private_network != info.private_network
                || self.path.read(cx).value().trim() != info.path
        })
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        let engine = if self.engine == 1 {
            "chrome"
        } else {
            "obscura"
        };
        let path = self.path.read(cx).value().trim().to_owned();
        let call = self.api.save_browser(engine, &path, self.private_network);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = call.await;
            this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match answer {
                    Ok(info) => {
                        this.take(&info, window, cx);
                        this.info = Some(info);
                        show_toast(
                            window,
                            cx,
                            ToastKind::Ok,
                            "Saved. The next request uses it.",
                        );
                    }
                    Err(e) => show_toast(window, cx, ToastKind::Error, e.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Render for BrowserSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let this: WeakEntity<Self> = cx.entity().downgrade();
        let mut body = stack().child(field_hint(
            "The agent of a workspace can open web pages when its workspace allows it (Settings, Agent). This is the browser it drives. It has no window: you see what it did as pictures with each request.",
            cx,
        ));
        if !self.load_error.is_empty() {
            return body.child(notice(self.load_error.clone(), Tone::Danger, None, cx));
        }
        let Some(info) = self.info.clone() else {
            return body.child(field_hint("Loading…", cx));
        };
        let dirty = self.dirty(cx);

        let engine = this.clone();
        body = body
            .child(field(
                "Browser",
                Segmented::new(
                    "browser-engine",
                    vec!["Obscura".into(), "Chrome or Chromium".into()],
                    self.engine,
                )
                .on_change(move |index, _, cx| {
                    engine
                        .update(cx, |this, cx| {
                            this.engine = index;
                            cx.notify();
                        })
                        .ok();
                }),
                cx,
            ))
            .child(field_hint(
                if self.engine == 0 {
                    "A small browser made for this. Otake downloads it (about 70 MB) and keeps it up to date."
                } else {
                    "For sites that do not work in Obscura. It has to be installed on this machine already."
                },
                cx,
            ));

        // What was found, or the requirement's own card with its download.
        if dirty {
            body = body.child(div().flex().child(chip("Save to check", Tone::Neutral, cx)));
        } else if let Some(path) = &info.found.path {
            let name = if info.found.engine == "chrome" {
                "Chrome"
            } else {
                "Obscura"
            };
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(chip("Ready", Tone::Ok, cx))
                    .child(field_hint(
                        format!(
                            "{name} {} at {path}",
                            info.found.version.clone().unwrap_or_default()
                        ),
                        cx,
                    )),
            );
        } else {
            let row = self.requirements.read(cx).get("browser").cloned();
            match row {
                Some(req) if info.engine == "obscura" && info.found.installable => {
                    body = body.child(requirement_card(&self.requirements, &req, true, cx));
                }
                _ => {
                    body = body.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(chip("Not found", Tone::Warn, cx))
                            .child(field_hint(
                                if info.engine == "obscura" {
                                    "Obscura has no download for this machine. Choose Chrome, or give the path of an Obscura you installed."
                                } else {
                                    "No Chrome or Chromium was found. Install one, or give its path below."
                                },
                                cx,
                            )),
                    );
                }
            }
        }

        let (private, save) = (this.clone(), this.clone());
        body.child(field(
            "Path of the program (optional)",
            TextField::new(&self.path),
            cx,
        ))
        .child(setting(
            "Let it open addresses of this network",
            "Such as an intranet, 192.168.x.x or localhost. Off, the agent reaches the internet only, so a web page cannot send it to a device or service inside your network.",
            Switch::new("browser-private", self.private_network).on_change(move |on, _, cx| {
                private
                    .update(cx, |this, cx| {
                        this.private_network = on;
                        cx.notify();
                    })
                    .ok();
            }),
            cx,
        ))
        .child(
            div().flex().justify_end().child(
                Button::new("browser-save")
                    .label("Save the browser")
                    .primary()
                    .busy(self.saving)
                    .disabled(self.saving || !dirty)
                    .on_click(move |window, cx| {
                        save.update(cx, |this, cx| this.save(window, cx)).ok();
                    }),
            ),
        )
        .text_color(palette.text)
    }
}
