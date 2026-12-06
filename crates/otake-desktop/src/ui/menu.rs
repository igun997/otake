//! Popup menus: the context menu at the pointer and the menu under a control.
//! From `web/src/lib/ui/MenuHost.svelte` and `stores/menu.svelte.ts`: 220 px
//! at least, rows of 28 px, separators, danger, disabled and checked rows,
//! arrow keys, Home and End, Enter and Space, and Escape or Tab to close.
//!
//! A [`Menu`] wraps its trigger. The panel is drawn over the window where the
//! trigger (or the pointer) is, and closes on a click outside it.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    anchored, canvas, deferred, div, px, App, Bounds, Context, Div, ElementId, Entity,
    FocusHandle, MouseButton, Point, Pixels, SharedString, Window,
};

use super::button::focus_ring;
use super::icon;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};

type Run = Rc<dyn Fn(&mut Window, &mut App)>;
type Rows = Rc<dyn Fn(&mut Window, &mut App) -> Vec<MenuEntry>>;

/// A row of a menu: what it says, what it does when chosen, and how it looks.
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    icon: Option<IconName>,
    shortcut: Option<SharedString>,
    danger: bool,
    disabled: bool,
    checked: bool,
    run: Run,
}

impl MenuItem {
    /// A row that runs `run` when it is chosen. The menu closes first, and
    /// the focus goes back to the trigger before `run` starts.
    pub fn new(
        label: impl Into<SharedString>,
        run: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon: None,
            shortcut: None,
            danger: false,
            disabled: false,
            checked: false,
            run: Rc::new(run),
        }
    }

    /// A 16 px icon before the label. Once one row has an icon, every row
    /// keeps the space for one.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The keys that run the row, shown after its label.
    pub fn shortcut(mut self, text: impl Into<SharedString>) -> Self {
        self.shortcut = Some(text.into());
        self
    }

    /// A row that removes or ends something: its text turns danger colored
    /// while it is highlighted.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// A row that cannot be chosen: it is dimmed and skipped by the keys.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// A row that shows the current choice of a select, with a tick after it.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

/// One entry of a menu: a row, or a hairline between groups of rows.
#[derive(Clone)]
pub enum MenuEntry {
    Item(MenuItem),
    Separator,
}

impl From<MenuItem> for MenuEntry {
    fn from(item: MenuItem) -> Self {
        MenuEntry::Item(item)
    }
}

/// Where a menu opens when it is asked to open with the mouse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Opens {
    /// Under the trigger, on a click. Used by dropdowns and "More" buttons.
    #[default]
    Below,
    /// At the pointer, on a right click. Used by context menus, so a left
    /// click on the row still selects it.
    AtPointer,
}

/// The open state of one menu: where its panel is, which row is highlighted
/// and where the focus goes back to when it closes. It lives in the window's
/// keyed state under the menu's id.
pub(crate) struct MenuState {
    open_at: Option<Point<Pixels>>,
    highlight: Option<usize>,
    panel: FocusHandle,
    trigger: FocusHandle,
    /// The trigger's bounds as the last frame drew it: a dropdown opens under them.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl MenuState {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            open_at: None,
            highlight: None,
            panel: cx.focus_handle(),
            trigger: cx.focus_handle(),
            bounds: Rc::new(Cell::new(Bounds::default())),
        }
    }
}

/// A menu of rows that opens from a trigger. The rows are made each time the
/// menu opens, so they follow the state of the app. The trigger should be a
/// frame or a plain element: clicking the menu, not the trigger, is what
/// opens it.
#[derive(IntoElement)]
pub struct Menu {
    id: ElementId,
    trigger: Option<gpui_kit::AnyElement>,
    rows: Rows,
    opens: Opens,
    disabled: bool,
    ring: bool,
}

impl Menu {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            trigger: None,
            rows: Rc::new(|_, _| Vec::new()),
            opens: Opens::Below,
            disabled: false,
            ring: false,
        }
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(trigger.into_any_element());
        self
    }

    /// The rows of the menu. The function runs each time the menu opens and
    /// when a key moves through it.
    pub fn items(
        mut self,
        rows: impl Fn(&mut Window, &mut App) -> Vec<MenuEntry> + 'static,
    ) -> Self {
        self.rows = Rc::new(rows);
        self
    }

    pub fn opens(mut self, opens: Opens) -> Self {
        self.opens = opens;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws the focus ring around the trigger while the menu has the focus.
    /// For triggers that look like a control (a select), not for rows.
    pub fn ring(mut self) -> Self {
        self.ring = true;
        self
    }
}

