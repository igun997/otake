//! Popup menus: the context menu at the pointer and the menu under a control.
//! From `web/src/lib/ui/MenuHost.svelte` and `stores/menu.svelte.ts`: 220 px
//! at least, rows of 28 px, separators, danger, disabled and checked rows,
//! arrow keys, Home and End, Enter and Space, and Escape or Tab to close.
//!
//! A [`Menu`] wraps its trigger. The panel is drawn over the window where the
//! trigger (or the pointer) is, and closes on a click outside it.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::StyledExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    anchored, canvas, deferred, div, px, App, Bounds, ClickEvent, Context, Div, ElementId, Entity,
    FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    SharedString, StyleRefinement, Window,
};

use super::button::focus_border;
use super::icon;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};

type Run = Rc<dyn Fn(&mut Window, &mut App)>;
type Rows = Rc<dyn Fn(&mut Window, &mut App) -> Vec<MenuEntry>>;
/// Builds the trigger in a frame; it is told whether the menu is open.
type TriggerBuild = Box<dyn FnOnce(bool, &mut Window, &mut App) -> gpui_kit::AnyElement>;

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
    /// The focus to give back when the menu closes: what had it when the menu opened.
    returned: Option<FocusHandle>,
}

impl MenuState {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            open_at: None,
            highlight: None,
            panel: cx.focus_handle(),
            trigger: cx.focus_handle(),
            bounds: Rc::new(Cell::new(Bounds::default())),
            returned: None,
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
    trigger: Option<TriggerBuild>,
    rows: Rows,
    opens: Opens,
    disabled: bool,
    ring: bool,
    /// A list owns the keys of this menu: see `pointer_only`.
    pointer_only: bool,
    open_requested: bool,
    style: StyleRefinement,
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
            pointer_only: false,
            open_requested: false,
            style: StyleRefinement::default(),
        }
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        let trigger = trigger.into_any_element();
        self.trigger = Some(Box::new(move |_, _, _| trigger));
        self
    }

    /// A trigger built each frame. `open` says whether the menu is open: a trigger with a
    /// tooltip drops it while open, since the tooltip would cover the first row.
    pub fn trigger_with(
        mut self,
        build: impl FnOnce(bool, &mut Window, &mut App) -> gpui_kit::AnyElement + 'static,
    ) -> Self {
        self.trigger = Some(Box::new(build));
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

    /// Draws the focus border around the menu while it has the focus. For
    /// triggers that look like a control (a select), not for rows.
    pub fn ring(mut self) -> Self {
        self.ring = true;
        self
    }

    /// A context menu whose keys belong to the list it is in: the trigger is no tab stop
    /// and takes no focus, and the menu opens from a right click or with `open_requested`.
    pub fn pointer_only(mut self) -> Self {
        self.pointer_only = true;
        self
    }

    /// Opens the menu under its trigger in the frame where `open` is true and the menu is
    /// closed. A list asks for a row's menu this way when its key opens the menu.
    pub fn open_requested(mut self, open: bool) -> Self {
        self.open_requested = open;
        self
    }
}

/// The menu's wrapper takes the style: a select is a styled menu whose
/// trigger is its content.
impl Styled for Menu {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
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

fn show(
    state: &Entity<MenuState>,
    at: Point<Pixels>,
    rows: &[MenuEntry],
    window: &mut Window,
    cx: &mut App,
) {
    let highlight = step(rows, None, true);
    let panel = state.read(cx).panel.clone();
    let trigger = state.read(cx).trigger.clone();
    let returned = window.focused(cx).unwrap_or(trigger);
    state.update(cx, |state, cx| {
        state.open_at = Some(at);
        state.highlight = highlight;
        state.returned = Some(returned);
        cx.notify();
    });
    window.focus(&panel, cx);
}

/// Closes the menu and gives the focus back to what had it when it opened.
fn hide(state: &Entity<MenuState>, window: &mut Window, cx: &mut App) {
    let returned = state.update(cx, |state, cx| {
        state.open_at = None;
        state.highlight = None;
        cx.notify();
        state.returned.take()
    });
    if let Some(returned) = returned {
        window.focus(&returned, cx);
    }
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

/// The keys of an open menu, from its panel or its trigger: the arrows, Home and End move the
/// highlight, Enter and Space choose it, Escape and Tab close it.
fn open_key(
    state: &Entity<MenuState>,
    rows_fn: &Rows,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let key = event.keystroke.key.as_str();
    let current = state.read(cx).highlight;
    let rows = rows_fn(window, cx);
    let next = match key {
        "down" => step(&rows, current, true),
        "up" => step(&rows, current, false),
        "home" => step(&rows, None, true),
        "end" => step(&rows, None, false),
        "enter" | "space" => {
            if let Some(MenuEntry::Item(item)) = current.and_then(|i| rows.get(i)) {
                let item = item.clone();
                cx.stop_propagation();
                choose(state, &item, window, cx);
            }
            return;
        }
        "escape" | "tab" => {
            cx.stop_propagation();
            hide(state, window, cx);
            return;
        }
        _ => return,
    };
    cx.stop_propagation();
    move_highlight(state, next, cx);
}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = cx.palette().clone();
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| MenuState::new(cx));
        let disabled = self.disabled;
        let opens = self.opens;
        let rows_fn = self.rows;
        let pointer_only = self.pointer_only;
        if self.open_requested && state.read(cx).open_at.is_none() {
            // Opened by a key: under the trigger, as a click would open it.
            let b = state.read(cx).bounds.get();
            let at = Point::new(b.origin.x, b.origin.y + b.size.height + px(4.));
            let rows = rows_fn(window, cx);
            show(&state, at, &rows, window, cx);
        }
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
        let focus_edge = self.ring.then(|| focus_border(&palette));

