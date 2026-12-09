//! The bar over a view: where the file is, what state it is in, what can
//! be done with it. Every view draws its own with [`Header`]. Measures
//! follow `ViewHeader.svelte` of the web UI.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, Entity, FontWeight, Pixels, SharedString, Window,
};

use crate::actions::{ToggleDetails, ToggleSidebar};
use crate::app::Otake;
use crate::assets::IconName;
use crate::shell::file_menu;
use crate::theme::{self, ActivePalette as _};
use crate::ui;
use crate::workspace::Workspace;

use super::right;

/// The word count hides below this width of the bar (web: a container
/// query at 640 px).
const COUNT_MIN_W: Pixels = px(640.);

/// The "Edited by" line hides below this width of the bar (web: a container
/// query at 720 px).
const EDITED_MIN_W: Pixels = px(720.);

/// A folder above a file: its name, and the path that reveals it.
#[derive(Debug, PartialEq)]
pub struct Folder {
    pub name: String,
    pub path: String,
}

/// The folders above `path`, outermost first: "a/b/note.md" gives "a" and
/// "a/b".
pub fn folders(path: &str) -> Vec<Folder> {
    let parts: Vec<&str> = path.split('/').collect();
    (0..parts.len().saturating_sub(1))
        .map(|index| Folder {
            name: parts[index].to_owned(),
            path: parts[..=index].join("/"),
        })
        .collect()
}

/// The characters a JavaScript `\s` matches. The web UI splits on them, and
/// Rust's `is_whitespace` disagrees on U+0085 and U+FEFF.
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// The words of a note, counted as `countWords` in `web/src/lib/util.ts`.
pub fn word_count(text: &str) -> usize {
    text.split(is_js_space)
        .filter(|word| !word.is_empty())
        .count()
}

/// The length of a text in UTF-16 units, which is what the web UI's
/// `text.length` counts.
fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Shows the folder at `path` in the file tree: the sidebar opens, and the
/// folder with the folders above it are expanded.
fn reveal(workspace: &Entity<Workspace>, path: &str, cx: &mut App) {
    let prefs = &mut cx.global_mut::<Otake>().prefs;
    if !prefs.sidebar_open {
        prefs.sidebar_open = true;
        prefs.save();
    }
    workspace.update(cx, |workspace, cx| {
        workspace.reveal(path, cx);
        if !workspace.is_expanded(path) {
            workspace.toggle_folder(path, cx);
        }
        workspace.request_tree(path, false, cx);
    });
}

#[derive(IntoElement)]
pub struct Header {
    /// The workspace and the path of the file the view shows. `None` for a
    /// view that is not a file: it has no folders, no count and no menu.
    file: Option<(Entity<Workspace>, String)>,
    title: SharedString,
    /// The latest change to the file, with the exact time as its tooltip.
    edited: Option<(SharedString, SharedString)>,
    status: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl Header {
    /// A header that shows where the file at `path` is: its folders, then
    /// its name as `title` (a note's name without `.md`).
    pub fn for_path(
        workspace: &Entity<Workspace>,
        path: &str,
        title: impl Into<SharedString>,
    ) -> Header {
        Header {
            file: Some((workspace.clone(), path.to_owned())),
            title: title.into(),
            edited: None,
            status: None,
            actions: Vec::new(),
        }
    }

    /// A header with a name alone.
    pub fn titled(title: impl Into<SharedString>) -> Header {
        Header {
            file: None,
            title: title.into(),
            edited: None,
            status: None,
            actions: Vec::new(),
        }
    }

    /// The latest change to the file: its text, and the exact time it shows as.
    pub fn edited(
        mut self,
        text: impl Into<SharedString>,
        exact: impl Into<SharedString>,
    ) -> Header {
        self.edited = Some((text.into(), exact.into()));
        self
    }

    /// Quiet text before the buttons: counts, the save state.
    pub fn status(mut self, text: impl Into<SharedString>) -> Header {
        self.status = Some(text.into());
        self
    }

    /// A control at the right, before the More button.
    pub fn action(mut self, control: impl IntoElement) -> Header {
        self.actions.push(control.into_any_element());
        self
    }
}

impl RenderOnce for Header {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = cx.palette().clone();
        let (sidebar_open, details_open, editing) = {
            let prefs = &cx.global::<Otake>().prefs;
            (prefs.sidebar_open, prefs.right_open, prefs.note_editing)
        };
        let Header {
            file,
            title,
            edited,
            status,
            actions,
        } = self;
        // The panel shows the details of a file: its toggle is there only with a file open.
        let file_open = file.is_some();

        // Counts are for writing: a note being read shows none.
        let count = file
            .as_ref()
            .filter(|_| editing)
            .and_then(|(workspace, path)| {
                workspace.read(cx).docs.text(path, cx).map(|text| {
                    format!(
                        "{} words · {} characters",
                        word_count(text),
                        utf16_len(text)
                    )
                })
            });
        // The bar is what is left of the window beside the sidebar and,
        // when the details panel takes its own column, beside that too.
        let beside_details = if details_open && !right::over_page(window) {
            theme::RIGHT_W
        } else {
            px(0.)
        };
        let beside_sidebar = if sidebar_open {
            theme::SIDEBAR_W
        } else {
            px(0.)
        };
        let bar_w = window.viewport_size().width - beside_sidebar - beside_details;
        let count = count.filter(|_| bar_w > COUNT_MIN_W);
        let edited = edited.filter(|_| bar_w > EDITED_MIN_W);

