//! The command palette (Ctrl+P). From
//! `web/src/lib/dialogs/CommandPalette.svelte`: the same commands, labels,
//! shortcut texts and order. A command runs through the action the frame
//! answers, so a key and its palette row cannot drift apart.

use std::cmp::Ordering;
use std::ops::Range;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, px, uniform_list, Action, App, ClickEvent, Context, Div, Entity, KeyDownEvent,
    ScrollStrategy, Subscription, UniformListScrollHandle, Window, WindowAppearance,
};

use super::quick::{empty_results, finder_head, fuzzy_score, results_box, step, ROW_PITCH};
use crate::actions;
use crate::app::Otake;
use crate::theme::{self, ActivePalette as _, Appearance, Palette};
use crate::ui::{self, show_toast, Modal, ModalSize, ToastKind};
use crate::workspace::{Target, Workspace};

/// Every command of the palette, in the order it lists them.
const COMMANDS: [Command; 18] = [
    Command::NewNote,
    Command::NewFolder,
    Command::OpenToday,
    Command::ToggleLeftSidebar,
    Command::ToggleRightSidebar,
    Command::ToggleMode,
    Command::OpenGraph,
    Command::Search,
    Command::OpenSettings,
    Command::Reindex,
    Command::ReindexFull,
    Command::ToggleTheme,
    Command::CloseTab,
    Command::CopyPath,
    Command::SwitchWorkspace,
    Command::NewWorkspace,
    Command::OpenFolder,
    Command::CloneWorkspace,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    NewNote,
    NewFolder,
    OpenToday,
    ToggleLeftSidebar,
    ToggleRightSidebar,
    ToggleMode,
    OpenGraph,
    Search,
    OpenSettings,
    Reindex,
    ReindexFull,
    ToggleTheme,
    CloseTab,
    CopyPath,
    SwitchWorkspace,
    NewWorkspace,
    OpenFolder,
    CloneWorkspace,
}

impl Command {
    fn label(self) -> &'static str {
        match self {
            Command::NewNote => "New note",
            Command::NewFolder => "New folder",
            Command::OpenToday => "Open today’s daily note",
            Command::ToggleLeftSidebar => "Toggle left sidebar",
            Command::ToggleRightSidebar => "Toggle right sidebar",
            Command::ToggleMode => "Toggle editing and reading",
            Command::OpenGraph => "Open graph view",
            Command::Search => "Search the workspace",
            Command::OpenSettings => "Open settings",
            Command::Reindex => "Re-index workspace",
            Command::ReindexFull => "Full re-index",
            Command::ToggleTheme => "Toggle theme",
            Command::CloseTab => "Close tab",
            Command::CopyPath => "Copy path of the open file",
            Command::SwitchWorkspace => "Switch workspace",
            Command::NewWorkspace => "New workspace",
            Command::OpenFolder => "Open folder as workspace",
            Command::CloneWorkspace => "Clone workspace from a server",
        }
    }

    fn shortcut(self) -> Option<&'static str> {
        match self {
            Command::ToggleMode => Some("Ctrl+E"),
            Command::Search => Some("Ctrl+K"),
            Command::CloseTab => Some("Ctrl+W"),
            _ => None,
        }
    }

    /// Runs the command. Most are an action the frame answers; the theme and
    /// the copy are done here.
    fn run(self, workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
        let action: Box<dyn Action> = match self {
            Command::NewNote => Box::new(actions::NewNote),
            Command::NewFolder => Box::new(actions::NewFolder),
            Command::OpenToday => Box::new(actions::OpenToday),
            Command::ToggleLeftSidebar => Box::new(actions::ToggleSidebar),
            Command::ToggleRightSidebar => Box::new(actions::ToggleDetails),
            Command::ToggleMode => Box::new(actions::ToggleMode),
            Command::OpenGraph => Box::new(actions::OpenGraph),
            Command::Search => Box::new(actions::OpenSearch),
            Command::OpenSettings => Box::new(actions::OpenSettings),
            Command::Reindex => Box::new(actions::Reindex),
            Command::ReindexFull => Box::new(actions::ReindexFull),
            Command::CloseTab => Box::new(actions::CloseTab),
            Command::SwitchWorkspace => Box::new(actions::SwitchWorkspace),
            Command::NewWorkspace => Box::new(actions::NewWorkspace),
            Command::OpenFolder => Box::new(actions::OpenFolder),
            Command::CloneWorkspace => Box::new(actions::CloneWorkspace),
            Command::ToggleTheme => return toggle_theme(window, cx),
            Command::CopyPath => return copy_active_path(workspace, window, cx),
        };
        window.dispatch_action(action, cx);
    }
}

/// The commands whose label matches `query`, best first. An empty query
/// lists them all in their order.
fn matching(query: &str) -> Vec<Command> {
    let query = query.trim();
    let mut scored: Vec<(f64, Command)> = COMMANDS
        .iter()
        .filter_map(|&command| {
            let score = fuzzy_score(query, command.label());
            (score >= 0.0).then_some((score, command))
        })
        .collect();
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(Ordering::Equal));
    scored.into_iter().map(|(_, command)| command).collect()
}

/// Flips between light and dark the way the web's theme store does: the
/// choice that matches the system is saved as "system".
fn toggle_theme(window: &mut Window, cx: &mut App) {
    let target = if cx.global::<Otake>().prefs.appearance == "dark" {
        Appearance::Light
    } else {
        Appearance::Dark
    };
    let system_dark = matches!(
        window.appearance(),
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    );
    let next = if (target == Appearance::Dark) == system_dark {
        Appearance::System
    } else {
        target
    };
    let prefs = &mut cx.global_mut::<Otake>().prefs;
    prefs.appearance = next.name().into();
    prefs.save();
    theme::set_appearance(next, window, cx);
}

