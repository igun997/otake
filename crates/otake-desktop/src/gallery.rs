//! The gallery: every shared part of the UI in each of its states, and the
//! overlays and menus that open from it, for looking at them while working on
//! them. `OTAKE_GALLERY=1` opens it in place of the app (debug builds only).

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable as _,
    FontWeight, SharedString, Window,
};

use crate::api::Waiting;
use crate::assets::IconName;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{
    ask_confirm, ask_text, banner, chip, close_modal, code_block, dialog_actions, empty_note,
    empty_state, field, field_error, field_hint, hairline, hint_bar, icon, icon_button, key_values,
    nav_row, notice, open_modal, row, rows, section_label, section_title, setting, shortcut,
    show_toast, spinner, stack, Button, Checkbox, ConfirmPrompt, Menu, MenuEntry, MenuItem, Modal,
    ModalSize, Opens, Segmented, Select, SelectOption, Switch, TextField, TextPrompt, Textarea,
    ToastKind, Tone,
};

/// The gallery window's root view. It keeps the state of its own controls.
pub struct Gallery {
    // One state per field: the input of a field is bound to its state.
    filled: Entity<InputState>,
    empty: Entity<InputState>,
    search: Entity<InputState>,
    disabled: Entity<InputState>,
    folder: Entity<InputState>,
    server: Entity<InputState>,
    notes: Entity<TextareaState>,
    notes_disabled: Entity<TextareaState>,
    switch: bool,
    checked: bool,
    segment: usize,
    choice: usize,
}

impl Gallery {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Gallery {
        let filled = cx.new(|cx| InputState::new(window, cx).default_value("Product Notes"));
        let empty = cx.new(|cx| InputState::new(window, cx).placeholder("Type a name…"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a file by name…"));
        let disabled = cx.new(|cx| InputState::new(window, cx).default_value("Read only"));
        let folder = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
        let server = cx.new(|cx| InputState::new(window, cx).default_value("localhost:7878"));
        let notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Write a few lines…")
                .rows(4)
        });
        let notes_disabled = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Read only")
                .rows(3)
        });
        Gallery {
            filled,
            empty,
            search,
            disabled,
            folder,
            server,
            notes,
            notes_disabled,
            switch: true,
            checked: false,
            segment: 1,
            choice: 0,
        }
    }
}

fn segmented_options(labels: &[&str]) -> Vec<SharedString> {
    labels
        .iter()
        .map(|label| SharedString::from(*label))
        .collect()
}

