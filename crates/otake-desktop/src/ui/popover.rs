//! Popovers: a panel anchored under a control, without a backdrop, as the web
//! UI's `popover="auto"` panels are (`WorkspaceSwitcher.svelte`). Unlike a
//! modal it dims nothing and does not block the page: a click outside it
//! closes it, except a click on the control it is anchored to, which is left
//! to that control. Escape closes it, the focus stays inside it while it is
//! open and goes back to where it was when it closes.
//!
//! The control says where it is by [`track_anchor`]: a child that records its
//! bounds on every frame. The opener reads them with [`anchor_bounds`].

use std::collections::HashMap;

use gpui_kit::prelude::*;
use gpui_kit::{canvas, AnyView, App, Bounds, FocusHandle, Global, Pixels, Window};

use super::overlay;

/// What a popover shows: a view, placed under `anchor` and `width` wide.
pub struct Popover {
    pub(crate) anchor: Bounds<Pixels>,
    pub(crate) width: Pixels,
    pub(crate) body: Option<AnyView>,
    pub(crate) focus: Option<FocusHandle>,
}

impl Popover {
    /// A popover under `anchor`, `width` pixels wide, with no body yet.
    pub fn new(anchor: Bounds<Pixels>, width: Pixels) -> Self {
        Self {
            anchor,
            width,
            body: None,
            focus: None,
        }
    }

    pub fn body(mut self, view: impl Into<AnyView>) -> Self {
        self.body = Some(view.into());
        self
    }

    /// The handle that gets the focus when the popover opens. Otherwise the
    /// popover itself takes it.
    pub fn focus(mut self, handle: FocusHandle) -> Self {
        self.focus = Some(handle);
        self
    }
}

/// The last drawn bounds of each tracked control, by name.
#[derive(Default)]
struct Anchors(HashMap<&'static str, Bounds<Pixels>>);

impl Global for Anchors {}

/// A child that records where its parent is drawn, for a popover that opens
/// under the parent. Give it to the parent as a child: it takes no room.
pub fn track_anchor(name: &'static str) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            cx.default_global::<Anchors>().0.insert(name, bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// Where the control tracked as `name` was drawn at the last frame, or `None`
/// when it has not been drawn yet.
pub fn anchor_bounds(name: &'static str, cx: &App) -> Option<Bounds<Pixels>> {
    cx.try_global::<Anchors>()?.0.get(name).copied()
}

/// Shows `popover` in the window, replacing the one that is open.
pub fn open_popover(window: &mut Window, cx: &mut App, popover: Popover) {
    let layer = overlay::layer(window, cx);
    layer.update(cx, |overlays, cx| {
        overlays.open_popover(popover, window, cx)
    });
}

/// Closes the popover of the window, if one is open. The focus goes back to
/// where it was when the popover opened.
pub fn close_popover(window: &mut Window, cx: &mut App) {
    let layer = overlay::layer(window, cx);
    layer.update(cx, |overlays, cx| overlays.close_popover(window, cx));
}

/// Whether a popover is open in the window.
pub fn popover_open(window: &Window, cx: &App) -> bool {
    overlay::layer(window, cx).read(cx).popover_open()
}
