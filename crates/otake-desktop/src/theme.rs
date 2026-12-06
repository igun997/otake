//! How Otake looks: Notion's interface, in light and dark.
//!
//! The values are the ones of the web UI (`web/src/styles/theme.css` and
//! `global.css`), so that both front ends are one design. Views take colors
//! from [`Palette`] through `cx.palette()` and sizes from the constants
//! here; nothing else in the app names a color.

use std::borrow::Cow;
use std::rc::Rc;

use gpui_kit::component::{Theme, ThemeConfig, ThemeMode};
use gpui_kit::{px, App, BoxShadow, Global, Hsla, Pixels, Rgba, SharedString, Window};

/// The font of the interface and of the page text.
pub const FONT_UI: &str = "Inter";
/// The font of code.
pub const FONT_MONO: &str = "JetBrains Mono";

/// Interface text.
pub const TEXT_UI: Pixels = px(14.);
/// Secondary interface text: section labels, hints, counts.
pub const TEXT_SMALL: Pixels = px(12.);
/// Page text.
pub const TEXT_PAGE: Pixels = px(16.);
/// The title of a page.
pub const TEXT_TITLE: Pixels = px(40.);

/// A row of the sidebar, of a menu's parent list, of a tree.
pub const ROW_H: Pixels = px(30.);
/// A row of a menu or of the settings navigation.
pub const MENU_ROW_H: Pixels = px(28.);
pub const SIDEBAR_W: Pixels = px(240.);
pub const RIGHT_W: Pixels = px(320.);
pub const TOPBAR_H: Pixels = px(44.);
/// The width of the text column of a page, without its padding.
pub const PAGE_W: Pixels = px(708.);
/// The padding left and right of the text column.
pub const PAGE_PAD: Pixels = px(96.);
/// The same in a narrow window.
pub const PAGE_PAD_NARROW: Pixels = px(24.);

/// Chips and inline things.
pub const RADIUS_SM: Pixels = px(4.);
/// Controls and rows.
pub const RADIUS: Pixels = px(6.);
/// Menus and popovers.
pub const RADIUS_LG: Pixels = px(10.);
/// Modals.
pub const RADIUS_XL: Pixels = px(12.);

/// Every color of the interface, for one scheme.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub dark: bool,

    // Surfaces
    pub bg: Hsla,
    pub bg_sidebar: Hsla,
    pub bg_elev: Hsla,
    pub bg_modal: Hsla,
    pub bg_hover: Hsla,
    pub bg_active: Hsla,
    pub bg_input: Hsla,
    pub bg_code: Hsla,
    pub bg_code_inline: Hsla,
    pub bg_callout: Hsla,
    pub bg_tag: Hsla,
    pub bg_overlay: Hsla,
    pub bg_table_head: Hsla,
    pub bg_toast: Hsla,
    pub text_toast: Hsla,

    // Lines
    pub border_table: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,

    // Text
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_faint: Hsla,
    pub text_sidebar: Hsla,
    pub icon: Hsla,
    pub switch_off: Hsla,
    pub code_inline: Hsla,

    // Accent: Notion's blue, the same in both schemes
    pub accent: Hsla,
    pub accent_strong: Hsla,
    pub accent_contrast: Hsla,
    /// The accent as text: readable on the page and on `accent_soft`.
    pub accent_text: Hsla,
    pub accent_soft: Hsla,
    pub selection: Hsla,
    pub link_underline: Hsla,

    // States
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub warn: Hsla,
    pub warn_soft: Hsla,
    pub ok: Hsla,
    pub ok_soft: Hsla,

    pub scrollbar_thumb: Hsla,

    // Graph
    pub graph_note: Hsla,
    pub graph_attach: Hsla,
    pub graph_missing: Hsla,
    pub graph_edge: Hsla,
    pub graph_edge_hot: Hsla,

    // Elevation: the hairline, the near shadow and the far shadow.
    shadow_line: Hsla,
    shadow_near: Hsla,
    shadow_far: Hsla,
}

/// An opaque color from `0xRRGGBB`.
fn hex(rgb: u32) -> Hsla {
    alpha(rgb, 1.0)
}

/// A color from `0xRRGGBB` and an opacity, as CSS writes `rgba()`.
fn alpha(rgb: u32, a: f32) -> Hsla {
    Rgba {
        r: ((rgb >> 16) & 0xff) as f32 / 255.,
        g: ((rgb >> 8) & 0xff) as f32 / 255.,
        b: (rgb & 0xff) as f32 / 255.,
        a,
    }
    .into()
}