/// A short action that shows what it was: the same toast for every row of a demo.
fn say(text: &'static str) -> impl Fn(&mut Window, &mut App) + 'static {
    move |window, cx| show_toast(window, cx, ToastKind::Info, text)
}

fn caption(text: &'static str, cx: &App) -> Div {
    div()
        .text_size(theme::TEXT_SMALL)
        .text_color(cx.palette().text_muted)
        .child(text)
}

/// A group of the gallery: a title over its parts, with the parts in a column.
fn section(title: &'static str, cx: &App, parts: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .w_full()
        .child(section_title(title, cx))
        .children(parts)
}

/// Parts side by side, wrapping, with the same gap as the web UI's button rows.
fn line(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .children(children)
        .into_any_element()
}

/// A labelled cell of a grid of parts.
fn cell(label: &'static str, part: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .min_w(px(180.))
        .child(caption(label, cx))
        .child(part)
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        let weak = cx.weak_entity();

        let buttons = section(
            "Buttons",
            cx,
            vec![
                line(vec![
                    Button::new("b-default").label("Default").into_any_element(),
                    Button::new("b-primary")
                        .label("Primary")
                        .primary()
                        .into_any_element(),
                    Button::new("b-danger")
                        .label("Danger")
                        .danger()
                        .into_any_element(),
                    Button::new("b-ghost")
                        .label("Ghost")
                        .ghost()
                        .into_any_element(),
                ]),
                line(vec![
                    Button::new("s-default")
                        .label("Default")
                        .small()
                        .into_any_element(),
                    Button::new("s-primary")
                        .label("Primary")
                        .small()
                        .primary()
                        .into_any_element(),
                    Button::new("s-danger")
                        .label("Danger")
                        .small()
                        .danger()
                        .into_any_element(),
                    Button::new("s-ghost")
                        .label("Ghost")
                        .small()
                        .ghost()
                        .into_any_element(),
                ]),
                line(vec![
                    Button::new("d-default")
                        .label("Disabled")
                        .disabled(true)
                        .into_any_element(),
                    Button::new("d-primary")
                        .label("Disabled")
                        .primary()
                        .disabled(true)
                        .into_any_element(),
                    Button::new("busy")
                        .label("Saving")
                        .primary()
                        .busy(true)
                        .into_any_element(),
                    Button::new("icon")
                        .label("New note")
                        .icon(IconName::SquarePen)
                        .on_click(say("New note"))
                        .into_any_element(),
                    Button::new("icon-d")
                        .label("Delete")
                        .icon(IconName::Trash)
                        .danger()
                        .small()
                        .into_any_element(),
                ]),
                line(vec![
                    icon_button("ib-settings", IconName::Settings, "Settings", px(28.), cx)
                        .into_any_element(),
                    icon_button("ib-search", IconName::Search, "Search", px(28.), cx)
                        .into_any_element(),
                    icon_button("ib-copy", IconName::Copy, "Copy path", px(24.), cx)
                        .into_any_element(),
                    icon_button("ib-trash", IconName::Trash, "Delete", px(28.), cx)
                        .into_any_element(),
                ]),
            ],
        );

        let fields = section(
            "Text fields",
            cx,
            vec![
                line(vec![
                    cell("Filled", TextField::new(&self.filled), cx)
                        .w(px(260.))
                        .into_any_element(),
                    cell("Empty", TextField::new(&self.empty), cx)
                        .w(px(260.))
                        .into_any_element(),
                    cell(
                        "With icon",
                        TextField::new(&self.search).icon(IconName::Search),
                        cx,
                    )
                    .w(px(260.))
                    .into_any_element(),
                    cell(
                        "Disabled",
                        TextField::new(&self.disabled).disabled(true),
                        cx,
                    )
                    .w(px(260.))
                    .into_any_element(),
                ]),
                line(vec![
                    cell("Textarea", Textarea::new(&self.notes), cx)
                        .w(px(520.))
                        .into_any_element(),
                    cell(
                        "Textarea, disabled",
                        Textarea::new(&self.notes_disabled).disabled(true),
                        cx,
                    )
                    .w(px(320.))
                    .into_any_element(),
                ]),
            ],
        );

        let select_options = |current: usize| {
            ["Knowledge engine", "Media", "Speech to text"]
                .into_iter()
                .enumerate()
                .map(|(index, label)| {
                    let weak = weak.clone();
                    SelectOption::new(label, index == current, move |_, cx| {
                        weak.update(cx, |this, cx| {
                            this.choice = index;
                            cx.notify();
                        })
                        .ok();
                    })
                })
                .collect::<Vec<_>>()
        };
        let controls = section(
            "Choices",
            cx,
            vec![
                line(vec![
                    cell(
                        "Select",
                        div().w(px(260.)).child(Select::new(
                            "select",
                            ["Knowledge engine", "Media", "Speech to text"][self.choice],
                            select_options(self.choice),
                        )),
                        cx,
                    )
                    .into_any_element(),
                    cell(
                        "Select, disabled",
                        div()
                            .w(px(260.))
                            .child(Select::new("select-d", "Media", Vec::new()).disabled(true)),
                        cx,
                    )
                    .into_any_element(),
                ]),
                line(vec![
                    {
                        let weak = weak.clone();
                        cell(
                            "Switch",
                            Switch::new("switch", self.switch).on_change(move |on, _, cx| {
                                weak.update(cx, |this, cx| {
                                    this.switch = on;
                                    cx.notify();
                                })
                                .ok();
                            }),
                            cx,
                        )
                        .into_any_element()
                    },
                    cell("Switch, off", Switch::new("switch-off", false), cx).into_any_element(),
                    cell(
                        "Switch, disabled",
                        Switch::new("switch-d", true).disabled(true),
                        cx,
                    )
                    .into_any_element(),
                ]),
                line(vec![
                    {
                        let weak = weak.clone();
                        cell(
                            "Checkbox",
                            Checkbox::new("check", self.checked)
                                .label("Show hidden files")
                                .on_change(move |on, _, cx| {
                                    weak.update(cx, |this, cx| {
                                        this.checked = on;
                                        cx.notify();
                                    })
                                    .ok();
                                }),
                            cx,
                        )
                        .into_any_element()
                    },
                    cell(
                        "Checkbox, disabled",
                        Checkbox::new("check-d", true)
                            .label("Locked")
                            .disabled(true),
                        cx,
                    )
                    .into_any_element(),
                ]),
                line(vec![
                    {
                        let weak = weak.clone();
                        cell(
                            "Segmented",
                            Segmented::new(
                                "segmented",
                                segmented_options(&["System", "Light", "Dark"]),
                                self.segment,
                            )
                            .on_change(move |index, _, cx| {
                                weak.update(cx, |this, cx| {
                                    this.segment = index;
                                    cx.notify();
                                })
                                .ok();
                            }),
                            cx,
                        )
                        .into_any_element()
                    },
                    cell(
                        "Segmented, disabled",
                        Segmented::new("segmented-d", segmented_options(&["Off", "On"]), 1)
                            .disabled(true),
                        cx,
                    )
                    .into_any_element(),
                ]),
            ],
        );

        let forms = section(
            "Forms and settings",
            cx,
            vec![
                field("Folder name", TextField::new(&self.folder), cx)
                    .child(field_hint("Letters, numbers and spaces.", cx))
                    .w(px(360.))
                    .into_any_element(),
                field("Server address", TextField::new(&self.server), cx)
                    .child(field_error("This address does not answer.", cx))
                    .w(px(360.))
                    .into_any_element(),
                div()
                    .w(px(640.))
                    .child(setting(
                        "Show hidden files",
                        "Files and folders whose names start with a dot.",
                        Switch::new("setting-switch", true),
                        cx,
                    ))
                    .into_any_element(),
                rows(cx)
                    .child(
                        row(cx)
                            .child("Knowledge engine")
                            .child(div().flex_1())
                            .child(chip("Ready", Tone::Ok, cx)),
                    )
                    .child(row(cx).child("Media").child(div().flex_1()).child(chip(
                        "Not set",
                        Tone::Neutral,
                        cx,
                    )))
                    .w(px(640.))
                    .into_any_element(),
                key_values(
                    &[
                        ("Version", "0.3.0".into()),
                        ("Workspace", "Product Notes".into()),
                        ("Path", "/home/you/Notes/Product Notes".into()),
                    ],
                    cx,
                )
                .w(px(640.))
                .into_any_element(),
                code_block(Some("Terminal".into()), None, "otake serve --port 7878", cx)
                    .w(px(640.))
                    .into_any_element(),
            ],
        );

        let lists = section(
            "Sidebar rows and lists",
            cx,
            vec![
                div()
                    .w(px(240.))
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .bg(palette.bg_sidebar)
                    .child(section_label("Workspace", cx))
                    .child(nav_row("nav-today", IconName::CalendarDays, "Today", cx))
                    .child(nav_row("nav-graph", IconName::Network, "Graph", cx))
                    .child(hairline(cx).my(px(6.)))
                    .child(
                        nav_row("nav-notes", IconName::FileText, "Product Notes", cx)
                            .bg(palette.bg_active),
                    )
                    .into_any_element(),
                caption("Hover a row to see its background.", cx).into_any_element(),
            ],
        );

        let status = section(
            "Status",
            cx,
            vec![
                line(vec![
                    chip("Neutral", Tone::Neutral, cx).into_any_element(),
                    chip("Accent", Tone::Accent, cx).into_any_element(),
                    chip("Ready", Tone::Ok, cx).into_any_element(),
                    chip("Warning", Tone::Warn, cx).into_any_element(),
                    chip("Failed", Tone::Danger, cx).into_any_element(),
                ]),
                notice(
                    "A plain note about what the next step is.",
                    Tone::Neutral,
                    None,
                    cx,
                )
                .w(px(640.))
                .into_any_element(),
                notice(
                    "The sync finished.",
                    Tone::Ok,
                    Some(IconName::CircleCheck),
                    cx,
                )
                .w(px(640.))
                .into_any_element(),
                notice(
                    "The model is still loading.",
                    Tone::Warn,
                    Some(IconName::TriangleAlert),
                    cx,
                )
                .w(px(640.))
                .into_any_element(),
                notice(
                    "The file could not be saved.",
                    Tone::Danger,
                    Some(IconName::CircleX),
                    cx,
                )
                .w(px(640.))
                .into_any_element(),
                banner(Tone::Warn, cx)
                    .child(div().flex_1().child("This workspace is read only."))
                    .child(Button::new("b-banner").label("Reconnect").small())
                    .into_any_element(),
                banner(Tone::Danger, cx)
                    .child(div().flex_1().child("The server stopped answering."))
                    .child(Button::new("b-banner2").label("Retry").small())
                    .into_any_element(),
                line(vec![
                    spinner(px(12.), palette.accent).into_any_element(),
                    caption("Waiting for the server…", cx).into_any_element(),
                ]),
                hint_bar(&["↑↓ Select", "↵ Open", "Esc Close"], cx)
                    .w(px(640.))
                    .into_any_element(),
                line(vec![
                    shortcut("Ctrl+K", cx).into_any_element(),
                    shortcut("Ctrl+Shift+C", cx).into_any_element(),
                ]),
                empty_state(
                    IconName::Folder,
                    "No notes yet",
                    "Create a note to start writing. It is saved in this workspace.",
                    cx,
                )
                .w(px(640.))
                .border_1()
                .border_color(palette.border)
                .rounded(theme::RADIUS)
                .into_any_element(),
                empty_note("Nothing in this folder.", cx)
                    .w(px(320.))
                    .into_any_element(),
            ],
        );

        let menus = section(
            "Menus",
            cx,
            vec![
                line(vec![
                    Menu::new("more-menu")
                        .trigger(
                            Button::new("more-button")
                                .label("More")
                                .icon(IconName::Ellipsis)
                                .ghost(),
                        )
                        .items(|_, _| file_menu())
                        .into_any_element(),
                    Menu::new("context-menu")
                        .opens(Opens::AtPointer)
                        .trigger(
                            div()
                                .w(px(240.))
                                .h(px(30.))
                                .px(px(8.))
                                .rounded(theme::RADIUS)
                                .flex()
                                .items_center()
                                .bg(palette.bg_hover)
                                .child("Right-click here: a context menu"),
                        )
                        .items(|_, _| file_menu())
                        .into_any_element(),
                ]),
                line(vec![
                    Menu::new("menu-plain")
                        .trigger(Button::new("menu-plain-button").label("Plain rows"))
                        .items(|_, _| {
                            vec![
                                MenuItem::new("Open", say("Open")).into(),
                                MenuItem::new("Open in a new tab", say("Open in a new tab")).into(),
                                MenuEntry::Separator,
                                MenuItem::new("Rename…", say("Rename")).into(),
                            ]
                        })
                        .into_any_element(),
                    Menu::new("menu-disabled")
                        .trigger(
                            Button::new("menu-disabled-button")
                                .label("Disabled trigger")
                                .disabled(true),
                        )
                        .disabled(true)
                        .items(|_, _| Vec::new())
                        .into_any_element(),
                ]),
            ],
        );

        let overlays = section(
            "Dialogs, prompts and toasts",
            cx,
            vec![
                line(vec![
                    Button::new("open-small")
                        .label("Small dialog")
                        .on_click(|window, cx| {
                            let body = cx.new(|cx| DemoBody::new(Demo::Message, window, cx));
                            open_modal(
                                window,
                                cx,
                                Modal::new("Delete this note?")
                                    .size(ModalSize::Small)
                                    .body(body),
                            );
                        })
                        .into_any_element(),
                    Button::new("open-form")
                        .label("Form dialog")
                        .on_click(|window, cx| {
                            let body = cx.new(|cx| DemoBody::new(Demo::Form, window, cx));
                            let focus = body.read(cx).focus.clone();
                            let modal = Modal::new("New folder").body(body);
                            open_modal(
                                window,
                                cx,
                                match focus {
                                    Some(focus) => modal.focus(focus),
                                    None => modal,
                                },
                            );
                        })
                        .into_any_element(),
                    Button::new("open-settings")
                        .label("Settings")
                        .on_click(|window, cx| {
                            let body = cx.new(|cx| DemoBody::new(Demo::Settings, window, cx));
                            open_modal(
                                window,
                                cx,
                                Modal::new("Settings")
                                    .size(ModalSize::Settings)
                                    .bare()
                                    .body(body),
                            );
                        })
                        .into_any_element(),
                    Button::new("open-large")
                        .label("Large dialog")
                        .on_click(|window, cx| {
                            let body = cx.new(|cx| DemoBody::new(Demo::Form, window, cx));
                            open_modal(
                                window,
                                cx,
                                Modal::new("Large dialog").size(ModalSize::Large).body(body),
                            );
                        })
                        .into_any_element(),
                    Button::new("open-long")
                        .label("Long dialog")
                        .on_click(|window, cx| {
                            let body = cx.new(|cx| DemoBody::new(Demo::Long, window, cx));
                            open_modal(window, cx, Modal::new("Terms of use").body(body));
                        })
                        .into_any_element(),
                    Button::new("open-finder")
                        .label("Finder")
                        .on_click(|window, cx| {
                            let body = cx.new(|cx| DemoBody::new(Demo::Finder, window, cx));
                            let focus = body.read(cx).focus.clone();
                            let modal = Modal::new("Quick switcher")
                                .size(ModalSize::Search)
                                .top()
                                .bare()
                                .closable(false)
                                .body(body);
                            open_modal(
                                window,
                                cx,
                                match focus {
                                    Some(focus) => modal.focus(focus),
                                    None => modal,
                                },
                            );
                        })
                        .into_any_element(),
                ]),
                line(vec![
                    Button::new("ask-text")
                        .label("Text prompt")
                        .on_click(|window, cx| {
                            let answer = ask_text(
                                window,
                                cx,
                                TextPrompt::new("New folder", "Folder name").ok("Create"),
                            );
                            window
                                .spawn(cx, async move |cx| {
                                    if let Ok(text) = answer.await {
                                        cx.update(|window, cx| {
                                            show_toast(
                                                window,
                                                cx,
                                                ToastKind::Ok,
                                                format!("Answer: {text}"),
                                            );
                                        })
                                        .ok();
                                    }
                                })
                                .detach();
                        })
                        .into_any_element(),
                    Button::new("ask-text-value")
                        .label("Text prompt with value")
                        .on_click(|window, cx| {
                            let answer = ask_text(
                                window,
                                cx,
                                TextPrompt::new("Rename", "Name")
                                    .value("Product Notes")
                                    .ok("Rename"),
                            );
                            window
                                .spawn(cx, async move |cx| {
                                    if let Ok(text) = answer.await {
                                        cx.update(|window, cx| {
                                            show_toast(
                                                window,
                                                cx,
                                                ToastKind::Ok,
                                                format!("Renamed to {text}"),
                                            );
                                        })
                                        .ok();
                                    }
                                })
                                .detach();
                        })
                        .into_any_element(),
                    Button::new("ask-confirm")
                        .label("Confirm prompt")
                        .danger()
                        .on_click(|window, cx| {
                            let answer = ask_confirm(
                                window,
                                cx,
                                ConfirmPrompt::new(
                                    "Delete this note?",
                                    "The note moves to the trash. You can restore it for 30 days.",
                                )
                                .ok("Delete")
                                .danger(),
                            );
                            window
                                .spawn(cx, async move |cx| {
                                    let yes = answer.await.unwrap_or(false);
                                    cx.update(|window, cx| {
                                        let text = if yes { "Deleted." } else { "Kept." };
                                        show_toast(window, cx, ToastKind::Info, text);
                                    })
                                    .ok();
                                })
                                .detach();
                        })
                        .into_any_element(),
                ]),
                line(vec![
                    Button::new("toast-info")
                        .label("Toast: info")
                        .on_click(|window, cx| {
                            show_toast(window, cx, ToastKind::Info, "Re-index started.");
                        })
                        .into_any_element(),
                    Button::new("toast-ok")
                        .label("Toast: saved")
                        .on_click(|window, cx| {
                            show_toast(window, cx, ToastKind::Ok, "Settings saved.");
                        })
                        .into_any_element(),
                    Button::new("toast-error")
                        .label("Toast: error")
                        .on_click(|window, cx| {
                            show_toast(
                                window,
                                cx,
                                ToastKind::Error,
                                "The server could not be reached. Check the address and try again.",
                            );
                        })
                        .into_any_element(),
                ]),
            ],
        );

        div()
            .id("gallery")
            .size_full()
            .overflow_y_scrollbar()
            .bg(palette.bg)
            .text_color(palette.text)
            .font_family(theme::FONT_UI)
            .text_size(theme::TEXT_UI)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(32.))
                    .w_full()
                    .max_w(px(900.))
                    .p(px(32.))
                    .child(buttons)
                    .child(fields)
                    .child(controls)
                    .child(lists)
                    .child(forms)
                    .child(status)
                    .child(menus)
                    .child(overlays)
                    .children(agent_sections(cx)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .px(px(16.))
                    .pb(px(16.))
                    .child(
                        Menu::new("context-corner")
                            .opens(Opens::AtPointer)
                            .trigger(
                                div()
                                    .w(px(260.))
                                    .h(px(32.))
                                    .px(px(8.))
                                    .rounded(theme::RADIUS)
                                    .flex()
                                    .items_center()
                                    .bg(palette.bg_hover)
                                    .child("Right-click here: the window's corner"),
                            )
                            .items(|_, _| file_menu()),
                    ),
            )
    }
}

