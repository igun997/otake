//! The overlay layer of a window: the dialog, the prompt over it and the
//! toasts. It is a presentation plugin of the window's root, registered by
//! [`init`], so every window opened with `gpui_kit::open_window` has one.
//!
//! The dialog and the prompt keep the focus inside themselves (the kit's focus
//! trap), close on Escape and on a click outside, and give the focus back to
//! where it was when they close.

use std::time::Duration;

use std::rc::Rc;

use gpui_kit::base::{FocusTrapElement as _, Root, RootPlugin};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{
    anchored, deferred, div, hsla, point, px, AnyElement, App, AsyncApp, ClickEvent, Context,
    ElementId, Entity, FocusHandle, KeyDownEvent, MouseDownEvent, Pixels, Render, SharedString,
    Size, WeakEntity, Window,
};

use super::button::focus_border;
use super::focus_handle_for;
use super::icon;
use super::modal::Modal;
use super::popover::Popover;
use super::toast::{ToastAction, ToastKind};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};

/// Registers the overlay layer. Call once, after `gpui_kit::init` and before
/// the first window opens.
pub fn init(cx: &mut App) {
    Root::register_plugin::<Overlays>(cx, Overlays::new);
}

/// The layer of the window that holds the overlays, for the functions of
/// this module and of `modal`, `prompt` and `toast`.
pub(crate) fn layer(window: &Window, cx: &App) -> Entity<Overlays> {
    Root::read(window, cx)
        .plugin::<Overlays>()
        .expect("the window has an overlay layer: open it with gpui_kit::open_window")
}

/// Which of the two stacked overlays something is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    /// A dialog: one at a time, replaced when another is opened.
    Dialog,
    /// A prompt: drawn over the dialog, so that a confirm can ask from inside it.
    Prompt,
}

/// An overlay on screen: what it shows, its focus and where the focus goes
/// back to when it closes.
struct Open {
    modal: Modal,
    panel: FocusHandle,
    returned: Option<FocusHandle>,
}

/// A popover on screen: what it shows, its focus and where the focus goes back to when it closes.
struct PopoverOpen {
    popover: Popover,
    panel: FocusHandle,
    returned: Option<FocusHandle>,
}

struct Toast {
    id: u64,
    kind: ToastKind,
    message: SharedString,
    action: Option<ToastAction>,
}

/// The overlays of one window. Opened and closed through [`crate::ui`].
pub(crate) struct Overlays {
    dialog: Option<Open>,
    prompt: Option<Open>,
    popover: Option<PopoverOpen>,
    toasts: Vec<Toast>,
    next_toast: u64,
}

impl Overlays {
    /// Whether a dialog is on screen: a sheet under it takes no click outside as a dismissal.
    pub(crate) fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    fn new(_: &mut Window, _: &mut Context<Self>) -> Self {
        Self {
            dialog: None,
            prompt: None,
            popover: None,
            toasts: Vec::new(),
            next_toast: 1,
        }
    }

    /// Shows `modal` in `slot`, replacing what was there. The focus goes to
    /// the modal's focus handle, or to its panel.
    pub(crate) fn open(
        &mut self,
        slot: Slot,
        modal: Modal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = match slot {
            Slot::Dialog => self.dialog.take(),
            Slot::Prompt => self.prompt.take(),
        };
        // A replaced overlay gives back the focus it was given, not the one
        // it took from the overlay it replaces.
        let returned = previous
            .and_then(|previous| previous.returned)
            .or_else(|| window.focused(cx));
        let panel = cx.focus_handle();
        let target = modal.focus.clone().unwrap_or_else(|| panel.clone());
        let open = Open {
            modal,
            panel,
            returned,
        };
        match slot {
            Slot::Dialog => self.dialog = Some(open),
            Slot::Prompt => self.prompt = Some(open),
        }
        window.focus(&target, cx);
        cx.notify();
    }