const INK: u32 = 0x37352f;
const WHITE: u32 = 0xffffff;
const BLUE: u32 = 0x2383e2;
const NEAR_BLACK: u32 = 0x0f0f0f;

impl Palette {
    pub fn light() -> Palette {
        Palette {
            dark: false,
            bg: hex(WHITE),
            bg_sidebar: hex(0xf7f7f5),
            bg_elev: hex(WHITE),
            bg_modal: hex(WHITE),
            bg_hover: alpha(INK, 0.06),
            bg_active: alpha(INK, 0.1),
            bg_input: alpha(0xf2f1ee, 0.6),
            bg_code: hex(0xf7f6f3),
            bg_code_inline: alpha(0x878378, 0.15),
            bg_callout: hex(0xf1f1ef),
            bg_tag: alpha(0xe3e2e0, 0.5),
            bg_overlay: alpha(NEAR_BLACK, 0.6),
            bg_table_head: hex(0xf7f6f3),
            bg_toast: hex(NEAR_BLACK),
            text_toast: hex(WHITE),
            border_table: hex(0xe9e9e7),
            border: alpha(INK, 0.09),
            border_strong: alpha(INK, 0.16),
            text: hex(INK),
            text_muted: alpha(INK, 0.7),
            text_faint: alpha(INK, 0.5),
            text_sidebar: hex(0x5f5e5b),
            icon: hex(0x91918e),
            switch_off: alpha(0x878378, 0.4),
            code_inline: hex(0xc4352f),
            accent: hex(BLUE),
            accent_strong: hex(0x0077d4),
            accent_contrast: hex(WHITE),
            accent_text: hex(0x0a66c2),
            accent_soft: alpha(BLUE, 0.14),
            selection: alpha(BLUE, 0.28),
            link_underline: alpha(INK, 0.4),
            danger: hex(0xc4352f),
            danger_soft: alpha(0xeb5757, 0.1),
            warn: hex(0x946300),
            warn_soft: alpha(0xcb912f, 0.12),
            ok: hex(0x3b7556),
            ok_soft: alpha(0x448361, 0.12),
            scrollbar_thumb: hex(0x91918e),
            graph_note: hex(BLUE),
            graph_attach: hex(0x9065b0),
            graph_missing: hex(0xb9b8b4),
            graph_edge: alpha(INK, 0.16),
            graph_edge_hot: alpha(BLUE, 0.85),
            shadow_line: alpha(NEAR_BLACK, 0.05),
            shadow_near: alpha(NEAR_BLACK, 0.1),
            shadow_far: alpha(NEAR_BLACK, 0.2),
        }
    }

    pub fn dark() -> Palette {
        Palette {
            dark: true,
            bg: hex(0x191919),
            bg_sidebar: hex(0x202020),
            bg_elev: hex(0x252525),
            bg_modal: hex(0x202020),
            bg_hover: alpha(WHITE, 0.055),
            bg_active: alpha(WHITE, 0.09),
            bg_input: alpha(WHITE, 0.055),
            bg_code: alpha(WHITE, 0.03),
            bg_code_inline: alpha(0x878378, 0.15),
            bg_callout: hex(0x252525),
            bg_tag: alpha(WHITE, 0.094),
            bg_overlay: alpha(NEAR_BLACK, 0.8),
            bg_table_head: alpha(WHITE, 0.03),
            bg_toast: hex(0x2f2f2f),
            text_toast: alpha(WHITE, 0.9),
            border_table: hex(0x2f2f2f),
            border: alpha(WHITE, 0.094),
            border_strong: alpha(WHITE, 0.13),
            text: alpha(WHITE, 0.81),
            text_muted: alpha(WHITE, 0.5),
            text_faint: alpha(WHITE, 0.282),
            text_sidebar: hex(0x9b9b9b),
            icon: hex(0x7f7f7f),
            switch_off: alpha(WHITE, 0.28),
            code_inline: hex(0xff7369),
            accent: hex(BLUE),
            accent_strong: hex(0x0077d4),
            accent_contrast: hex(WHITE),
            accent_text: hex(0x4a9cf0),
            accent_soft: alpha(BLUE, 0.2),
            selection: alpha(BLUE, 0.28),
            link_underline: alpha(WHITE, 0.4),
            danger: hex(0xff7369),
            danger_soft: alpha(0xff7369, 0.15),
            warn: hex(0xca9849),
            warn_soft: alpha(0xca9849, 0.16),
            ok: hex(0x62b384),
            ok_soft: alpha(0x529e72, 0.16),
            scrollbar_thumb: hex(0x7f7f7f),
            graph_note: hex(BLUE),
            graph_attach: hex(0x9d68d3),
            graph_missing: hex(0x5a5a5a),
            graph_edge: alpha(WHITE, 0.13),
            graph_edge_hot: alpha(BLUE, 0.85),
            shadow_line: alpha(WHITE, 0.07),
            shadow_near: alpha(NEAR_BLACK, 0.2),
            shadow_far: alpha(NEAR_BLACK, 0.4),
        }
    }

