//! How Otake looks: the roles of `DESIGN.md`, in light and dark.
//!
//! The values are the ones of the design (`DESIGN.md`, `local://revamp-layout.md`)
//! and of the web UI (`web/src/styles/theme.css`), so that both front ends are
//! one design. Views take colors from [`Palette`] through `cx.palette()` and
//! sizes from the constants here; nothing else in the app names a color.

use std::borrow::Cow;
use std::rc::Rc;

use gpui_kit::component::{Theme, ThemeConfig, ThemeMode};
use gpui_kit::{px, App, BoxShadow, Global, Hsla, Pixels, Rgba, SharedString, Window};

/// The font of the interface and of the page text.
pub const FONT_UI: &str = "Inter";
/// The font of code, of what is typed to the agent, of paths and of ids.
pub const FONT_MONO: &str = "JetBrains Mono";

/// Body text, controls and rows: 15px.
pub const TEXT_UI: Pixels = px(15.);
/// Secondary text: section labels, counts, hints: 13px.
pub const TEXT_SMALL: Pixels = px(13.);
/// Captions and one-line metadata: 12px.
pub const TEXT_CAPTION: Pixels = px(12.);
/// Page text, the same size as the rest of the body.
pub const TEXT_PAGE: Pixels = px(15.);
/// A title: 22px, weight 600.
pub const TEXT_TITLE: Pixels = px(22.);
/// A figure on a band or on a card: 40px, or 48px on a wide window.
pub const TEXT_FIGURE: Pixels = px(40.);

/// A row of the sidebar, of a tree, of a list: 36px for a mouse.
pub const ROW_H: Pixels = px(36.);
/// A row of a menu.
pub const MENU_ROW_H: Pixels = px(32.);
/// The sidebar on a wide window.
pub const SIDEBAR_W: Pixels = px(248.);
/// The right panel on a wide window.
pub const RIGHT_W: Pixels = px(400.);
pub const TOPBAR_H: Pixels = px(44.);
/// The command line at the foot of a page: 48px.
pub const COMMAND_H: Pixels = px(48.);
/// The width of the text column of a page, without its padding.
pub const PAGE_W: Pixels = px(708.);
/// The width of a page of cards (home, a folder): at most 760px, centred.
pub const CARD_PAGE_W: Pixels = px(760.);
/// The padding left and right of the text column.
pub const PAGE_PAD: Pixels = px(96.);
/// The same in a narrow window.
pub const PAGE_PAD_NARROW: Pixels = px(24.);

/// Chips, badges and inline things.
pub const RADIUS_SM: Pixels = px(6.);
/// Controls and rows: 10px.
pub const RADIUS: Pixels = px(10.);
/// Cards and the panels raised off the page: 16px.
pub const RADIUS_LG: Pixels = px(16.);
/// Modals, as cards: 16px.
pub const RADIUS_XL: Pixels = px(16.);
/// A pill: a status, a count.
pub const RADIUS_PILL: Pixels = px(999.);

/// Every color of the interface, for one scheme. Each field is a role of
/// `DESIGN.md`: components take roles, never primitives, and dark mode is the
/// same roles with other values.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub dark: bool,

    // Surfaces: surface-page, surface-raised and surface-sunken.
    pub bg: Hsla,
    pub bg_sidebar: Hsla,
    pub bg_elev: Hsla,
    pub bg_modal: Hsla,
    /// content-primary at 5% (light) or 7% (dark).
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

    // Lines: border and border-strong.
    pub border_table: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,

    // Text: content-primary, content-secondary and content-tertiary.
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_faint: Hsla,
    pub text_sidebar: Hsla,
    pub icon: Hsla,
    pub switch_off: Hsla,
    pub code_inline: Hsla,

    // Accent: the mark's teal, its ink, and its tints.
    /// accent-hover: a primary control under the pointer.
    pub accent_strong: Hsla,
    /// accent: the mark's teal. A primary button is `accent_contrast` ink on it.
    pub accent: Hsla,
    /// on-accent: the ink on the accent.
    pub accent_contrast: Hsla,
    /// accent-text: links, the open tab, a status in words. Not for paragraphs.
    pub accent_text: Hsla,
    /// accent-tint: behind an icon that stands for a folder or the agent.
    pub accent_soft: Hsla,
    /// accent-tint-strong: behind a short status such as "In progress".
    pub accent_tint_strong: Hsla,
    pub selection: Hsla,
    pub link_underline: Hsla,

    // The band of home and of a folder's page, and the text on it.
    pub band: Hsla,
    pub on_band: Hsla,
    pub on_band_muted: Hsla,

    // States. Success is said with a check mark in ink; `ok` is the accent text.
    pub danger: Hsla,
    pub danger_soft: Hsla,
    pub warn: Hsla,
    /// warn-tint: behind a warning.
    pub warn_soft: Hsla,
    pub ok: Hsla,
    pub ok_soft: Hsla,

    pub scrollbar_thumb: Hsla,

    // Graph: notes in accent, attachments in content-tertiary, memories in warn.
    pub graph_note: Hsla,
    pub graph_attach: Hsla,
    pub graph_missing: Hsla,
    pub graph_memory: Hsla,
    pub graph_edge: Hsla,
    pub graph_edge_hot: Hsla,

    // Elevation: the hairline, the near shadow and the far shadow. Dark mode keeps the hairline only.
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