        let hover = palette.bg_hover;
        let text = palette.text;
        let mut trail = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(2.))
            .whitespace_nowrap();
        if let Some((workspace, path)) = &file {
            for folder in folders(path) {
                let workspace = workspace.clone();
                let (name, tip) = (folder.name, folder.path.clone());
                let target = folder.path;
                let edge = ui::focus_border(&palette);
                trail = trail
                    .child(
                        div()
                            .id(SharedString::from(format!("crumb:{tip}")))
                            .focusable()
                            .tab_stop(true)
                            .flex_none()
                            .max_w(px(160.))
                            // The transparent border is the ring's place: it keeps the crumb's size.
                            .border_1()
                            .border_color(gpui_kit::hsla(0., 0., 0., 0.))
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(theme::RADIUS_SM)
                            .truncate()
                            .text_color(palette.text_muted)
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover).text_color(text))
                            .focus_visible(move |style| style.border_color(edge))
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .on_click(move |_: &ClickEvent, _, cx| {
                                reveal(&workspace, &target, cx);
                            })
                            .child(name),
                    )
                    .child(div().flex_none().text_color(palette.text_faint).child("/"));
            }
        }
        trail = trail.child(
            div()
                .flex_shrink(1.)
                .min_w(px(56.))
                .px(px(6.))
                .py(px(2.))
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text)
                .child(title),
        );

        let muted = palette.text_muted;
        let faint = palette.text_faint;
        let mut bar = div()
            .h(theme::TOPBAR_H)
            .flex_none()
            .pl(px(12.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(theme::TEXT_UI)
            .when(!sidebar_open, |bar| {
                bar.child(
                    ui::icon_button(
                        "open-sidebar",
                        IconName::PanelLeft,
                        "Open sidebar",
                        px(28.),
                        cx,
                    )
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleSidebar), cx)),
                )
            })
            .child(trail)
            .when_some(count, |bar, text| {
                bar.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(muted)
                        .child(text),
                )
            })
            .when_some(edited, |bar, (text, exact)| {
                bar.child(
                    div()
                        .id("edited")
                        .min_w_0()
                        .max_w(px(280.))
                        .truncate()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(faint)
                        .tooltip(move |window, cx| Tooltip::new(exact.clone()).build(window, cx))
                        .child(text),
                )
            })
            .when_some(status, |bar, status| {
                bar.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(theme::TEXT_SMALL)
                        .text_color(faint)
                        .child(status),
                )
            })
            .children(actions);

        if let Some((workspace, path)) = file {
            let menu_path = path.clone();
            bar = bar.child(
                ui::Menu::new(SharedString::from(format!("more:{path}")))
                    .trigger_with(move |open, _, cx| {
                        ui::icon_glyph_button("more-button", IconName::Ellipsis, px(28.), cx)
                            .when(!open, |button| {
                                button.tooltip(|window, cx| {
                                    Tooltip::new(SharedString::from("More")).build(window, cx)
                                })
                            })
                            .into_any_element()
                    })
                    .items(move |window, cx| {
                        file_menu::entries(&workspace, &menu_path, window, cx)
                    }),
            );
        }

        bar.when(file_open, |bar| {
            bar.child(
                ui::icon_button(
                    "toggle-details",
                    IconName::PanelRight,
                    "Toggle right sidebar",
                    px(28.),
                    cx,
                )
                .when(details_open, |button| button.bg(palette.bg_active))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleDetails), cx)),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_counted_the_way_the_web_counts_them() {
        assert_eq!(word_count(""), 0);
        assert_eq!(word_count("   \n\t "), 0);
        assert_eq!(word_count("  Hello   world\n\nnext\u{a0}line "), 4);
        assert_eq!(word_count("one two\tthree\r\nfour"), 4);
        // The web's \s takes the byte order mark, and not U+0085.
        assert_eq!(word_count("a\u{feff}b"), 2);
        assert_eq!(word_count("a\u{85}b"), 1);
    }

    #[test]
    fn characters_are_utf16_units() {
        assert_eq!(utf16_len(""), 0);
        assert_eq!(utf16_len("naïve 😀 x"), 10);
    }

    #[test]
    fn the_folders_above_a_file_lead_to_it() {
        let pairs = |path: &str| -> Vec<(String, String)> {
            folders(path)
                .into_iter()
                .map(|folder| (folder.name, folder.path))
                .collect()
        };
        assert_eq!(
            pairs("a/b/note.md"),
            [("a", "a"), ("b", "a/b")]
                .map(|(name, path)| (name.to_owned(), path.to_owned()))
                .to_vec()
        );
        assert!(pairs("note.md").is_empty());
    }
}