/// The rows of a file's menu: icons, shortcuts, a checked row, a disabled
/// row and a danger row, with separators between the groups.
fn file_menu() -> Vec<MenuEntry> {
    vec![
        MenuItem::new("New note here", say("New note here"))
            .icon(IconName::FilePlus)
            .into(),
        MenuItem::new("New folder here", say("New folder here"))
            .icon(IconName::FolderPlus)
            .into(),
        MenuEntry::Separator,
        MenuItem::new("Rename…", say("Rename"))
            .icon(IconName::PenLine)
            .shortcut("F2")
            .into(),
        MenuItem::new("Copy path", say("Copy path"))
            .icon(IconName::Copy)
            .shortcut("Ctrl+Shift+C")
            .into(),
        MenuItem::new("Show hidden files", say("Show hidden files"))
            .checked(true)
            .into(),
        MenuItem::new("Export", say("Export"))
            .icon(IconName::Download)
            .disabled(true)
            .into(),
        MenuEntry::Separator,
        MenuItem::new("Delete…", say("Delete"))
            .icon(IconName::Trash)
            .danger()
            .into(),
    ]
}

/// Asks before the form is closed: a prompt over the dialog, which stacks above it.
fn ask_discard(window: &mut Window, cx: &mut App) {
    let answer = ask_confirm(
        window,
        cx,
        ConfirmPrompt::new("Discard the folder?", "The name you typed is not created.")
            .ok("Discard")
            .danger(),
    );
    window
        .spawn(cx, async move |cx| {
            let discarded = answer.await.unwrap_or(false);
            cx.update(|window, cx| {
                let text = if discarded { "Discarded." } else { "Kept." };
                show_toast(window, cx, ToastKind::Info, text);
            })
            .ok();
        })
        .detach();
}