    /// The shadow of menus and popovers.
    pub fn shadow(&self) -> Vec<BoxShadow> {
        self.elevation(px(3.), px(6.), px(9.), px(24.))
    }

    /// The shadow of modals.
    pub fn shadow_modal(&self) -> Vec<BoxShadow> {
        self.elevation(px(5.), px(10.), px(15.), px(40.))
    }

    fn elevation(
        &self,
        near_y: Pixels,
        near_blur: Pixels,
        far_y: Pixels,
        far_blur: Pixels,
    ) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(px(0.), px(0.), self.shadow_line).spread_radius(px(1.)),
            BoxShadow::new(px(0.), near_y, self.shadow_near).blur_radius(near_blur),
            BoxShadow::new(px(0.), far_y, self.shadow_far).blur_radius(far_blur),
        ]
    }
}

/// What the user asked for in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    /// Follow the system.
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn name(self) -> &'static str {
        match self {
            Appearance::System => "system",
            Appearance::Light => "light",
            Appearance::Dark => "dark",
        }
    }

    pub fn from_name(name: &str) -> Appearance {
        match name {
            "light" => Appearance::Light,
            "dark" => Appearance::Dark,
            _ => Appearance::System,
        }
    }
}

struct Look {
    appearance: Appearance,
    palette: Palette,
}

impl Global for Look {}

/// The colors of the scheme in use.
pub trait ActivePalette {
    fn palette(&self) -> &Palette;
    fn appearance(&self) -> Appearance;
}

impl ActivePalette for App {
    fn palette(&self) -> &Palette {
        &self.global::<Look>().palette
    }

    fn appearance(&self) -> Appearance {
        self.global::<Look>().appearance
    }
}

/// The fonts the app carries, so that it looks the same on every machine.
fn fonts() -> Vec<Cow<'static, [u8]>> {
    macro_rules! font {
        ($file:literal) => {
            Cow::Borrowed(include_bytes!(concat!("../assets/fonts/", $file)).as_slice())
        };
    }
    vec![
        font!("Inter-Regular.ttf"),
        font!("Inter-Italic.ttf"),
        font!("Inter-Medium.ttf"),
        font!("Inter-SemiBold.ttf"),
        font!("Inter-SemiBoldItalic.ttf"),
        font!("Inter-Bold.ttf"),
        font!("JetBrainsMono-Regular.ttf"),
        font!("JetBrainsMono-Bold.ttf"),
    ]
}

/// `#rrggbbaa`, the way the component library's theme files write colors.
fn css(color: Hsla) -> SharedString {
    let Rgba { r, g, b, a } = color.into();
    let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        byte(r),
        byte(g),
        byte(b),
        byte(a)
    )
    .into()
}

