//! Appearance: system, light or dark. The choice is kept on this computer and
//! applied at once. From the Appearance section of `SettingsDialog.svelte`.

use gpui_kit::{App, Div, WindowAppearance};

use crate::app::Otake;
use crate::theme::{self, ActivePalette as _, Appearance};
use crate::ui::{setting, Segmented};

const CHOICES: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

pub fn render(cx: &App) -> Div {
    let chosen = cx.appearance();
    let index = CHOICES.iter().position(|c| *c == chosen).unwrap_or(0);
    let text = if chosen == Appearance::System {
        let dark = matches!(
            cx.window_appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        format!(
            "Follows the system, which is {} right now.",
            if dark { "dark" } else { "light" }
        )
    } else {
        "Pinned on this computer. System follows the operating system instead.".to_owned()
    };
    setting(
        "Theme",
        text,
        Segmented::new(
            "theme",
            vec!["System".into(), "Light".into(), "Dark".into()],
            index,
        )
        .on_change(|index, window, cx| {
            let appearance = CHOICES[index];
            let otake = cx.global_mut::<Otake>();
            otake.prefs.appearance = appearance.name().to_owned();
            otake.prefs.save();
            theme::set_appearance(appearance, window, cx);
            window.refresh();
        }),
        cx,
    )
}