/// The index of the row that follows `from` in `forward` direction, skipping
/// separators and disabled rows, and wrapping. `None` when no row can be chosen.
pub(crate) fn step(entries: &[MenuEntry], from: Option<usize>, forward: bool) -> Option<usize> {
    let count = entries.len();
    let mut at = from;
    for _ in 0..count {
        let next = match (at, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(i), true) => (i + 1) % count,
            (Some(i), false) => (i + count - 1) % count,
        };
        if matches!(&entries[next], MenuEntry::Item(item) if !item.disabled) {
            return Some(next);
        }
        at = Some(next);
    }
    None
}

fn show(state: &Entity<MenuState>, at: Point<Pixels>, rows: &[MenuEntry], window: &mut Window, cx: &mut App) {
    let highlight = step(rows, None, true);
    let panel = state.read(cx).panel.clone();
    state.update(cx, |state, cx| {
        state.open_at = Some(at);
        state.highlight = highlight;
        cx.notify();
    });
    window.focus(&panel, cx);
}

/// Closes the menu and gives the focus back to its trigger.
fn hide(state: &Entity<MenuState>, window: &mut Window, cx: &mut App) {
    let trigger = state.read(cx).trigger.clone();
    state.update(cx, |state, cx| {
        state.open_at = None;
        state.highlight = None;
        cx.notify();
    });
    window.focus(&trigger, cx);
}

/// Closes the menu, then runs the row, so that a row which moves the focus
/// (a rename) is not undone by the menu giving it back.
fn choose(state: &Entity<MenuState>, item: &MenuItem, window: &mut Window, cx: &mut App) {
    if item.disabled {
        return;
    }
    hide(state, window, cx);
    (item.run)(window, cx);
}

fn move_highlight(state: &Entity<MenuState>, to: Option<usize>, cx: &mut App) {
    state.update(cx, |state, cx| {
        if state.highlight != to {
            state.highlight = to;
            cx.notify();
        }
    });
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = cx.palette().clone();
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| MenuState::new(cx));
        let (open_at, highlight, panel, trigger, bounds) = {
            let state = state.read(cx);
            (
                state.open_at,
                state.highlight,
                state.panel.clone(),
                state.trigger.clone(),
                state.bounds.clone(),
            )
        };
        let disabled = self.disabled;
        let opens = self.opens;
        let rows_fn = self.rows;
        let ring = self.ring.then(|| focus_ring(&palette));

        let mut wrapper = div()
            .id(self.id)
            .relative()
            .track_focus(&trigger)
            .when_some(ring, |wrapper, ring| {
                wrapper.focus(move |style| style.shadow(ring.clone()))
            })
            .child(
                canvas(
                    {
                        let bounds = bounds.clone();
                        move |measured, _, _| bounds.set(measured)
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );

        if !disabled {
            wrapper = wrapper.tab_stop(true);
            let mouse_state = state.clone();
            let mouse_rows = rows_fn.clone();
            let mouse_bounds = bounds.clone();
            wrapper = wrapper.on_mouse_down(
                match opens {
                    Opens::Below => MouseButton::Left,
                    Opens::AtPointer => MouseButton::Right,
                },
                move |event, window, cx| {
                    if mouse_state.read(cx).open_at.is_some() {
                        hide(&mouse_state, window, cx);
                        return;
                    }
                    let at = match opens {
                        Opens::Below => {
                            let b = mouse_bounds.get();
                            Point::new(b.origin.x, b.origin.y + b.size.height + px(4.))
                        }
                        Opens::AtPointer => event.position,
                    };
                    let rows = mouse_rows(window, cx);
                    show(&mouse_state, at, &rows, window, cx);
                },
            );

            let key_state = state.clone();
            let key_rows = rows_fn.clone();
            let key_bounds = bounds.clone();
            wrapper = wrapper.on_key_down(move |event, window, cx| {
                if key_state.read(cx).open_at.is_some() {
                    return;
                }
                let key = event.keystroke.key.as_str();
                let opens_here = matches!(key, "enter" | "space" | "down" | "up")
                    || (key == "f10" && event.keystroke.modifiers.shift)
                    || key == "menu";
                if !opens_here {
                    return;
                }
                cx.stop_propagation();
                let b = key_bounds.get();
                let at = Point::new(b.origin.x, b.origin.y + b.size.height + px(4.));
                let rows = key_rows(window, cx);
                show(&key_state, at, &rows, window, cx);
            });
        }

        let trigger_el = self.trigger.unwrap_or_else(|| div().into_any_element());
        wrapper = wrapper.child(trigger_el);

        let Some(at) = open_at else {
            return wrapper;
        };
        let rows = rows_fn(window, cx);
        let has_icons = rows
            .iter()
            .any(|entry| matches!(entry, MenuEntry::Item(item) if item.icon.is_some()));

        let mut list = div()
            .id(("menu-panel", state.entity_id().as_u64()))
            .track_focus(&panel)
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(220.))
            .p(px(4.))
            .rounded(theme::RADIUS_LG)
            .bg(palette.bg_elev)
            .shadow(palette.shadow())
            .text_color(palette.text)
            .text_size(theme::TEXT_UI)
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation());

        let key_state = state.clone();
        let key_rows = rows_fn.clone();
        list = list.on_key_down(move |event, window, cx| {
            let key = event.keystroke.key.as_str();
            let current = key_state.read(cx).highlight;
            let rows = key_rows(window, cx);
            let next = match key {
                "down" => step(&rows, current, true),
                "up" => step(&rows, current, false),
                "home" => step(&rows, None, true),
                "end" => step(&rows, None, false),
                "enter" | "space" => {
                    if let Some(MenuEntry::Item(item)) = current.and_then(|i| rows.get(i)) {
                        let item = item.clone();
                        cx.stop_propagation();
                        choose(&key_state, &item, window, cx);
                    }
                    return;
                }
                "escape" | "tab" => {
                    cx.stop_propagation();
                    hide(&key_state, window, cx);
                    return;
                }
                _ => return,
            };
            cx.stop_propagation();
            move_highlight(&key_state, next, cx);
        });

        let out_state = state.clone();
        let out_bounds = bounds.clone();
        list = list.on_mouse_down_out(move |event, window, cx| {
            // The trigger handles its own clicks: it opens and closes the menu.
            if out_bounds.get().contains(&event.position) {
                return;
            }
            hide(&out_state, window, cx);
        });

        for (index, entry) in rows.into_iter().enumerate() {
            list = match entry {
                MenuEntry::Separator => list.child(
                    div()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(palette.border),
                ),
                MenuEntry::Item(item) => list.child(menu_row(
                    index,
                    item,
                    highlight == Some(index),
                    has_icons,
                    &state,
                    &palette,
                )),
            };
        }

        wrapper = wrapper.child(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(list),
            ),
        );
        wrapper
    }
}