    /// Closes what is in `slot` and gives the focus back. The body is dropped
    /// after this call, so a body that is closing itself is not freed under
    /// its own event.
    pub(crate) fn close(&mut self, slot: Slot, window: &mut Window, cx: &mut Context<Self>) {
        let closed = match slot {
            Slot::Dialog => self.dialog.take(),
            Slot::Prompt => self.prompt.take(),
        };
        let Some(closed) = closed else {
            return;
        };
        cx.notify();
        if let Some(returned) = &closed.returned {
            window.focus(returned, cx);
        }
        cx.defer(move |_| drop(closed));
    }

    /// Shows a popover, replacing the one that is open. The focus goes to the
    /// popover's focus handle, or to its panel.
    pub(crate) fn open_popover(
        &mut self,
        popover: Popover,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.popover.take();
        let returned = previous
            .and_then(|previous| previous.returned)
            .or_else(|| window.focused(cx));
        let panel = cx.focus_handle();
        let target = popover.focus.clone().unwrap_or_else(|| panel.clone());
        self.popover = Some(PopoverOpen {
            popover,
            panel,
            returned,
        });
        window.focus(&target, cx);
        cx.notify();
    }

    /// Closes the popover and gives the focus back.
    pub(crate) fn close_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(closed) = self.popover.take() else {
            return;
        };
        cx.notify();
        if let Some(returned) = &closed.returned {
            window.focus(returned, cx);
        }
        cx.defer(move |_| drop(closed));
    }

    pub(crate) fn popover_open(&self) -> bool {
        self.popover.is_some()
    }

    /// Shows a toast. It leaves by itself: errors after 7 seconds, the rest
    /// after 3.5, or when its close button is pressed. A toast with an action
    /// stays until the action or its close button is pressed.
    pub(crate) fn push_toast(
        &mut self,
        kind: ToastKind,
        message: SharedString,
        action: Option<ToastAction>,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_toast;
        self.next_toast += 1;
        let stays = action.is_some();
        self.toasts.push(Toast {
            id,
            kind,
            message,
            action,
        });
        cx.notify();
        if stays {
            return;
        }
        let lifetime = match kind {
            ToastKind::Error => Duration::from_secs(7),
            ToastKind::Info | ToastKind::Ok => Duration::from_millis(3500),
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor().timer(lifetime).await;
            this.update(cx, |this, cx| this.dismiss_toast(id, cx)).ok();
        })
        .detach();
    }

    fn dismiss_toast(&mut self, id: u64, cx: &mut Context<Self>) {
        let before = self.toasts.len();
        self.toasts.retain(|toast| toast.id != id);
        if self.toasts.len() != before {
            cx.notify();
        }
    }
}

impl RootPlugin for Overlays {
    fn has_open_layers(&self, _cx: &App) -> bool {
        self.dialog.is_some()
            || self.prompt.is_some()
            || self.popover.is_some()
            || !self.toasts.is_empty()
    }
}

impl Render for Overlays {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let viewport = window.viewport_size();
        // Absolute children are placed against this box, so it fills the window.
        let mut layer = div().size_full();
        // Only the topmost overlay takes a click outside it as a dismissal: a
        // click on a prompt is not a click outside the dialog below it.
        let dialog_on_top = self.prompt.is_none();
        if let Some(open) = &self.dialog {
            let dismiss = dialog_on_top;
            layer = layer.child(render_overlay(
                Slot::Dialog,
                open,
                dismiss,
                &palette,
                viewport,
                window,
                cx,
            ));
        }
        if let Some(open) = &self.prompt {
            layer = layer.child(render_overlay(
                Slot::Prompt,
                open,
                true,
                &palette,
                viewport,
                window,
                cx,
            ));
        }
        if let Some(open) = &self.popover {
            layer = layer.child(render_popover(open, &palette, viewport, cx));
        }
        layer.child(render_toasts(&self.toasts, &palette, cx))
    }
}

