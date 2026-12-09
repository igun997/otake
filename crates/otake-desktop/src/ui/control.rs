//! Choices: the switch, the checkbox and the segmented control. From `.switch`,
//! `.segmented` in `web/src/styles/forms.css` and the checkboxes of the
//! settings. Each one takes focus, toggles with Space or Enter, and draws the
//! focus ring of the web UI.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{div, px, App, ElementId, FocusHandle, SharedString, Stateful, Window};

use super::button::focus_border;
use super::{focus_handle_for, icon};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};

type Change<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// An on/off switch: a 30 by 18 pill, blue when on.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    disabled: bool,
    on_change: Option<Change<bool>>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            disabled: false,
            on_change: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs with the new state when the switch is toggled.
    pub fn on_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.palette().clone();
        let (checked, disabled) = (self.checked, self.disabled);
        let focus = focus_handle_for(self.id.clone(), window, cx).tab_stop(!disabled);
        let halo = (super::focus_visible(&focus, window) && !disabled)
            .then(|| super::focus_halo(px(20.), &p));
        let track = if checked { p.accent } else { p.switch_off };
        let edge = focus_border(&p);
        let thumb_left = if checked { px(14.) } else { px(2.) };

        let mut track_el = div()
            .id(self.id)
            .track_focus(&focus)
            .relative()
            .flex_none()
            .w(px(30.))
            .h(px(18.))
            .rounded_full()
            .border_1()
            .border_color(track)
            .bg(track)
            .focus(move |style| style.border_color(edge))
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .left(thumb_left)
                    .size(px(14.))
                    .rounded_full()
                    .bg(p.accent_contrast),
            );
        if let Some(halo) = halo {
            track_el = track_el.child(halo);
        }
        if disabled {
            track_el = track_el.opacity(0.5);
        } else {
            track_el = track_el.cursor_pointer().tab_stop(true);
            if let Some(handler) = self.on_change {
                let key_handler = handler.clone();
                track_el = track_el
                    .on_click(move |_, window, cx| handler(!checked, window, cx))
                    .on_key_down(move |event, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            key_handler(!checked, window, cx);
                        }
                    });
            }
        }
        track_el
    }
}

/// A checkbox of 16 px: accent with a white tick when checked, with an
/// optional label to its right. `name` must be unique in its window.
#[derive(IntoElement)]
pub struct Checkbox {
    name: SharedString,
    checked: bool,
    disabled: bool,
    label: Option<SharedString>,
    on_change: Option<Change<bool>>,
}

impl Checkbox {
    pub fn new(name: impl Into<SharedString>, checked: bool) -> Self {
        Self {
            name: name.into(),
            checked,
            disabled: false,
            label: None,
            on_change: None,
        }
    }

    pub fn label(mut self, text: impl Into<SharedString>) -> Self {
        self.label = Some(text.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.palette().clone();
        let name = self.name;
        let focus =
            focus_handle_for(ElementId::from(name.clone()), window, cx).tab_stop(!self.disabled);
        let (checked, disabled) = (self.checked, self.disabled);
        let edge = focus_border(&p);
        let halo = (super::focus_visible(&focus, window) && !disabled)
            .then(|| super::focus_halo(px(5.), &p));
        let box_el = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(if checked { p.accent } else { p.border_strong })
            .bg(if checked { p.accent } else { p.bg })
            .when(checked, |b| {
                b.child(icon(IconName::Check, px(12.), p.accent_contrast))
            });

        // The box takes the focus and the keys; the whole row is the click target.
        let mut row = div()
            .id(ElementId::from(name.clone()))
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .text_size(theme::TEXT_UI)
            .child(
                box_el
                    .id((name.clone(), 0usize))
                    .track_focus(&focus)
                    .relative()
                    .when_some(halo, |b, h| b.child(h))
                    .focus(move |style| style.border_color(edge)),
            );
        if let Some(label) = self.label {
            row = row.child(label);
        }
        if disabled {
            row = row.opacity(0.5);
        } else {
            row = row.cursor_pointer().tab_stop(true);
            if let Some(handler) = self.on_change {
                let key_handler = handler.clone();
                row = row
                    .on_click(move |_, window, cx| handler(!checked, window, cx))
                    .on_key_down(move |event, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            key_handler(!checked, window, cx);
                        }
                    });
            }
        }
        row
    }
}

/// One choice of two to four, the selected one on the active background.
/// Arrow keys move the choice along, as the radio buttons of the web UI do.
#[derive(IntoElement)]
pub struct Segmented {
    name: SharedString,
    options: Vec<SharedString>,
    selected: usize,
    disabled: bool,
    on_change: Option<Change<usize>>,
}

impl Segmented {
    /// `name` names the control and must be unique in its window: it is the
    /// id of the control and of each of its choices.
    pub fn new(name: impl Into<SharedString>, options: Vec<SharedString>, selected: usize) -> Self {
        Self {
            name: name.into(),
            options,
            selected,
            disabled: false,
            on_change: None,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs with the index of the choice the user picked.
    pub fn on_change(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.palette().clone();
        let name = self.name;
        let focus: FocusHandle =
            focus_handle_for(ElementId::from(name.clone()), window, cx).tab_stop(!self.disabled);
        let edge = focus_border(&p);
        let halo = (super::focus_visible(&focus, window) && !self.disabled)
            .then(|| super::focus_halo(theme::RADIUS, &p));
        let count = self.options.len();
        let selected = self.selected;
        let disabled = self.disabled;
        let change = self.on_change;

        let mut group = div()
            .id(ElementId::from(name.clone()))
            .track_focus(&focus)
            .relative()
            .flex()
            .flex_wrap()
            .gap(px(2.))
            .p(px(2.))
            .max_w_full()
            .border_1()
            .border_color(p.border_strong)
            .rounded(theme::RADIUS)
            .focus(move |style| style.border_color(edge));
        if let Some(halo) = halo {
            group = group.child(halo);
        }

        if disabled {
            group = group.opacity(0.5);
        } else {
            group = group.tab_stop(true);
            if let Some(change) = change.clone() {
                group = group.on_key_down(move |event, window, cx| {
                    let next = match event.keystroke.key.as_str() {
                        "left" | "up" => (selected + count - 1) % count,
                        "right" | "down" => (selected + 1) % count,
                        _ => return,
                    };
                    cx.stop_propagation();
                    change(next, window, cx);
                });
            }
        }

        for (index, text) in self.options.into_iter().enumerate() {
            let is_selected = index == selected;
            let (hover_bg, hover_text) = (p.bg_hover, p.text);
            let mut segment: Stateful<gpui_kit::Div> = div()
                .id((name.clone(), index))
                .flex()
                .flex_none()
                .items_center()
                .h(px(26.))
                .px(px(10.))
                .rounded(theme::RADIUS_SM)
                .text_size(theme::TEXT_UI)
                .whitespace_nowrap()
                .text_color(if is_selected { p.text } else { p.text_muted })
                .when(is_selected, |s| {
                    s.bg(p.bg_active).font_weight(FontWeight::MEDIUM)
                });
            if !disabled {
                segment = segment.cursor_pointer();
                if !is_selected {
                    segment = segment.hover(move |style| style.bg(hover_bg).text_color(hover_text));
                }
                if let Some(change) = change.clone() {
                    segment = segment.on_click(move |_, window, cx| {
                        if !is_selected {
                            change(index, window, cx);
                        }
                    });
                }
            }
            group = group.child(segment.child(text));
        }
        group
    }
}
