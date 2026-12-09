//! Buttons: `.btn` with its variants and sizes, and `.icon-btn`, as in
//! `web/src/styles/global.css`.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::FontWeight;
use gpui_kit::{
    div, hsla, px, App, Div, ElementId, FocusHandle, Hsla, Pixels, SharedString, Stateful, Window,
};

use super::feedback::spinner;
use super::{focus_handle_for, icon};
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _, Palette};

/// What a button is for. `Default` is the plain outlined button; `Primary`
/// is the one action of a dialog; `Danger` ends or removes something; `Ghost`
/// is a quiet button inside a dialog or a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    #[default]
    Default,
    Primary,
    Danger,
    Ghost,
}

/// `Medium` and `Small` are both 36 px high, for a mouse; `Small` has less padding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    #[default]
    Medium,
    Small,
}

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A text button, with an optional icon before its label. Disabled buttons
/// keep their look at half opacity and take no focus or clicks. `busy` shows
/// a spinner before the label and leaves the button as it is otherwise: the
/// caller disables it when that is wanted, as the web forms do.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<IconName>,
    trailing: Option<IconName>,
    variant: ButtonVariant,
    size: ButtonSize,
    disabled: bool,
    busy: bool,
    focus: Option<FocusHandle>,
    on_click: Option<Handler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            trailing: None,
            variant: ButtonVariant::Default,
            size: ButtonSize::Medium,
            disabled: false,
            busy: false,
            focus: None,
            on_click: None,
        }
    }

    pub fn label(mut self, text: impl Into<SharedString>) -> Self {
        self.label = Some(text.into());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }
    /// An icon after the label, as the web's Next button has its arrow.
    pub fn trailing_icon(mut self, icon: IconName) -> Self {
        self.trailing = Some(icon);
        self
    }

    pub fn primary(mut self) -> Self {
        self.variant = ButtonVariant::Primary;
        self
    }

    pub fn danger(mut self) -> Self {
        self.variant = ButtonVariant::Danger;
        self
    }

    pub fn ghost(mut self) -> Self {
        self.variant = ButtonVariant::Ghost;
        self
    }

    pub fn small(mut self) -> Self {
        self.size = ButtonSize::Small;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// Focus this handle instead of the one the button keeps for itself. A
    /// dialog uses it to focus its first button when it opens.
    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus = Some(handle);
        self
    }

    /// Runs when the button is clicked, or when it has focus and Enter or
    /// Space is pressed.
    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// The colors of one variant: text, background, border, and the backgrounds
/// on hover and while pressed.
struct Colors {
    text: Hsla,
    bg: Hsla,
    border: Hsla,
    hover: Hsla,
    pressed: Hsla,
}

fn colors(variant: ButtonVariant, p: &Palette) -> Colors {
    let none = hsla(0., 0., 0., 0.);
    match variant {
        ButtonVariant::Default => Colors {
            text: p.text,
            bg: none,
            border: p.border_strong,
            hover: p.bg_hover,
            pressed: p.bg_active,
        },
        ButtonVariant::Primary => Colors {
            text: p.accent_contrast,
            bg: p.accent,
            border: none,
            hover: p.accent_strong,
            pressed: p.accent_strong,
        },
        ButtonVariant::Danger => Colors {
            text: p.danger,
            bg: none,
            border: p.danger.opacity(0.5),
            hover: p.danger_soft,
            pressed: p.danger_soft,
        },
        ButtonVariant::Ghost => Colors {
            text: p.text_muted,
            bg: none,
            border: none,
            hover: p.bg_hover,
            pressed: p.bg_active,
        },
    }
}

/// The border of a focused control: the accent at the web UI's ring opacity.
/// It is the focus ring: GPUI paints a box shadow over a transparent box, so the
/// outer halo of the web UI cannot be drawn without filling the control.
pub fn focus_border(p: &Palette) -> Hsla {
    p.text
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = cx.palette().clone();
        let small = self.size == ButtonSize::Small;
        let disabled = self.disabled;
        // A disabled primary button is neutral, not a faded accent: nothing is pressed here.
        let neutral = disabled && self.variant == ButtonVariant::Primary;
        let c = if neutral {
            Colors {
                text: palette.text_faint,
                bg: palette.bg_input,
                border: palette.border,
                hover: palette.bg_input,
                pressed: palette.bg_input,
            }
        } else {
            colors(self.variant, &palette)
        };
        // `track_focus` takes the handle as it is, so the stop is set on the handle itself.
        let focus = match self.focus {
            Some(handle) => handle,
            None => focus_handle_for(self.id.clone(), window, cx),
        }
        .tab_stop(!disabled);
        // A primary button sits on the accent, where the accent border would not show.
        let focus_edge = match self.variant {
            ButtonVariant::Primary => palette.accent_contrast.opacity(0.8),
            _ => focus_border(&palette),
        };
        let (hover, pressed) = (c.hover, c.pressed);
        let icon_size = if small { px(14.) } else { px(16.) };

        let halo = super::focus_visible(&focus, window)
            .then(|| super::focus_halo(theme::RADIUS, &palette));
        let mut button = div()
            .id(self.id)
            .relative()
            .track_focus(&focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(36.))
            .px(if small { px(8.) } else { px(12.) })
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(c.border)
            .bg(c.bg)
            .text_color(c.text)
            .text_size(theme::TEXT_UI)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .focus_visible(move |style| style.border_color(focus_edge));

        if disabled {
            if !neutral {
                button = button.opacity(0.5);
            }
        } else {
            button = button
                .cursor_pointer()
                .tab_stop(true)
                .hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed));
            // GPUI turns Enter and Space on a focused element into a click, so the handler needs no key listener.
            if let Some(handler) = self.on_click {
                button = button.on_click(move |_, window, cx| handler(window, cx));
            }
        }

        button
            .when_some(halo, |b, h| b.child(h))
            .when(self.busy, |b| b.child(spinner(px(12.), c.text)))
            .when_some(self.icon, |b, name| b.child(icon(name, icon_size, c.text)))
            .when_some(self.label, |b, label| b.child(label))
            .when_some(self.trailing, |b, name| {
                b.child(icon(name, icon_size, c.text))
            })
    }
}

/// A square button that shows only an icon, with its name as a tooltip.
/// `size` is the side of the button; the icon is 16 px (18 in the top bar).
pub fn icon_button(
    id: impl Into<ElementId>,
    icon_name: IconName,
    name: impl Into<SharedString>,
    size: Pixels,
    cx: &App,
) -> Stateful<Div> {
    let name: SharedString = name.into();
    icon_glyph_button(id, icon_name, size, cx)
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
}

/// An icon button without its tooltip. A control whose menu is open drops the tooltip
/// while the menu shows, since the tooltip would cover the menu's first row.
/// It is a tab stop: Enter and Space press it, and it shows the keyboard focus ring.
pub fn icon_glyph_button(
    id: impl Into<ElementId>,
    icon_name: IconName,
    size: Pixels,
    cx: &App,
) -> Stateful<Div> {
    let palette = cx.palette();
    let (hover, pressed) = (palette.bg_hover, palette.bg_active);
    let edge = focus_border(palette);
    let glyph = if size >= px(28.) { px(18.) } else { px(16.) };
    div()
        .id(id)
        .size(size)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS)
        // A transparent border keeps the glyph in place when the ring shows.
        .border_1()
        .border_color(hsla(0., 0., 0., 0.))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(pressed))
        .focusable()
        .tab_stop(true)
        .focus_visible(move |style| style.border_color(edge))
        .child(icon(icon_name, glyph, palette.icon))
}