/// The popover of the window: its panel under the anchor, with no backdrop, so
/// the page stays as it is. A click outside it closes it, except a click on the
/// control it hangs from, which opens and closes it by itself.
fn render_popover(
    open: &PopoverOpen,
    palette: &Palette,
    viewport: Size<Pixels>,
    cx: &mut Context<Overlays>,
) -> AnyElement {
    let anchor = open.popover.anchor;
    let key = "popover";
    let overlays = cx.entity();
    let close: Close = Rc::new(move |window, cx| {
        overlays.update(cx, |this, cx| this.close_popover(window, cx));
    });

    let body = div()
        .id((key, 1usize))
        .min_h_0()
        .flex_1()
        .overflow_y_scrollbar()
        .when_some(open.popover.body.clone(), |body, view| body.child(view));
    let card = div()
        .id(key)
        .track_focus(&open.panel)
        .tab_group()
        .occlude()
        .flex()
        .flex_col()
        .min_h_0()
        .w(open.popover.width)
        .max_h(viewport.height - px(56.))
        .p(px(4.))
        .rounded(theme::RADIUS_LG)
        .bg(palette.bg_elev)
        .shadow(palette.shadow())
        .text_color(palette.text)
        .text_size(theme::TEXT_UI)
        .overflow_hidden()
        .on_key_down({
            let close = close.clone();
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    close(window, cx);
                }
            }
        })
        .on_mouse_down_out(
            move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                if anchor.contains(&event.position) {
                    return;
                }
                close(window, cx);
            },
        )
        .child(body);
    let card = card.focus_trap(key, &open.panel);
    deferred(
        anchored()
            .position(point(
                anchor.origin.x,
                anchor.origin.y + anchor.size.height + px(4.),
            ))
            .snap_to_window_with_margin(px(8.))
            .child(card),
    )
    .into_any_element()
}

/// The backdrop, the card of a modal and its header, body and close button.
fn render_overlay(
    slot: Slot,
    open: &Open,
    dismiss_outside: bool,
    palette: &Palette,
    viewport: Size<Pixels>,
    window: &mut Window,
    cx: &mut Context<Overlays>,
) -> AnyElement {
    let modal = &open.modal;
    let width = modal.size.width(viewport);
    let height = modal.size.height(viewport);
    let key = match slot {
        Slot::Dialog => "dialog",
        Slot::Prompt => "prompt",
    };
    let overlays = cx.entity();
    let close: Close = Rc::new(move |window, cx| {
        overlays.update(cx, |this, cx| this.close(slot, window, cx));
    });

    let mut card = div()
        .id(key)
        .track_focus(&open.panel)
        .tab_group()
        .occlude()
        .flex()
        .flex_col()
        .min_h_0()
        .w(width)
        .max_h(viewport.height - px(48.))
        .bg(palette.bg_modal)
        .rounded(theme::RADIUS_XL)
        .shadow(palette.shadow_modal())
        .overflow_hidden()
        .on_key_down({
            let close = close.clone();
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    close(window, cx);
                }
            }
        })
        .when(dismiss_outside, |card| {
            let close = close.clone();
            card.on_mouse_down_out(
                move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                    close(window, cx);
                },
            )
        });
    if let Some(height) = height {
        card = card.h(height);
    }

    let body = div()
        .id((key, 1usize))
        .flex()
        .flex_col()
        .min_h_0()
        .flex_1()
        .when_some(modal.body.clone(), |body, view| body.child(view));
    // A dialog's body scrolls; a bare one lays out its own panes.
    let body: AnyElement = if modal.bare {
        body.overflow_hidden().into_any_element()
    } else {
        body.gap(px(12.))
            .px(px(20.))
            .pt(px(8.))
            .pb(px(20.))
            .overflow_y_scrollbar()
            .into_any_element()
    };

    if !modal.bare {
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .pl(px(20.))
            .pr(px(12.))
            .pt(px(14.))
            .pb(px(6.))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(modal.title.clone()),
            );
        if modal.closable {
            header = header.child(close_button(key, palette, close.clone(), false, window, cx));
        }
        card = card.child(header);
    }
    card = card.child(body);

    let card = card.when(modal.bare && modal.closable, |card| {
        card.child(
            div()
                .absolute()
                .top(px(12.))
                .right(px(12.))
                .child(close_button(key, palette, close.clone(), true, window, cx)),
        )
    });

    let mut backdrop = div()
        .id((key, 0usize))
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .justify_center()
        .bg(palette.bg_overlay);
    backdrop = if modal.top {
        backdrop.items_start().pt(viewport.height * 0.12)
    } else {
        backdrop.items_center()
    };
    backdrop
        .child(card.focus_trap(key, &open.panel))
        .into_any_element()
}