/// What a demo body shows.
#[derive(Clone, Copy)]
enum Demo {
    Message,
    Form,
    Settings,
    Finder,
    Long,
}

/// A body for the demo modals: its own state (a field, the chosen section) and
/// its own buttons.
struct DemoBody {
    kind: Demo,
    input: Entity<InputState>,
    focus: Option<FocusHandle>,
    section: usize,
}

impl DemoBody {
    fn new(kind: Demo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Folder name"));
        let focus = match kind {
            Demo::Form | Demo::Finder => Some(input.read(cx).focus_handle(cx).clone()),
            Demo::Message | Demo::Settings | Demo::Long => None,
        };
        Self {
            kind,
            input,
            focus,
            section: 0,
        }
    }
}

impl Render for DemoBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();
        match self.kind {
            Demo::Message => stack()
                .child(caption(
                    "This note moves to the trash. You can restore it for 30 days.",
                    cx,
                ))
                .child(
                    dialog_actions()
                        .child(
                            Button::new("m-cancel")
                                .label("Cancel")
                                .on_click(close_modal),
                        )
                        .child(
                            Button::new("m-delete")
                                .label("Delete")
                                .danger()
                                .on_click(close_modal),
                        ),
                )
                .into_any_element(),
            Demo::Form => stack()
                .child(field("Folder name", TextField::new(&self.input), cx))
                .child(field_hint("Letters, numbers and spaces.", cx))
                .child(
                    div().flex().child(
                        Button::new("f-ask")
                            .label("Ask first")
                            .ghost()
                            .on_click(ask_discard),
                    ),
                )
                .child(
                    dialog_actions()
                        .child(
                            Button::new("f-cancel")
                                .label("Cancel")
                                .on_click(close_modal),
                        )
                        .child(
                            Button::new("f-create")
                                .label("Create")
                                .primary()
                                .on_click(close_modal),
                        ),
                )
                .into_any_element(),
            Demo::Long => stack()
                .children((1..=40).map(|n| {
                    div()
                        .text_size(theme::TEXT_UI)
                        .line_height(px(21.))
                        .child(format!(
                            "Paragraph {n}. A long dialog scrolls inside its own card, while the title and the close button stay where they are."
                        ))
                }))
                .child(
                    dialog_actions().child(
                        Button::new("l-close")
                            .label("Close")
                            .primary()
                            .on_click(close_modal),
                    ),
                )
                .into_any_element(),
            Demo::Finder => {
                let items = [
                    ("Product Notes", "Product Notes.md", IconName::FileText),
                    ("Roadmap", "Plans/Roadmap.md", IconName::FileText),
                    (
                        "Meeting 2026-11-03",
                        "Meetings/Meeting 2026-11-03.md",
                        IconName::FileText,
                    ),
                    ("Brand", "Brand", IconName::Folder),
                ];
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .h(px(48.))
                            .px(px(16.))
                            .border_b_1()
                            .border_color(palette.border)
                            .child(icon(IconName::Search, px(18.), palette.icon))
                            .child(
                                div().flex_1().child(
                                    gpui_kit::component::input::Input::new(&self.input)
                                        .appearance(false)
                                        .flex_1(),
                                ),
                            ),
                    )
                    .child(
                        div().flex().flex_col().gap(px(1.)).p(px(4.)).children(
                            items
                                .into_iter()
                                .enumerate()
                                .map(|(index, (label, detail, glyph))| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .min_h(px(36.))
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded(theme::RADIUS)
                                        .text_size(theme::TEXT_UI)
                                        .when(index == 0, |row| row.bg(palette.bg_hover))
                                        .child(icon(glyph, px(16.), palette.icon))
                                        .child(div().min_w_0().truncate().child(label))
                                        .child(
                                            div()
                                                .ml_auto()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(theme::TEXT_SMALL)
                                                .text_color(palette.text_muted)
                                                .child(detail),
                                        )
                                }),
                        ),
                    )
                    .child(hint_bar(&["↑↓ Select", "↵ Open", "Esc Close"], cx))
                    .into_any_element()
            }
            Demo::Settings => {
                let groups: [(&str, [&str; 3]); 2] = [
                    ("Workspace", ["Knowledge engine", "Media", "Sync"]),
                    ("This Otake", ["Access tokens", "Servers", "Appearance"]),
                ];
                let mut nav = div()
                    .id("settings-nav")
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .w(px(240.))
                    .flex_none()
                    .p(px(12.))
                    .bg(palette.bg_sidebar)
                    .overflow_y_scrollbar();
                let mut index = 0;
                for (group, items) in groups {
                    nav = nav.child(
                        div()
                            .h(px(30.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .text_size(theme::TEXT_SMALL)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.text_faint)
                            .when(index > 0, |g| g.mt(px(12.)))
                            .child(group),
                    );
                    for label in items {
                        let current = index;
                        let selected = self.section == current;
                        nav = nav.child(
                            div()
                                .id(("nav", current))
                                .flex()
                                .items_center()
                                .h(px(28.))
                                .px(px(10.))
                                .rounded(theme::RADIUS)
                                .text_size(theme::TEXT_UI)
                                .font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                .text_color(if selected { palette.text } else { palette.text_sidebar })
                                .when(selected, |item| item.bg(palette.bg_active))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                                    this.section = current;
                                    cx.notify();
                                }))
                                .child(label),
                        );
                        index += 1;
                    }
                }
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(nav)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .bg(palette.bg_modal)
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .px(px(60.))
                                    .pt(px(36.))
                                    .pb(px(32.))
                                    .id("settings-pane")
                                    .overflow_y_scrollbar()
                                    .child(
                                        stack()
                                            .child(section_title("Appearance", cx))
                                            .child(setting(
                                                "Theme",
                                                "Follows the system, which is light right now.",
                                                Segmented::new(
                                                    "settings-theme",
                                                    segmented_options(&["System", "Light", "Dark"]),
                                                    0,
                                                ),
                                                cx,
                                            ))
                                            .child(setting(
                                                "Show hidden files",
                                                "Files and folders whose names start with a dot.",
                                                Switch::new("settings-hidden", false),
                                                cx,
                                            ))
                                            .child(setting(
                                                "Search",
                                                "Find words in the notes, and by meaning when the engine supports it.",
                                                Checkbox::new("settings-search", true).label("By meaning"),
                                                cx,
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(8.))
                                    .px(px(60.))
                                    .py(px(12.))
                                    .border_t_1()
                                    .border_color(palette.border)
                                    .child(Button::new("set-cancel").label("Cancel").on_click(close_modal))
                                    .child(Button::new("set-save").label("Save").primary().disabled(true)),
                            ),
                    )
                    .into_any_element()
            }
        }
    }
}

