//! A listed plugin in full, as `PluginListingDialog.svelte` shows it: its icon, who made it,
//! its screenshots one at a time, what it does, and where it comes from. Install hands over to
//! the question every install asks; nothing is installed from here directly.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{
    div, img, px, App, ClickEvent, Context, Div, Image, ObjectFit, SharedString, Window,
};

use crate::api::{Api, Listed};
use crate::assets::IconName;
use crate::plugins::{picture, plugin_icon};
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    chip, close_prompt, field_hint, icon_button, open_prompt, spinner, stack, Button, Modal,
    ModalSize, Tone,
};

/// What Install runs.
pub type Install = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the dialog is opened with.
pub struct Listing {
    pub api: Api,
    /// The id of the marketplace that lists the plugin.
    pub market: String,
    /// The name of that marketplace, when it is not Otake's own.
    pub source: Option<String>,
    pub plugin: Listed,
    pub icon: Option<Arc<Image>>,
    pub installed: bool,
    /// Asks to install the plugin: runs after this dialog closed.
    pub install: Install,
}

/// A screenshot on its way, in, or one that is no picture.
enum Shot {
    Loading,
    Ready(Arc<Image>),
    Failed,
}

struct ListingBody {
    listing: Listing,
    shots: Vec<Shot>,
    /// The screenshot on screen.
    current: usize,
}

/// Opens the dialog over the settings, which stay open under it.
pub fn open(listing: Listing, window: &mut Window, cx: &mut App) {
    let title = listing.plugin.name.clone();
    let body = cx.new(|cx: &mut Context<ListingBody>| {
        let shots = listing
            .plugin
            .screenshots
            .iter()
            .map(|_| Shot::Loading)
            .collect();
        for (index, path) in listing.plugin.screenshots.iter().enumerate() {
            let call = listing.api.marketplace_picture(&listing.market, path);
            cx.spawn(async move |this, cx| {
                let shot = match call.await.ok().and_then(picture) {
                    Some(image) => Shot::Ready(image),
                    None => Shot::Failed,
                };
                this.update(cx, |this, cx| {
                    this.shots[index] = shot;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        ListingBody {
            listing,
            shots,
            current: 0,
        }
    });
    open_prompt(
        window,
        cx,
        Modal::new(title).size(ModalSize::Large).body(body),
    );
}

impl ListingBody {
    /// The screenshots that are pictures, or still on their way, with their place among them.
    fn shown(&self) -> Vec<&Shot> {
        self.shots
            .iter()
            .filter(|shot| !matches!(shot, Shot::Failed))
            .collect()
    }

    /// The screenshot on screen between its two arrows, and which one of how many it is.
    fn screenshots(&self, cx: &mut Context<Self>) -> Option<Div> {
        let p = cx.palette().clone();
        let shown = self.shown();
        let count = shown.len();
        if count == 0 {
            return None;
        }
        let current = self.current.min(count - 1);
        let stage = div()
            .flex()
            .items_center()
            .justify_center()
            .w_full()
            .h(px(400.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(p.border)
            .bg(p.bg_callout);
        let stage = match shown[current] {
            Shot::Ready(image) => stage.child(
                img(image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            ),
            _ => stage.child(spinner(px(20.), p.text_muted)),
        };
        let mut column = div().flex().flex_col().gap(px(8.)).child(stage);
        if count > 1 {
            let step = |by: isize, cx: &mut Context<Self>| {
                let weak = cx.weak_entity();
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    weak.update(cx, |this, cx| {
                        let last = this.shown().len().saturating_sub(1);
                        this.current = this.current.min(last).saturating_add_signed(by).min(last);
                        cx.notify();
                    })
                    .ok();
                }
            };
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(
                        icon_button(
                            "shot-previous",
                            IconName::ArrowLeft,
                            "Previous screenshot",
                            px(28.),
                            cx,
                        )
                        .on_click(step(-1, cx)),
                    )
                    .child(field_hint(
                        format!("Screenshot {} of {count}", current + 1),
                        cx,
                    ))
                    .child(
                        icon_button(
                            "shot-next",
                            IconName::ArrowRight,
                            "Next screenshot",
                            px(28.),
                            cx,
                        )
                        .on_click(step(1, cx)),
                    ),
            );
        }
        Some(column)
    }
}

impl Render for ListingBody {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.palette().clone();
        let plugin = &self.listing.plugin;

        let by = match (plugin.author.is_empty(), &plugin.version) {
            (false, Some(version)) => format!("By {} · Version {version}", plugin.author),
            (false, None) => format!("By {}", plugin.author),
            (true, Some(version)) => format!("Version {version}"),
            (true, None) => String::new(),
        };
        let mut chips = div().flex().flex_wrap().gap(px(6.));
        chips = chips.child(match &self.listing.source {
            None => chip("Reviewed by Otake", Tone::Ok, cx),
            Some(source) => chip(format!("From {source}"), Tone::Neutral, cx),
        });
        for category in &plugin.categories {
            chips = chips.child(chip(category.clone(), Tone::Neutral, cx));
        }

        let action = if self.listing.installed {
            chip("Installed", Tone::Ok, cx).into_any_element()
        } else {
            let install = self.listing.install.clone();
            Button::new("listing-install")
                .label("Install")
                .primary()
                .on_click(move |window, cx| {
                    close_prompt(window, cx);
                    install(window, cx);
                })
                .into_any_element()
        };

        let mut column = stack().child(
            div()
                .flex()
                .items_start()
                .gap(px(16.))
                .child(plugin_icon(self.listing.icon.as_ref(), 64., cx))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .flex_1()
                        .min_w_0()
                        .child(field_hint(by, cx))
                        .child(
                            div()
                                .text_size(theme::TEXT_UI)
                                .line_height(px(21.))
                                .text_color(p.text)
                                .child(plugin.description.clone()),
                        )
                        .child(chips),
                )
                .child(div().flex_none().child(action)),
        );
        if let Some(screenshots) = self.screenshots(cx) {
            column = column.child(screenshots);
        }
        for paragraph in plugin
            .about
            .split("\n\n")
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            column = column.child(
                div()
                    .text_size(theme::TEXT_UI)
                    .line_height(px(22.))
                    .text_color(p.text)
                    .child(SharedString::from(paragraph.to_owned())),
            );
        }

        let page = format!("https://github.com/{}", plugin.repository);
        let mut links = div().flex().flex_wrap().gap(px(8.)).child(
            Button::new("listing-source")
                .label(format!("github.com/{}", plugin.repository))
                .ghost()
                .small()
                .on_click(move |_, cx| cx.open_url(&page)),
        );
        if let Some(homepage) = plugin.homepage.clone() {
            links = links.child(
                Button::new("listing-homepage")
                    .label("Website")
                    .ghost()
                    .small()
                    .on_click(move |_, cx| cx.open_url(&homepage)),
            );
        }
        column.child(links)
    }
}