        let trigger = trigger
            .tab_stop(!disabled && !pointer_only && (self.ring || opens == Opens::AtPointer));
        let mut wrapper = div()
            .id(self.id)
            .relative()
            .when(!pointer_only, |wrapper| wrapper.track_focus(&trigger))
            .when_some(focus_edge, |wrapper, edge| {
                wrapper.focus_visible(move |style| style.border_color(edge))
            })
            .refine_style(&self.style)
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
            // A trigger that is a control (a button) takes the Tab key itself; only a
            // select or a context trigger, which draws no focus of its own, is a stop.
            // The stop is set on the handle, since `track_focus` takes it as it is.
            let mouse_state = state.clone();
            let mouse_rows = rows_fn.clone();
            let mouse_bounds = bounds.clone();
            wrapper = wrapper.on_mouse_down(
                match opens {
                    Opens::Below => MouseButton::Left,
                    Opens::AtPointer => MouseButton::Right,
                },
                move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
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
                    if opens == Opens::AtPointer {
                        // The menu of a row is the one that answers; the list's own menu does not open too.
                        cx.stop_propagation();
                    }
                },
            );

            let key_state = state.clone();
            let key_rows = rows_fn.clone();
            let key_bounds = bounds.clone();
            if !pointer_only {
                wrapper = wrapper.on_key_down(
                    move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                        // A mouse click leaves the focus on the trigger, not on the panel: an open
                        // menu takes its keys here as well.
                        if key_state.read(cx).open_at.is_some() {
                            open_key(&key_state, &key_rows, event, window, cx);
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
                    },
                );
            }
        }

        let open = open_at.is_some();
        let trigger_el = match self.trigger {
            Some(build) => build(open, window, cx),
            None => div().into_any_element(),
        };
        wrapper = wrapper.child(trigger_el);
        // A select draws its focus as a ring around itself; a button trigger has its own.
        if self.ring && super::focus_visible(&trigger, window) {
            wrapper = wrapper.child(super::focus_halo(theme::RADIUS, &palette));
        }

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
            .tab_group()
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
            .on_any_mouse_down(|_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
                cx.stop_propagation()
            });

        let key_state = state.clone();
        let key_rows = rows_fn.clone();
        list = list.on_key_down(
            move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                open_key(&key_state, &key_rows, event, window, cx);
            },
        );

        let out_state = state.clone();
        let out_bounds = bounds.clone();
        list = list.on_mouse_down_out(
            move |event: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                // The trigger handles its own clicks: it opens and closes the menu.
                if out_bounds.get().contains(&event.position) {
                    return;
                }
                hide(&out_state, window, cx);
            },
        );

        for (index, entry) in rows.into_iter().enumerate() {
            list = match entry {
                MenuEntry::Separator => list.child(div().h(px(1.)).my(px(4.)).bg(palette.border)),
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

        wrapper = wrapper.child(deferred(
            anchored()
                .position(at)
                .snap_to_window_with_margin(px(8.))
                .child(list),
        ));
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
    let text = if danger_text {
        palette.danger
    } else {
        palette.text
    };
    let glyph = if danger_text {
        palette.danger
    } else {
        palette.icon
    };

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
            .on_mouse_move(move |_: &MouseMoveEvent, _: &mut Window, cx: &mut App| {
                if hover_state.read(cx).highlight != Some(index) {
                    move_highlight(&hover_state, Some(index), cx);
                }
            })
            .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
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
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .child(item.label.clone()),
    );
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

#[cfg(test)]
mod tests {
    use super::{step, MenuEntry, MenuItem};

    fn row(label: &str, disabled: bool) -> MenuEntry {
        MenuEntry::Item(MenuItem::new(label.to_owned(), |_, _| {}).disabled(disabled))
    }

    #[test]
    fn keys_skip_separators_and_disabled_rows_and_wrap() {
        let rows = [
            row("a", false),
            MenuEntry::Separator,
            row("b", true),
            row("c", false),
        ];
        assert_eq!(step(&rows, None, true), Some(0));
        assert_eq!(step(&rows, Some(0), true), Some(3));
        assert_eq!(step(&rows, Some(3), true), Some(0));
        assert_eq!(step(&rows, Some(0), false), Some(3));
        assert_eq!(step(&rows, None, false), Some(3));
    }

    #[test]
    fn a_menu_without_a_choosable_row_has_no_step() {
        let rows = [MenuEntry::Separator, row("off", true)];
        assert_eq!(step(&rows, None, true), None);
        assert_eq!(step(&[], None, false), None);
    }
}
