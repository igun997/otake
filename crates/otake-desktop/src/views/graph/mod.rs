//! The graph of the workspace: its notes and the links between them. A
//! port of the web's `GraphView.svelte`: the same layout, the same
//! drawing, the same gestures.

mod force;
mod paint;
mod quadtree;
mod scene;
mod stepper;

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    canvas, div, px, AnyWindowHandle, App, AsyncApp, ClickEvent, Context, DispatchPhase, Div,
    Entity, FontWeight, HitboxBehavior, MouseButton, MouseDownEvent, MouseExitEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Subscription, Task,
    WeakEntity, Window,
};

use crate::shell::header::Header;
use crate::theme::{self, ActivePalette as _};
use crate::ui::{self, show_toast, ToastKind};
use crate::workspace::{Changed, Target, Workspace};
use scene::{Layout, Pointer, Scene};
use stepper::{Stepper, FRAME};

/// GPUI reports a wheel notch as three lines. A notch is worth 100 pixels, as in a browser on Windows.
const LINE_PIXELS: f32 = 100.0 / 3.0;
/// The buttons that press, drag and pan the canvas. Only the left one opens a note.
const BUTTONS: [MouseButton; 3] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];

pub struct GraphView {
    workspace: Entity<Workspace>,
    /// Limits the graph to the notes under this folder, when it is one.
    folder: Option<String>,
    /// The window the view is in: errors are toasts over it.
    window: AnyWindowHandle,
    /// Shared with the canvas, which reads it while painting.
    scene: Rc<RefCell<Scene>>,
    /// The layout, stepped by a task off the UI thread.
    stepper: Stepper,
    loading: bool,
    /// The last load found no notes and no links.
    empty: bool,
    /// Counts the loads, so that an old answer does not overwrite a newer one.
    generation: u64,
    /// Whether the view is following the layout frame by frame.
    ticking: bool,
    _ticker: Option<Task<()>>,
    _changes: Subscription,
}

impl GraphView {
    pub fn new(
        workspace: Entity<Workspace>,
        folder: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> GraphView {
        // The web reloads the graph whenever the files of the workspace change.
        let changes = cx.subscribe(&workspace, |this: &mut Self, _, change: &Changed, cx| {
            if *change == Changed::Tree {
                this.load(cx);
            }
        });
        let mut view = GraphView {
            workspace,
            folder,
            window: window.window_handle(),
            scene: Rc::new(RefCell::new(Scene::default())),
            stepper: Stepper::default(),
            loading: true,
            empty: false,
            generation: 0,
            ticking: false,
            _ticker: None,
            _changes: changes,
        };
        view.load(cx);
        view
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().graph(workspace.id())
        };
        let folder = self.folder.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            // The layout of a few thousand notes takes seconds: it runs off the UI thread.
            let laid_out = match answer {
                Ok(graph) => {
                    let empty = graph.nodes.is_empty();
                    let layout = cx
                        .background_spawn(async move { Layout::compute(graph, folder.as_deref()) })
                        .await;
                    Ok((empty, layout))
                }
                Err(error) => Err(error.message),
            };
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match laid_out {
                    Ok((empty, layout)) => {
                        this.empty = empty;
                        this.scene.borrow_mut().install(layout, &this.stepper);
                        this.kick(cx);
                    }
                    Err(message) => this.report(message, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Follows the layout while it moves: each frame, the commands of the
    /// pointer go to the layout, and its positions are drawn.
    fn kick(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        self._ticker = Some(cx.spawn(
            async move |this: WeakEntity<Self>, cx: &mut AsyncApp| loop {
                cx.background_executor().timer(FRAME).await;
                let moving = this.update(cx, |this, cx| {
                    this.send(cx);
                    let moving = this.stepper.running();
                    this.scene
                        .borrow_mut()
                        .show(this.stepper.positions(), moving);
                    if !moving {
                        this.ticking = false;
                    }
                    cx.notify();
                    moving
                });
                if !matches!(moving, Ok(true)) {
                    break;
                }
            },
        ));
    }

    /// Hands the pointer's commands to the layout, starting its task when it rests.
    fn send(&mut self, cx: &mut Context<Self>) {
        let commands = std::mem::take(&mut self.scene.borrow_mut().outbox);
        if commands.is_empty() {
            return;
        }
        if let Some(generation) = self.stepper.send(commands) {
            let stepper = self.stepper.clone();
            let executor = cx.background_executor().clone();
            cx.background_spawn(stepper.run(generation, executor))
                .detach();
        }
        self.kick(cx);
    }

    /// Opens a note. A link to a note that does not exist creates it.
    fn open(&mut self, node: usize, cx: &mut Context<Self>) {
        let (id, title, exists) = {
            let scene = self.scene.borrow();
            let node = &scene.nodes[node];
            (node.id.clone(), node.title.clone(), node.exists)
        };
        if exists {
            self.workspace
                .update(cx, |workspace, cx| workspace.open_path(&id, cx));
        } else {
            self.create_linked_note(&title, cx);
        }
    }

    /// The web's `createLinkedNote`: the target before any `#`, with `.md`
    /// added; an existing note is opened, a missing one is created and opened.
    fn create_linked_note(&mut self, target: &str, cx: &mut Context<Self>) {
        let base = target.split('#').next().unwrap_or_default().trim();
        if base.is_empty() {
            return;
        }
        let path = if base.to_lowercase().ends_with(".md") {
            base.to_owned()
        } else {
            format!("{base}.md")
        };
        if self.workspace.read(cx).entry(&path).is_some() {
            self.workspace
                .update(cx, |workspace, cx| workspace.open_path(&path, cx));
            return;
        }
        let call = {
            let workspace = self.workspace.read(cx);
            workspace.api().create_note(workspace.id(), &path, Some(""))
        };
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let answer = call.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(entry) => this.workspace.update(cx, |workspace, cx| {
                        workspace.load_tree(cx);
                        workspace.open(
                            Target::File {
                                path: entry.path,
                                kind: entry.kind,
                            },
                            cx,
                        );
                    }),
                    Err(error) => this.report(error.message, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Says what went wrong, as an error toast over the window the graph is in.
    fn report(&self, message: impl Into<SharedString>, cx: &mut App) {
        let message = message.into();
        let _ = cx.update_window(self.window, |_, window, cx| {
            show_toast(window, cx, ToastKind::Error, message)
        });
    }

    fn on_press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let position = pair_of(event.position);
        {
            let mut scene = self.scene.borrow_mut();
            let local = scene.local(position);
            scene.press(local);
        }
        self.send(cx);
        cx.notify();
    }

    fn on_hover(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let mut scene = self.scene.borrow_mut();
        let before = scene.hovered;
        let local = scene.local(pair_of(event.position));
        scene.hover(local);
        let changed = scene.hovered != before;
        drop(scene);
        if changed {
            cx.notify();
        }
    }

    fn on_release(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let opened = self.scene.borrow_mut().release();
        self.send(cx);
        if let (Some(node), MouseButton::Left) = (opened, event.button) {
            self.open(node, cx);
        }
        cx.notify();
    }

    fn on_leave(&mut self, _: &MouseExitEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scene.borrow_mut().leave();
        cx.notify();
    }

    fn on_wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        // The web's deltaY is positive when the wheel goes down; GPUI's delta is negative then.
        let delta = -event.delta.pixel_delta(px(LINE_PIXELS)).y;
        let mut scene = self.scene.borrow_mut();
        let local = scene.local(pair_of(event.position));
        scene.zoom(local, f64::from(f32::from(delta)));
        drop(scene);
        cx.notify();
    }

    fn on_reset(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scene.borrow_mut().reset_view();
        cx.notify();
    }
}

/// A window point as the pair the scene works with.
fn pair_of(position: Point<Pixels>) -> (f64, f64) {
    (
        f64::from(f32::from(position.x)),
        f64::from(f32::from(position.y)),
    )
}

/// The loading or empty message over the canvas, at the top left.
fn status(body: impl IntoElement) -> Div {
    div()
        .absolute()
        .left(px(16.))
        .top(px(12.))
        .occlude()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.))
        .child(body)
}

impl Render for GraphView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette().clone();