/// content-primary of the light scheme: the ink of text and of the hover tints.
const INK: u32 = 0x141b1a;
/// surface-raised of the light scheme.
const WHITE: u32 = 0xfcfefd;
const BLACK: u32 = 0x000000;

impl Palette {
    /// The light scheme: the roles of `DESIGN.md` at their light values.
    pub fn light() -> Palette {
        Palette {
            dark: false,
            bg: hex(0xf4f8f7),
            bg_sidebar: hex(0xf4f8f7),
            bg_elev: hex(WHITE),
            bg_modal: hex(WHITE),
            bg_hover: alpha(INK, 0.05),
            bg_active: alpha(INK, 0.1),
            bg_input: hex(0xedf1f0),
            bg_code: hex(0xedf1f0),
            bg_code_inline: alpha(INK, 0.07),
            bg_callout: hex(0xedf1f0),
            bg_tag: alpha(INK, 0.07),
            bg_overlay: alpha(BLACK, 0.4),
            bg_table_head: hex(0xedf1f0),
            bg_toast: hex(INK),
            text_toast: hex(WHITE),
            border_table: alpha(BLACK, 0.08),
            border: alpha(BLACK, 0.08),
            border_strong: alpha(BLACK, 0.16),
            text: hex(INK),
            text_muted: hex(0x505b59),
            text_faint: hex(0x646e6d),
            text_sidebar: hex(0x505b59),
            icon: hex(0x505b59),
            switch_off: hex(0xc3cccb),
            code_inline: hex(INK),
            accent_strong: hex(0x4cb7ab),
            accent: hex(0x2e9c91),
            accent_contrast: hex(0x0c1a19),
            accent_text: hex(0x11645c),
            accent_soft: hex(0xeefaf8),
            accent_tint_strong: hex(0xd6f2ee),
            selection: alpha(0x2e9c91, 0.28),
            link_underline: alpha(INK, 0.4),
            band: hex(0x09332e),
            on_band: hex(0xedf8f6),
            on_band_muted: hex(0xa4cec8),
            danger: hex(0xbe2323),
            danger_soft: alpha(0xbe2323, 0.1),
            warn: hex(0x785214),
            warn_soft: hex(0xfbefd6),
            ok: hex(0x11645c),
            ok_soft: hex(0xd6f2ee),
            scrollbar_thumb: hex(0x646e6d),
            graph_note: hex(0x2e9c91),
            graph_attach: hex(0x646e6d),
            graph_missing: hex(0x646e6d),
            graph_memory: hex(0x785214),
            graph_edge: alpha(BLACK, 0.16),
            graph_edge_hot: alpha(0x2e9c91, 0.85),
            shadow_line: alpha(BLACK, 0.05),
            shadow_near: alpha(BLACK, 0.04),
            shadow_far: alpha(BLACK, 0.06),
        }
    }