/// One row of an open menu: 28 px, the highlighted one on the hover background.
fn menu_row(
    index: usize,
    item: MenuItem,
    highlighted: bool,
    has_icons: bool,
    state: &Entity<MenuState>,
    palette: &crate::theme::Palette,
) -> impl IntoElement {
    let disabled = item.disabled;
    let danger_text = highlighted && item.danger;
    let text = if danger_text { palette.danger } else { palette.text };
    let glyph = if danger_text { palette.danger } else { palette.icon };

    let mut row: gpui_kit::Stateful<Div> = div()
        .id(("menu-row", index))
        .flex()
        .items_center()
        .gap(px(8.))
        .h(theme::MENU_ROW_H)
        .px(px(8.))
        .rounded(theme::RADIUS)
        .text_color(text)
        .whitespace_nowrap()
        .when(highlighted && !disabled, |row| row.bg(palette.bg_hover));
    if disabled {
        row = row.opacity(0.45);
    } else {
        let hover_state = state.clone();
        let click_state = state.clone();
        let run = item.clone();
        row = row
            .cursor_pointer()
            .on_mouse_move(move |_, _, cx| {
                if hover_state.read(cx).highlight != Some(index) {
                    move_highlight(&hover_state, Some(index), cx);
                }
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                choose(&click_state, &run, window, cx);
            });
    }
    if has_icons {
        let leading = match item.icon {
            Some(name) => icon(name, px(16.), glyph),
            None => icon(IconName::Check, px(16.), glyph).invisible(),
        };
        row = row.child(leading);
    }
    row = row.child(div().flex_1().min_w_0().truncate().child(item.label.clone()));
    if let Some(shortcut) = item.shortcut {
        row = row.child(
            div()
                .flex_none()
                .text_size(theme::TEXT_SMALL)
                .text_color(palette.text_muted)
                .child(shortcut),
        );
    }
    if item.checked {
        row = row.child(icon(IconName::Check, px(14.), text));
    }
    row
}