/// Copies the path of the file on screen, if a file is on screen.
fn copy_active_path(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let path = workspace
        .read(cx)
        .active()
        .and_then(Target::path)
        .map(str::to_owned);
    let Some(path) = path else {
        return;
    };
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(path));
    show_toast(window, cx, ToastKind::Ok, "Path copied.");
}

/// Shows the command palette over the window. The body starts with an empty
/// query each time.
pub fn open(workspace: &Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let body = cx.new(|cx| CommandPalette::new(workspace.clone(), window, cx));
    let focus = body.read(cx).input.read(cx).focus_handle(cx);
    ui::open_modal(
        window,
        cx,
        Modal::new("Command palette")
            .size(ModalSize::Search)
            .top()
            .bare()
            .closable(false)
            .focus(focus)
            .body(body),
    );
}

/// The body of the palette.
pub struct CommandPalette {
    workspace: Entity<Workspace>,
    input: Entity<InputState>,
    matches: Vec<Command>,
    index: usize,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl CommandPalette {
    fn new(workspace: Entity<Workspace>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a command…"));
        let subscriptions = vec![cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, input: &Entity<InputState>, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.index = 0;
                    this.matches = matching(&input.read(cx).value());
                    cx.notify();
                }
            },
        )];
        Self {
            workspace,
            input,
            matches: matching(""),
            index: 0,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.matches.len();
        match event.keystroke.key.as_str() {
            key @ ("down" | "up") if count > 0 => {
                self.index = step(self.index, count, key == "down");
                self.scroll
                    .scroll_to_item(self.index, ScrollStrategy::Nearest);
                cx.notify();
            }
            "enter" => self.choose(self.index, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Closes the palette, then runs the command.
    fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&command) = self.matches.get(index) else {
            return;
        };
        ui::close_modal(window, cx);
        command.run(&self.workspace, window, cx);
    }
}

impl Render for CommandPalette {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let row_palette = palette.clone();
        let list = if self.matches.is_empty() {
            empty_results("No command matches.", &palette)
        } else {
            results_box(self.matches.len(), window).child(
                uniform_list(
                    "palette-commands",
                    self.matches.len(),
                    cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
                        let active = this.index;
                        range
                            .filter_map(|index| {
                                this.matches.get(index).map(|&command| {
                                    command_element(
                                        index,
                                        command,
                                        index == active,
                                        &row_palette,
                                        cx,
                                    )
                                })
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            )
        };

        div()
            .id("command-palette")
            .flex()
            .flex_col()
            .min_h_0()
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window: &mut Window, cx| {
                    this.on_key(event, window, cx);
                }),
            )
            .child(finder_head(&self.input, &palette))
            .child(list)
            .child(ui::hint_bar(&["↑↓ Select", "↵ Run", "Esc Close"], cx))
    }
}

/// One row of the palette: the label, and the shortcut at its right end.
fn command_element(
    index: usize,
    command: Command,
    active: bool,
    palette: &Palette,
    cx: &mut Context<CommandPalette>,
) -> Div {
    let hover = palette.bg_hover;
    let mut row = div()
        .id(("palette-command", index))
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(36.))
        .px(px(8.))
        .py(px(4.))
        .rounded(theme::RADIUS)
        .text_size(theme::TEXT_UI)
        .cursor_pointer()
        .when(active, |row| row.bg(hover))
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered {
                this.index = index;
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.choose(index, window, cx);
        }))
        .child(div().min_w_0().truncate().child(command.label()));
    if let Some(shortcut) = command.shortcut() {
        row = row.child(
            div()
                .ml_auto()
                .flex_none()
                .child(ui::shortcut(shortcut, cx)),
        );
    }
    div().h(ROW_PITCH).pb(px(1.)).child(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(commands: &[Command]) -> Vec<&'static str> {
        commands.iter().map(|command| command.label()).collect()
    }

    #[test]
    fn an_empty_query_lists_every_command_in_order() {
        assert_eq!(
            labels(&matching("")),
            [
                "New note",
                "New folder",
                "Open today’s daily note",
                "Toggle left sidebar",
                "Toggle right sidebar",
                "Toggle editing and reading",
                "Open graph view",
                "Search the workspace",
                "Open settings",
                "Re-index workspace",
                "Full re-index",
                "Toggle theme",
                "Close tab",
                "Copy path of the open file",
                "Switch workspace",
                "New workspace",
                "Open folder as workspace",
                "Clone workspace from a server",
            ]
        );
    }

    #[test]
    fn a_query_ranks_the_commands_like_the_web() {
        assert_eq!(
            labels(&matching("tog")),
            [
                "Toggle theme",
                "Toggle left sidebar",
                "Toggle right sidebar",
                "Toggle editing and reading",
            ]
        );
        assert_eq!(
            labels(&matching("idx")),
            ["Re-index workspace", "Full re-index"]
        );
        assert!(matching("qzx").is_empty());
    }

    #[test]
    fn only_three_commands_show_a_shortcut() {
        let shortcuts: Vec<&str> = COMMANDS
            .iter()
            .filter_map(|command| command.shortcut())
            .collect();
        assert_eq!(shortcuts, ["Ctrl+E", "Ctrl+K", "Ctrl+W"]);
    }
}