/// The component library's theme for one of our palettes, so that its
/// controls (inputs, switches, selects, menus, dialogs) are drawn in our
/// colors.
fn component_theme(palette: &Palette) -> ThemeConfig {
    let mut config = ThemeConfig::default();
    config.name = if palette.dark {
        "Otake Dark"
    } else {
        "Otake Light"
    }
    .into();
    config.mode = if palette.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    config.font_family = Some(FONT_UI.into());
    config.font_size = Some(14.);
    config.mono_font_family = Some(FONT_MONO.into());
    config.mono_font_size = Some(13.);
    config.radius = Some(6);
    config.radius_lg = Some(10);
    config.shadow = Some(false);

    let colors = &mut config.colors;
    let set = |slot: &mut Option<SharedString>, color: Hsla| *slot = Some(css(color));
    set(&mut colors.background, palette.bg);
    set(&mut colors.foreground, palette.text);
    set(&mut colors.border, palette.border);
    set(&mut colors.input, palette.border_strong);
    set(&mut colors.ring, palette.accent);
    set(&mut colors.caret, palette.text);
    set(&mut colors.selection, palette.selection);
    set(&mut colors.accent, palette.bg_hover);
    set(&mut colors.accent_foreground, palette.text);
    set(&mut colors.muted, palette.bg_hover);
    // The kit paints input placeholders in this color; the web's placeholders are `--text-faint`.
    set(&mut colors.muted_foreground, palette.text_faint);
    set(&mut colors.popover, palette.bg_elev);
    set(&mut colors.popover_foreground, palette.text);
    set(&mut colors.primary, palette.accent);
    set(&mut colors.primary_hover, palette.accent_strong);
    set(&mut colors.primary_active, palette.accent_strong);
    set(&mut colors.primary_foreground, palette.accent_contrast);
    set(&mut colors.secondary, palette.bg_hover);
    set(&mut colors.secondary_hover, palette.bg_active);
    set(&mut colors.secondary_active, palette.bg_active);
    set(&mut colors.secondary_foreground, palette.text);
    set(&mut colors.danger, palette.danger);
    set(&mut colors.danger_hover, palette.danger);
    set(&mut colors.danger_active, palette.danger);
    set(&mut colors.danger_foreground, palette.accent_contrast);
    set(&mut colors.success, palette.ok);
    set(&mut colors.warning, palette.warn);
    set(&mut colors.info, palette.accent);
    set(&mut colors.link, palette.text);
    set(&mut colors.list, palette.bg_elev);
    set(&mut colors.list_hover, palette.bg_hover);
    set(&mut colors.list_active, palette.bg_hover);
    set(&mut colors.overlay, palette.bg_overlay);
    set(&mut colors.scrollbar, hex(0).opacity(0.));
    set(
        &mut colors.scrollbar_thumb,
        palette.scrollbar_thumb.opacity(0.5),
    );
    set(&mut colors.scrollbar_thumb_hover, palette.scrollbar_thumb);
    set(&mut colors.sidebar, palette.bg_sidebar);
    set(&mut colors.sidebar_foreground, palette.text_sidebar);
    set(&mut colors.sidebar_border, palette.border);
    set(&mut colors.sidebar_accent, palette.bg_hover);
    set(&mut colors.sidebar_accent_foreground, palette.text);
    set(&mut colors.switch, palette.switch_off);
    set(&mut colors.switch_thumb, hex(WHITE));
    set(&mut colors.progress_bar, palette.accent);
    set(&mut colors.slider_bar, palette.accent);
    set(&mut colors.slider_thumb, hex(WHITE));
    set(&mut colors.table, palette.bg);
    set(&mut colors.table_head, palette.bg_table_head);
    set(&mut colors.table_head_foreground, palette.text);
    set(&mut colors.table_row_border, palette.border_table);
    set(&mut colors.table_hover, palette.bg_hover);
    set(&mut colors.tab_bar, palette.bg_sidebar);
    set(&mut colors.tab, palette.bg_sidebar);
    set(&mut colors.tab_active, palette.bg);
    set(&mut colors.tab_foreground, palette.text_muted);
    set(&mut colors.tab_active_foreground, palette.text);
    set(&mut colors.title_bar, palette.bg_sidebar);
    set(&mut colors.title_bar_border, palette.border);
    set(&mut colors.skeleton, palette.bg_hover);
    set(&mut colors.window_border, palette.border_strong);
    config
}

/// Whether the system asks for a dark interface.
fn system_is_dark(window: Option<&Window>, cx: &App) -> bool {
    let appearance = match window {
        Some(window) => window.appearance(),
        None => cx.window_appearance(),
    };
    ThemeMode::from(appearance).is_dark()
}

fn apply(appearance: Appearance, window: Option<&Window>, cx: &mut App) {
    let dark = match appearance {
        Appearance::System => system_is_dark(window, cx),
        Appearance::Light => false,
        Appearance::Dark => true,
    };
    let palette = if dark {
        Palette::dark()
    } else {
        Palette::light()
    };
    cx.set_global(Look {
        appearance,
        palette,
    });
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
}

/// Load the fonts and both palettes. Call once, after `gpui_kit::init`.
pub fn init(appearance: Appearance, cx: &mut App) {
    if let Err(e) = cx.text_system().add_fonts(fonts()) {
        tracing::warn!("the app's fonts could not be loaded: {e}");
    }
    Theme::update(cx, |theme| {
        theme.light_theme = Rc::new(component_theme(&Palette::light()));
        theme.dark_theme = Rc::new(component_theme(&Palette::dark()));
    });
    apply(appearance, None, cx);
}

/// Change what Settings asks for.
pub fn set_appearance(appearance: Appearance, window: &Window, cx: &mut App) {
    apply(appearance, Some(window), cx);
}

/// The system switched between light and dark.
pub fn system_changed(window: &Window, cx: &mut App) {
    let appearance = cx.appearance();
    if appearance == Appearance::System {
        apply(appearance, Some(window), cx);
    }
}