    /// The dark scheme: the same roles, with the values of `DESIGN.md`'s dark mode.
    pub fn dark() -> Palette {
        Palette {
            dark: true,
            bg: hex(0x0a100f),
            bg_sidebar: hex(0x0a100f),
            bg_elev: hex(0x141b1a),
            bg_modal: hex(0x141b1a),
            bg_hover: alpha(0xedf1f0, 0.07),
            bg_active: alpha(0xedf1f0, 0.12),
            bg_input: hex(0x050909),
            bg_code: hex(0x050909),
            bg_code_inline: alpha(0xedf1f0, 0.1),
            bg_callout: hex(0x050909),
            bg_tag: alpha(0xedf1f0, 0.08),
            bg_overlay: alpha(BLACK, 0.6),
            bg_table_head: hex(0x050909),
            bg_toast: hex(0x1f2827),
            text_toast: hex(0xedf1f0),
            border_table: alpha(WHITE, 0.09),
            border: alpha(WHITE, 0.09),
            border_strong: alpha(WHITE, 0.16),
            text: hex(0xedf1f0),
            text_muted: hex(0xa4adab),
            text_faint: hex(0x858e8d),
            text_sidebar: hex(0xa4adab),
            icon: hex(0xa4adab),
            switch_off: hex(0x3a4544),
            code_inline: hex(0xedf1f0),
            accent_strong: hex(0x4cb7ab),
            accent: hex(0x2e9c91),
            accent_contrast: hex(0x0c1a19),
            accent_text: hex(0x46b3a6),
            accent_soft: hex(0x072a26),
            accent_tint_strong: hex(0x083834),
            selection: alpha(0x2e9c91, 0.3),
            link_underline: alpha(WHITE, 0.4),
            band: hex(0x09332e),
            on_band: hex(0xedf8f6),
            on_band_muted: hex(0xa4cec8),
            danger: hex(0xf47c70),
            danger_soft: alpha(0xf47c70, 0.15),
            warn: hex(0xe0ae57),
            warn_soft: hex(0x3b2b0d),
            ok: hex(0x46b3a6),
            ok_soft: hex(0x083834),
            scrollbar_thumb: hex(0x858e8d),
            graph_note: hex(0x2e9c91),
            graph_attach: hex(0x858e8d),
            graph_missing: hex(0x858e8d),
            graph_memory: hex(0xe0ae57),
            graph_edge: alpha(WHITE, 0.16),
            graph_edge_hot: alpha(0x2e9c91, 0.85),
            shadow_line: alpha(WHITE, 0.09),
            shadow_near: alpha(BLACK, 0.0),
            shadow_far: alpha(BLACK, 0.0),
        }
    }

    /// The shadow of a card, a panel or a menu: `DESIGN.md`'s raised elevation.
    /// Dark mode keeps only the ring.
    pub fn shadow(&self) -> Vec<BoxShadow> {
        self.elevation(px(1.), px(2.), px(4.), px(10.))
    }

    /// The shadow of modals: the same stack as a card.
    pub fn shadow_modal(&self) -> Vec<BoxShadow> {
        self.shadow()
    }

    fn elevation(
        &self,
        near_y: Pixels,
        near_blur: Pixels,
        far_y: Pixels,
        far_blur: Pixels,
    ) -> Vec<BoxShadow> {
        let ring = BoxShadow::new(px(0.), px(0.), self.shadow_line).spread_radius(px(1.));
        if self.dark {
            return vec![ring];
        }
        vec![
            ring,
            BoxShadow::new(px(0.), near_y, self.shadow_near).blur_radius(near_blur),
            BoxShadow::new(px(0.), far_y, self.shadow_far)
                .blur_radius(far_blur)
                .spread_radius(px(-4.)),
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
    config.font_size = Some(15.);
    config.mono_font_family = Some(FONT_MONO.into());
    config.mono_font_size = Some(13.);
    config.radius = Some(10);
    config.radius_lg = Some(16);
    config.shadow = Some(false);

    let colors = &mut config.colors;
    let set = |slot: &mut Option<SharedString>, color: Hsla| *slot = Some(css(color));
    set(&mut colors.background, palette.bg);
    set(&mut colors.foreground, palette.text);
    set(&mut colors.border, palette.border);
    set(&mut colors.input, palette.border_strong);
    // The focus ring is content-primary, never the accent.
    set(&mut colors.ring, palette.text);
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