/// Closes an overlay: its slot is emptied and the focus goes back.
type Close = Rc<dyn Fn(&mut Window, &mut App)>;

/// The X of a modal, 28 px, in the top right corner of its header. It takes
/// the focus like a button: Enter and Space close the modal.
fn close_button(
    key: &'static str,
    palette: &Palette,
    close: Close,
    floating: bool,
    window: &mut Window,
    cx: &mut Context<Overlays>,
) -> impl IntoElement {
    let focus = focus_handle_for(ElementId::from((key, 2usize)), window, cx).tab_stop(true);
    let hover = palette.bg_hover;
    let pressed = palette.bg_active;
    let edge = focus_border(palette);
    let key_close = close.clone();
    div()
        .id((key, 2usize))
        .relative()
        .track_focus(&focus)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .when(floating, |b| b.bg(palette.bg_elev))
        .rounded(theme::RADIUS)
        .border_1()
        .border_color(hsla(0., 0., 0., 0.))
        .cursor_pointer()
        .tab_stop(true)
        .focus(move |style| style.border_color(edge))
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut App| close(window, cx))
        .on_key_down(
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    key_close(window, cx);
                }
            },
        )
        .child(icon(IconName::X, px(16.), palette.text_muted))
        .when_some(
            focus
                .is_focused(window)
                .then(|| super::focus_halo(theme::RADIUS, palette)),
            |b, halo| b.child(halo),
        )
}

/// The toasts, bottom center, the newest last.
fn render_toasts(
    toasts: &[Toast],
    palette: &Palette,
    cx: &mut Context<Overlays>,
) -> impl IntoElement {
    div()
        .absolute()
        .bottom(px(16.))
        .left_0()
        .right_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .px(px(16.))
        .children(toasts.iter().map(|toast| {
            let id = toast.id;
            let dismiss = cx.listener(move |this: &mut Overlays, _: &ClickEvent, _, cx| {
                this.dismiss_toast(id, cx);
            });
            let dot = match toast.kind {
                ToastKind::Ok => palette.ok,
                ToastKind::Error => palette.danger,
                ToastKind::Info => palette.text_faint,
            };
            let hover = palette.bg_hover;
            div()
                .id(("toast", toast.id as usize))
                .flex()
                .items_center()
                .gap(px(8.))
                .max_w(px(560.))
                .pl(px(12.))
                .pr(px(6.))
                .py(px(8.))
                .rounded(theme::RADIUS)
                .bg(palette.bg_toast)
                .text_color(palette.text_toast)
                .text_size(theme::TEXT_UI)
                .shadow(palette.shadow())
                .child(div().flex_none().size(px(7.)).rounded_full().bg(dot))
                .child(div().min_w_0().child(toast.message.clone()))
                .children(toast.action.as_ref().map(|action| {
                    let label = action.label.clone();
                    let press = action.clone();
                    let hover = palette.bg_hover;
                    div()
                        .id(("toast-action", toast.id as usize))
                        .flex_none()
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(theme::RADIUS_SM)
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(
                            move |this: &mut Overlays, _: &ClickEvent, window, cx| {
                                this.dismiss_toast(id, cx);
                                // After this handler: the press may open toasts of its own.
                                let press = press.clone();
                                cx.defer_in(window, move |_, window, cx| press.press(window, cx));
                            },
                        ))
                        .child(label)
                }))
                .child(
                    div()
                        .id(("toast-dismiss", toast.id as usize))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded(theme::RADIUS_SM)
                        .opacity(0.7)
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover).opacity(1.))
                        .on_click(dismiss)
                        .child(icon(IconName::X, px(14.), palette.text_toast)),
                )
        }))
}