        let layout_scene = self.scene.clone();
        let paint_scene = self.scene.clone();
        let paint_palette = palette.clone();
        let canvas = canvas(
            move |bounds, window, _| {
                let origin = (
                    f64::from(f32::from(bounds.origin.x)),
                    f64::from(f32::from(bounds.origin.y)),
                );
                let size = (
                    f64::from(f32::from(bounds.size.width)),
                    f64::from(f32::from(bounds.size.height)),
                );
                layout_scene.borrow_mut().layout(origin, size);
                window.insert_hitbox(bounds, HitboxBehavior::Normal)
            },
            move |_, hitbox, window, cx| {
                let scene = paint_scene.borrow();
                paint::set_cursor(&scene, &hitbox, window);
                // A drag that leaves the canvas keeps following the pointer.
                if scene.pointer != Pointer::Idle {
                    let drag_scene = paint_scene.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                        if phase == DispatchPhase::Bubble {
                            let mut scene = drag_scene.borrow_mut();
                            let local = scene.local(pair_of(event.position));
                            scene.drag(local);
                            drop(scene);
                            window.refresh();
                        }
                    });
                }
                paint::paint(&scene, &paint_palette, window, cx);
            },
        )
        .size_full();

        let mut graph = div()
            .id("graph")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(palette.bg)
            .on_mouse_move(cx.listener(Self::on_hover))
            .on_mouse_exit(cx.listener(Self::on_leave))
            .on_scroll(cx.listener(Self::on_wheel));
        for button in BUTTONS {
            graph = graph
                .on_mouse_down(button, cx.listener(Self::on_press))
                .on_mouse_up(button, cx.listener(Self::on_release))
                .on_mouse_up_out(button, cx.listener(Self::on_release));
        }
        graph = graph.child(canvas);

        if self.loading {
            graph = graph.child(status(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(ui::spinner(px(12.), palette.text_muted))
                    .child("Loading graph…"),
            ));
        } else if self.empty {
            graph = graph.child(status(
                div()
                    .text_color(palette.text_muted)
                    .child("No notes or links yet."),
            ));
        }

        let hover = palette.bg_hover;
        let pressed = palette.bg_active;
        graph = graph.child(
            div()
                .id("reset-view")
                .absolute()
                .right(px(12.))
                .bottom(px(12.))
                .occlude()
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(theme::RADIUS)
                .bg(palette.bg_elev)
                .shadow(palette.shadow())
                .text_size(theme::TEXT_UI)
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.text)
                .hover(move |style| style.bg(hover))
                .active(move |style| style.bg(pressed))
                .on_click(cx.listener(Self::on_reset))
                .child("Reset view"),
        );

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(Header::titled("Graph view"))
            .child(graph)
    }
}