/// A run of the agent as the server answers it, for the sample parts below.
fn sample_run(value: serde_json::Value) -> crate::api::Run {
    serde_json::from_value(value).expect("a sample run is a run")
}

/// The home screen's parts, the agent's room and a job on a file, from sample data: a
/// band with its figures, a pinned view, what waits, what changed; a running run with steps, a
/// done run with every block and a plan, a plan mid-apply with one failed row, and the
/// states of the room and of a job.
fn agent_sections(cx: &App) -> Vec<AnyElement> {
    use crate::ui::agent::{self as parts, Arrivals, Handlers};
    use crate::views::home::{self, WaitingAct};

    let palette = cx.palette().clone();
    let handlers = Handlers::inert();
    let view = sample_run(serde_json::json!({
        "id": "view", "ask": "Open action items", "scope": "", "by": null, "started": 0,
        "state": "done", "steps": ["Listing 14 items"], "title": "Open action items",
        "blocks": [
            {"type": "stats", "items": [
                {"label": "Open", "value": "9", "note": "of 14"},
                {"label": "No owner", "value": "4"},
                {"label": "No due date", "value": "7"}]},
            {"type": "bars", "title": "Open, by owner", "rows": [
                {"label": "Deni Akbar", "value": 4}, {"label": "Not stated", "value": 4},
                {"label": "Adinda Ariesanti", "value": 1}]},
            {"type": "table", "title": "Next up", "columns": ["No", "Action", "Owner"],
                "rows": [["A-04", "Discuss the Epicor documentation needs", "Deni Akbar"],
                         ["A-07", "Complete the custom grouping", "Adinda Ariesanti"]]},
            {"type": "sources", "items": [{"title": "Kickoff minutes", "path": "Meetings/kickoff.md"}]}
        ],
        "plan": [{"verb": "Move", "what": "Meetings/kickoff.md", "to": "Projects/", "why": "Its recording lives there", "state": "proposed"}],
        "applying": false, "error": null, "pinned": true
    }));
    let running = sample_run(serde_json::json!({
        "id": "running", "ask": "Tidy this workspace", "scope": "Projects", "by": null, "started": 0,
        "state": "running",
        "steps": ["Listing 148 files in 4 folders", "Looking for strays and empty folders"],
        "title": "", "blocks": [], "plan": [], "applying": false, "error": null, "pinned": false
    }));
    let applying = sample_run(serde_json::json!({
        "id": "applying", "ask": "Clean up the minutes", "scope": "", "by": null, "started": 0,
        "state": "done", "steps": ["Looking for strays"], "title": "Four changes proposed",
        "blocks": [{"type": "text", "text": "Three moves and one rename would tidy the folder."}],
        "plan": [
            {"verb": "Move", "what": "Meetings/iet-fwnu.md", "to": "Prismatech/Meetings/", "why": "Its recording lives there", "state": "done"},
            {"verb": "Remove", "what": "Prismatech/MoM/", "why": "Empty folder", "state": "failed", "error": "The folder is not empty any more."},
            {"verb": "Rename", "what": "Untitled 3.md", "to": "Catatan wawancara.md", "why": "Named after its first heading", "state": "proposed"}
        ],
        "applying": true, "error": null, "pinned": false
    }));
    let figures = [
        ("Action items".to_owned(), Some(9)),
        ("Spellings to check".to_owned(), Some(7)),
        ("Not transcribed".to_owned(), Some(1)),
    ];
    let waiting: Vec<Waiting> = serde_json::from_value(serde_json::json!([
        {"title": "7 spellings to check", "path": "Meetings/iet-fwnu.mp4", "act": "review"},
        {"title": "Not transcribed", "path": "Meetings/wawancara.m4a", "act": "transcribe"}
    ]))
    .expect("sample waiting rows");
    let revisions: Vec<crate::api::Revision> = serde_json::from_value(serde_json::json!([
        {"id": "1", "time": 0, "action": "edited", "by": {"name": "Indra Gunanda"}, "text": true, "path": "Functional spec.md"},
        {"id": "2", "time": 0, "action": "created", "by": null, "text": false, "path": "Meetings/minutes.md"}
    ]))
    .expect("sample revisions");
    let act: WaitingAct = std::rc::Rc::new(|_, _, _| {});

    let mut band = home::band(&palette).child(
        div()
            .text_size(theme::TEXT_SMALL)
            .text_color(palette.on_band_muted)
            .child("Wednesday, December 9 · Talenta"),
    );
    band = band.child(
        div()
            .mt(px(6.))
            .text_size(theme::TEXT_TITLE)
            .font_weight(FontWeight::SEMIBOLD)
            .child("Good evening"),
    );
    band = band.child(div().mt(px(20.)).child(home::figures(&figures, &palette)));

    let home_part = section(
        "Home",
        cx,
        vec![
            band.into_any_element(),
            parts::card(&view, &[], false, &handlers, &Arrivals::default(), cx).into_any_element(),
            home::waiting_card(&waiting, &palette, act).into_any_element(),
            home::card(&palette)
                .child(home::heading("Since yesterday", &palette))
                .child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .flex_col()
                        .child(home::revision_row(0, &revisions[0], &palette))
                        .child(home::revision_row(1, &revisions[1], &palette)),
                )
                .into_any_element(),
        ],
    );

    let composer = |id: &'static str, busy: bool| {
        let card = div()
            .w_full()
            .px(px(16.))
            .py(px(10.))
            .rounded(px(22.))
            .bg(palette.bg)
            .border_1()
            .border_color(palette.border)
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .text_size(theme::TEXT_UI)
                    .text_color(palette.text_faint)
                    .child("Ask, or tell Otake what to do"),
            )
            .child(parts::send_button(id, busy, false, &palette, |_, _| {}));
        parts::busy_ring(id, div().w_full(), card, px(22.), busy, false)
    };
    let room = section(
        "The agent's conversation",
        cx,
        vec![
            composer("composer-idle", false),
            composer("composer-busy", true),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(parts::ask_bubble(&running.ask, &running.scope, &palette))
                .child(parts::steps(&running, &Arrivals::default(), &palette))
                .into_any_element(),
            parts::steps_fold(&view, false, &Arrivals::default(), &palette, |_, _| {})
                .into_any_element(),
            parts::steps_fold(&applying, true, &Arrivals::default(), &palette, |_, _| {})
                .into_any_element(),
            parts::card(&view, &[true], true, &handlers, &Arrivals::default(), cx)
                .into_any_element(),
            parts::card(
                &applying,
                &[true, true, true],
                true,
                &handlers,
                &Arrivals::default(),
                cx,
            )
            .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child("No chat model is set up.")
                .child(
                    Button::new("sample-model")
                        .label("Open chat model settings")
                        .ghost(),
                )
                .into_any_element(),
        ],
    );

    let job = section(
        "A job on a file",
        cx,
        vec![
            parts::job(
                "iet-fwnu.mp4",
                Some(40),
                &[
                    "Watching the video".to_owned(),
                    "Listening".to_owned(),
                    "Telling the speakers apart".to_owned(),
                    "Checking the spelling".to_owned(),
                ],
                Some(1),
                &palette,
            )
            .into_any_element(),
            parts::job(
                "scan.pdf",
                None,
                &["Reading the text".to_owned()],
                Some(0),
                &palette,
            )
            .into_any_element(),
        ],
    );

    vec![
        home_part.into_any_element(),
        room.into_any_element(),
        job.into_any_element(),
    ]
}
