//! Select: a choice from a list of options, as the web UI's `.select` does. The
//! trigger looks like a text field with a caret; the options open in a
//! [`Menu`] under it, with a tick on the current one.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{div, px, App, ElementId, SharedString, Window};

use super::icon;
use super::menu::{Menu, MenuEntry, MenuItem};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};

type Choose = Rc<dyn Fn(&mut Window, &mut App)>;

/// One option of a select: its label, whether it is the current one, and
/// what happens when it is picked.
#[derive(Clone)]
pub struct SelectOption {
    pub label: SharedString,
    pub selected: bool,
    pub on_select: Choose,
}

impl SelectOption {
    pub fn new(
        label: impl Into<SharedString>,
        selected: bool,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            selected,
            on_select: Rc::new(on_select),
        }
    }
}

/// A select of 32 px that shows `value` and opens its options under it.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    value: SharedString,
    options: Vec<SelectOption>,
    disabled: bool,
}

impl Select {
    /// `value` is what the select shows: the label of the current option.
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        options: Vec<SelectOption>,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            options,
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Select {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = cx.palette().clone();
        let options = Rc::new(self.options);
        let content = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .size_full()
            .child(div().flex_1().min_w_0().truncate().child(self.value))
            .child(icon(IconName::ChevronDown, px(14.), p.icon));
        Menu::new(self.id)
            .trigger(content)
            .ring()
            .disabled(self.disabled)
            .when(self.disabled, |menu| menu.opacity(0.5))
            .w_full()
            .h(px(32.))
            .px(px(10.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(p.border_strong)
            .bg(p.bg_input)
            .text_size(theme::TEXT_UI)
            .text_color(p.text)
            .items(move |_, _| {
                options
                    .iter()
                    .map(|option| {
                        let run = option.on_select.clone();
                        MenuEntry::Item(
                            MenuItem::new(option.label.clone(), move |window, cx| run(window, cx))
                                .checked(option.selected),
                        )
                    })
                    .collect()
            })
    }
}
