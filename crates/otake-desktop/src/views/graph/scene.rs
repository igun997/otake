//! What the graph view shows and how it reacts: the notes and links, the
//! layout, the zoom and pan, and what the pointer is doing. Pure state
//! and geometry; the canvas draws it and the view feeds it events.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::{Hsla, ShapedLine, SharedString};

use super::force::Simulation;
use super::stepper::{Command, Stepper};
use crate::api::{Graph, GraphEdge, GraphNode, Kind};

pub const MIN_ZOOM: f64 = 0.2;
pub const MAX_ZOOM: f64 = 4.0;
/// Space kept around the graph when it is fitted to the view.
pub const FIT_PADDING: f64 = 60.0;
/// Room kept right of the graph for the label of its rightmost node.
pub const LABEL_ROOM: f64 = 150.0;
/// A few notes are not blown up to fill the view.
pub const MAX_FIT_ZOOM: f64 = 1.5;
/// Ticks run before the first frame, so the first view already has the layout.
pub const SETTLE_TICKS: usize = 300;
/// Energy a drag holds the layout at.
const DRAG_ENERGY: f64 = 0.3;
/// A press on a note that moves less than this (in pointer events) opens it.
const CLICK_TRAVEL: f64 = 4.0;
/// Extra reach of the pointer around a note, in screen pixels.
const HIT_SLOP: f64 = 4.0;
/// The gap a node keeps from the others, beyond its radius.
const COLLIDE_GAP: f64 = 14.0;
/// Zoom factor per wheel pixel: `exp(-delta * ZOOM_PER_PIXEL)`.
const ZOOM_PER_PIXEL: f64 = 0.0015;

/// A note, or a file or a link target that is not one.
pub struct NodeInfo {
    pub id: String,
    pub title: SharedString,
    pub note: bool,
    /// False for a link to a note that does not exist yet.
    pub exists: bool,
    /// A memory of the agent: drawn in the warn color and linked to its sources.
    pub memory: bool,
    degree: usize,
}

impl NodeInfo {
    /// The radius in graph units: grows with the links, up to twelve.
    pub fn radius(&self) -> f64 {
        4.0 + self.degree.min(12) as f64 * 0.7
    }
}

pub struct LinkInfo {
    pub source: usize,
    pub target: usize,
    /// An embed (`![[..]]`) is drawn dashed.
    pub embed: bool,
}

/// The zoom and the pan: a graph point `p` is drawn at `centre + pan + scale * p`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

impl Default for View {
    fn default() -> View {
        View {
            scale: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
        }
    }
}

/// What the pointer does on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    Idle,
    /// Holding a note. `travel` counts the pointer events since the press.
    Drag {
        node: usize,
        travel: f64,
    },
    /// Holding empty canvas. `travel` is the distance moved, in pixels.
    Pan {
        last: (f64, f64),
        travel: f64,
    },
}

/// A graph with its layout, ready to show. Laid out off the UI thread:
/// a few thousand notes take seconds.
pub struct Layout {
    nodes: Vec<NodeInfo>,
    links: Vec<LinkInfo>,
    neighbours: Vec<Vec<usize>>,
    sim: Simulation,
}

impl Layout {
    /// The layout of `graph`. With a folder, only the notes under it are kept; memories
    /// stay when one of their sources does.
    pub fn compute(graph: Graph, folder: Option<&str>) -> Layout {
        let graph = scoped(graph, folder);
        let (degree, links) = {
            let index: HashMap<&str, usize> = graph
                .nodes
                .iter()
                .enumerate()
                .map(|(i, node)| (node.id.as_str(), i))
                .collect();
            // Degree counts every edge, also to targets that are not nodes.
            let mut degree = vec![0usize; graph.nodes.len()];
            for edge in &graph.edges {
                for end in [&edge.source, &edge.target] {
                    if let Some(&i) = index.get(end.as_str()) {
                        degree[i] += 1;
                    }
                }
            }
            let links: Vec<LinkInfo> = graph
                .edges
                .iter()
                .filter_map(|edge| {
                    Some(LinkInfo {
                        source: *index.get(edge.source.as_str())?,
                        target: *index.get(edge.target.as_str())?,
                        embed: edge.embed,
                    })
                })
                .collect();
            (degree, links)
        };

        let nodes: Vec<NodeInfo> = graph
            .nodes
            .into_iter()
            .zip(degree)
            .map(|(node, degree)| NodeInfo {
                memory: node.id.starts_with(MEMORY_PREFIX),
                id: node.id,
                title: node.title.into(),
                note: node.kind == Kind::Note,
                exists: node.exists,
                degree,
            })
            .collect();

        let mut neighbours = vec![Vec::new(); nodes.len()];
        for link in &links {
            neighbours[link.source].push(link.target);
            neighbours[link.target].push(link.source);
        }
        let radius: Vec<f64> = nodes
            .iter()
            .map(|node| node.radius() + COLLIDE_GAP)
            .collect();
        let edges: Vec<(usize, usize)> = links.iter().map(|l| (l.source, l.target)).collect();
        let mut sim = Simulation::new(radius, &edges);
        sim.tick_n(SETTLE_TICKS);
        Layout {
            nodes,
            links,
            neighbours,
            sim,
        }
    }
}

/// Graphs with more notes than this are drawn thinner while they move (see `Scene::thinned`).
const THIN_NODES: usize = 800;

/// The prefix of a memory's node id: no file has it.
pub const MEMORY_PREFIX: &str = "\u{1}memory:";

/// The graph as it is drawn: limited to the notes under `folder` when there is one, and with
/// each memory as a node linked to its sources and to the memories it is related to. Under a
/// folder, a memory with no source in view is left out.
fn scoped(mut graph: Graph, folder: Option<&str>) -> Graph {
    let memories = std::mem::take(&mut graph.memories);
    let under = |id: &str| {
        folder.is_none_or(|folder| {
            id.strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    };
    if folder.is_some() {
        graph.nodes.retain(|node| under(&node.id));
    }
    let shown: HashSet<String> = graph.nodes.iter().map(|node| node.id.clone()).collect();
    let mut linked: HashSet<(&str, &str)> = HashSet::new();
    for memory in &memories {
        if folder.is_some() && !memory.sources.iter().any(|source| shown.contains(source)) {
            continue;
        }
        let id = format!("{MEMORY_PREFIX}{}", memory.id);
        graph.nodes.push(GraphNode {
            id: id.clone(),
            title: fact_label(&memory.fact),
            kind: Kind::Other,
            exists: true,
        });
        graph
            .edges
            .extend(memory.sources.iter().map(|source| GraphEdge {
                source: id.clone(),
                target: source.clone(),
                embed: false,
            }));
        for related in memory
            .related
            .iter()
            .filter(|related| **related != memory.id)
        {
            // Both memories may name the link: it is drawn once.
            let pair = if memory.id <= *related {
                (memory.id.as_str(), related.as_str())
            } else {
                (related.as_str(), memory.id.as_str())
            };
            if linked.insert(pair) {
                graph.edges.push(GraphEdge {
                    source: id.clone(),
                    target: format!("{MEMORY_PREFIX}{related}"),
                    embed: false,
                });
            }
        }
    }
    graph
}

/// A label as shaped for one look (lit or dimmed), with the colour it was shaped in.
pub type Label = (Hsla, ShapedLine);

pub struct Scene {
    pub nodes: Vec<NodeInfo>,
    pub links: Vec<LinkInfo>,
    neighbours: Vec<Vec<usize>>,
    /// Marks the neighbours of the hovered note.
    neighbour_mask: Vec<bool>,
    /// Where each note is, in graph units. The layout publishes them once a
    /// frame; a drag moves its note here at once.
    pub positions: Arc<Vec<(f64, f64)>>,
    /// What the pointer asked the layout to do since the view last sent it.
    pub outbox: Vec<Command>,
    /// Each note's label shaped for its lit and its dimmed look, shaped when first drawn.
    pub labels: RefCell<Vec<[Option<Label>; 2]>>,
    pub view: View,
    /// Where the canvas is in the window, and how big it is, in pixels.
    pub origin: (f64, f64),
    pub size: (f64, f64),
    pub hovered: Option<usize>,
    pub pointer: Pointer,
    /// Whether the first fit to the view is still to come.
    pub fit_pending: bool,
    /// Whether the layout is still moving, as the task last reported.
    moving: bool,
}

impl Default for Scene {
    fn default() -> Scene {
        Scene {
            nodes: Vec::new(),
            links: Vec::new(),
            neighbours: Vec::new(),
            neighbour_mask: Vec::new(),
            positions: Arc::new(Vec::new()),
            outbox: Vec::new(),
            labels: RefCell::new(Vec::new()),
            view: View::default(),
            origin: (0.0, 0.0),
            size: (0.0, 0.0),
            hovered: None,
            pointer: Pointer::Idle,
            fit_pending: true,
            moving: false,
        }
    }
}

impl Scene {
    /// Shows a laid-out graph and hands its layout to `stepper`. The view
    /// (zoom, pan, pointer) stays where it is.
    pub fn install(&mut self, layout: Layout, stepper: &Stepper) {
        self.neighbour_mask = vec![false; layout.nodes.len()];
        self.labels = RefCell::new((0..layout.nodes.len()).map(|_| [None, None]).collect());
        self.nodes = layout.nodes;
        self.links = layout.links;
        self.neighbours = layout.neighbours;
        stepper.install(layout.sim);
        self.positions = stepper.positions();
        self.hovered = None;
        self.pointer = Pointer::Idle;
        self.outbox.clear();
    }

    /// Takes the positions the layout published, and whether it still moves.
    pub fn show(&mut self, positions: Arc<Vec<(f64, f64)>>, moving: bool) {
        self.positions = positions;
        self.moving = moving;
    }

    /// Where the canvas is now. The first fit happens here, once the
    /// canvas has a size.
    pub fn layout(&mut self, origin: (f64, f64), size: (f64, f64)) {
        self.origin = origin;
        self.size = size;
        if self.fit_pending && self.fit() {
            self.fit_pending = false;
        }
    }

    /// Centres the graph and zooms it so that every note fits the canvas
    /// with a margin. False while there is nothing to fit.
    pub fn fit(&mut self) -> bool {
        let (width, height) = self.size;
        if self.nodes.is_empty() || width == 0.0 {
            return false;
        }
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (node, &(x, y)) in self.nodes.iter().zip(self.positions.iter()) {
            let r = node.radius();
            min_x = min_x.min(x - r);
            max_x = max_x.max(x + r);
            min_y = min_y.min(y - r);
            max_y = max_y.max(y + r);
        }
        let fit_x = (width - 2.0 * FIT_PADDING - LABEL_ROOM) / (max_x - min_x).max(1.0);
        let fit_y = (height - 2.0 * FIT_PADDING) / (max_y - min_y).max(1.0);
        let scale = fit_x.min(fit_y).clamp(MIN_ZOOM, MAX_FIT_ZOOM);
        self.view = View {
            scale,
            pan_x: -((min_x + max_x) / 2.0) * scale - LABEL_ROOM / 2.0,
            pan_y: -((min_y + max_y) / 2.0) * scale,
        };
        true
    }

    /// The Reset view button: fit the graph, or the default view with nothing to fit.
    pub fn reset_view(&mut self) {
        if !self.fit() {
            self.view = View::default();
        }
    }

    /// A window point in canvas coordinates.
    pub fn local(&self, window: (f64, f64)) -> (f64, f64) {
        (window.0 - self.origin.0, window.1 - self.origin.1)
    }

    /// A canvas point (relative to the canvas) in graph units.
    pub fn to_world(&self, local: (f64, f64)) -> (f64, f64) {
        let (width, height) = self.size;
        let View {
            scale,
            pan_x,
            pan_y,
        } = self.view;
        (
            (local.0 - width / 2.0 - pan_x) / scale,
            (local.1 - height / 2.0 - pan_y) / scale,
        )
    }

    /// A graph point in canvas coordinates.
    pub fn to_local(&self, world: (f64, f64)) -> (f64, f64) {
        let (width, height) = self.size;
        let View {
            scale,
            pan_x,
            pan_y,
        } = self.view;
        (
            width / 2.0 + pan_x + scale * world.0,
            height / 2.0 + pan_y + scale * world.1,
        )
    }

    /// The note under a graph point. The one drawn last wins.
    pub fn hit(&self, world: (f64, f64)) -> Option<usize> {
        let reach_slop = HIT_SLOP / self.view.scale;
        self.nodes
            .iter()
            .zip(self.positions.iter())
            .enumerate()
            .rev()
            .find(|&(_, (node, &(x, y)))| {
                let reach = node.radius() + reach_slop;
                let (dx, dy) = (x - world.0, y - world.1);
                dx * dx + dy * dy <= reach * reach
            })
            .map(|(i, _)| i)
    }

    /// Whether a node is drawn at full strength: all of them, unless one is hovered.
    pub fn is_lit(&self, node: usize) -> bool {
        match self.hovered {
            None => true,
            Some(focus) => focus == node || self.neighbour_mask[node],
        }
    }

    /// Whether a link touches the hovered note.
    pub fn is_hot(&self, link: &LinkInfo) -> bool {
        self.hovered
            .is_some_and(|focus| link.source == focus || link.target == focus)
    }

    fn set_hovered(&mut self, node: Option<usize>) {
        if let Some(old) = self.hovered {
            for &neighbour in &self.neighbours[old] {
                self.neighbour_mask[neighbour] = false;
            }
        }
        self.hovered = node;
        if let Some(focus) = node {
            for &neighbour in &self.neighbours[focus] {
                self.neighbour_mask[neighbour] = true;
            }
        }
    }

    /// The pointer moves over the canvas with no button held.
    pub fn hover(&mut self, local: (f64, f64)) {
        if self.pointer != Pointer::Idle {
            return;
        }
        let node = self.hit(self.to_world(local));
        if node != self.hovered {
            self.set_hovered(node);
        }
    }

    /// The pointer leaves the canvas.
    pub fn leave(&mut self) {
        if self.pointer == Pointer::Idle {
            self.set_hovered(None);
        }
    }

    /// The left button goes down: on a note it drags the note, on empty
    /// canvas it pans. The layout is kept warm while the drag lasts.
    pub fn press(&mut self, local: (f64, f64)) {
        self.pointer = match self.hit(self.to_world(local)) {
            Some(node) => {
                let (x, y) = self.positions[node];
                self.outbox.push(Command::Pin { node, x, y });
                self.outbox.push(Command::Energy(DRAG_ENERGY));
                Pointer::Drag { node, travel: 0.0 }
            }
            None => Pointer::Pan {
                last: local,
                travel: 0.0,
            },
        };
    }

    /// The pointer moves with the button held.
    pub fn drag(&mut self, local: (f64, f64)) {
        match self.pointer {
            Pointer::Drag { node, travel } => {
                let (x, y) = self.to_world(local);
                self.outbox.push(Command::Pin { node, x, y });
                Arc::make_mut(&mut self.positions)[node] = (x, y);
                self.pointer = Pointer::Drag {
                    node,
                    travel: travel + 1.0,
                };
            }
            Pointer::Pan { last, travel } => {
                let (dx, dy) = (local.0 - last.0, local.1 - last.1);
                self.view.pan_x += dx;
                self.view.pan_y += dy;
                self.pointer = Pointer::Pan {
                    last: local,
                    travel: travel + dx.abs() + dy.abs(),
                };
            }
            Pointer::Idle => {}
        }
    }

    /// The button comes up. Returns the note to open when the press was a click on it.
    pub fn release(&mut self) -> Option<usize> {
        let opened = match self.pointer {
            Pointer::Drag { node, travel } => {
                self.outbox.push(Command::Unpin(node));
                self.outbox.push(Command::Energy(0.0));
                (travel < CLICK_TRAVEL).then_some(node)
            }
            Pointer::Pan { .. } | Pointer::Idle => None,
        };
        self.pointer = Pointer::Idle;
        opened
    }

    /// A wheel turn at `local`: zooms around the pointer, so the point under it stays there.
    pub fn zoom(&mut self, local: (f64, f64), delta_y: f64) {
        let px = local.0 - self.size.0 / 2.0;
        let py = local.1 - self.size.1 / 2.0;
        let next = (self.view.scale * (-delta_y * ZOOM_PER_PIXEL).exp()).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = next / self.view.scale;
        self.view.pan_x = px - (px - self.view.pan_x) * ratio;
        self.view.pan_y = py - (py - self.view.pan_y) * ratio;
        self.view.scale = next;
    }

    /// Whether the picture changes from one frame to the next: the layout still moves, or the pointer drags or pans.
    fn busy(&self) -> bool {
        self.moving || self.pointer != Pointer::Idle
    }

    /// Whether a large graph is drawn thinner: while it moves, only the links of the hovered
    /// note and the labels that are lit are drawn. Once it rests, the whole picture comes back.
    pub fn thinned(&self) -> bool {
        self.busy() && self.nodes.len() > THIN_NODES
    }
}

/// How much of a remembered fact its label shows, as in the web app.
const FACT_LABEL: usize = 32;

/// The label of a memory's node: the start of the fact, with an ellipsis when it is cut.
fn fact_label(fact: &str) -> String {
    if fact.chars().count() <= FACT_LABEL {
        return fact.to_owned();
    }
    let mut label: String = fact.chars().take(FACT_LABEL - 1).collect();
    label.push('…');
    label
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{GraphEdge, GraphNode};

    fn note(id: &str) -> GraphNode {
        GraphNode {
            id: id.to_owned(),
            title: id.to_owned(),
            kind: Kind::Note,
            exists: true,
        }
    }

    fn edge(source: &str, target: &str) -> GraphEdge {
        GraphEdge {
            source: source.to_owned(),
            target: target.to_owned(),
            embed: false,
        }
    }

    /// A scene whose nodes sit exactly at `points`, on a canvas of `size`.
    fn placed(points: &[(f64, f64)], edges: Vec<GraphEdge>, size: (f64, f64)) -> Scene {
        let ids: Vec<String> = (0..points.len()).map(|i| format!("n{i}")).collect();
        let graph = Graph {
            nodes: ids.iter().map(|id| note(id)).collect(),
            edges,
            memories: Vec::new(),
        };
        let mut scene = Scene::default();
        scene.install(Layout::compute(graph, None), &Stepper::default());
        scene.positions = Arc::new(points.to_vec());
        scene.size = size;
        scene
    }

    #[test]
    fn fit_keeps_every_note_inside_the_padding() {
        let points = [(-300.0, -120.0), (40.0, 90.0), (250.0, -80.0), (10.0, 10.0)];
        let mut scene = placed(&points, vec![edge("n0", "n1")], (900.0, 700.0));
        assert!(scene.fit());
        for (node, &(x, y)) in scene.nodes.iter().zip(points.iter()) {
            let (x, y) = scene.to_local((x, y));
            let r = node.radius() * scene.view.scale;
            assert!(x - r >= FIT_PADDING - 1e-6, "left edge {}", x - r);
            assert!(
                x + r <= 900.0 - FIT_PADDING - LABEL_ROOM + 1e-6,
                "right edge {}",
                x + r
            );
            assert!(y - r >= FIT_PADDING - 1e-6 && y + r <= 700.0 - FIT_PADDING + 1e-6);
        }
    }

    #[test]
    fn fit_does_not_blow_a_small_graph_up() {
        let mut scene = placed(&[(0.0, 0.0), (20.0, 0.0)], vec![], (900.0, 700.0));
        assert!(scene.fit());
        assert_eq!(scene.view.scale, MAX_FIT_ZOOM);
    }

    #[test]
    fn nothing_to_fit_before_the_canvas_has_a_size() {
        let mut scene = placed(&[(0.0, 0.0)], vec![], (0.0, 0.0));
        assert!(!scene.fit());
        scene.layout((0.0, 0.0), (800.0, 600.0));
        assert!(!scene.fit_pending);
    }

    #[test]
    fn hit_takes_the_note_drawn_last_within_reach() {
        let mut scene = placed(&[(0.0, 0.0), (5.0, 0.0)], vec![], (800.0, 600.0));
        scene.view = View::default();
        assert_eq!(scene.hit((4.5, 0.0)), Some(1));
        assert_eq!(scene.hit((-6.0, 0.0)), Some(0));
        assert_eq!(scene.hit((30.0, 0.0)), None);
    }

    #[test]
    fn a_still_press_on_a_note_is_a_click() {
        let mut scene = placed(&[(0.0, 0.0), (200.0, 0.0)], vec![], (800.0, 600.0));
        scene.view = View::default();
        let at = scene.to_local((200.0, 0.0));
        scene.press(at);
        assert_eq!(scene.release(), Some(1));
    }

    #[test]
    fn a_dragged_note_follows_the_pointer_and_is_not_opened() {
        let mut scene = placed(&[(0.0, 0.0), (200.0, 0.0)], vec![], (800.0, 600.0));
        scene.view = View::default();
        scene.press(scene.to_local((200.0, 0.0)));
        for step in 1..=6 {
            scene.drag(scene.to_local((200.0 + f64::from(step) * 10.0, 30.0)));
        }
        assert_eq!(scene.positions[1], (260.0, 30.0));
        assert_eq!(scene.release(), None);
        assert_eq!(
            scene.outbox.last(),
            Some(&Command::Energy(0.0)),
            "the layout is let go of when the drag ends"
        );
        assert!(scene.outbox.contains(&Command::Unpin(1)));
    }

    #[test]
    fn hover_lights_the_hovered_note_and_its_neighbours() {
        let mut scene = placed(
            &[(0.0, 0.0), (100.0, 0.0), (-100.0, 0.0)],
            vec![edge("n0", "n1")],
            (800.0, 600.0),
        );
        scene.view = View::default();
        scene.hover(scene.to_local((0.0, 0.0)));
        assert_eq!(scene.hovered, Some(0));
        assert!(scene.is_lit(0) && scene.is_lit(1));
        assert!(!scene.is_lit(2));
        assert!(scene.is_hot(&scene.links[0]));
        scene.leave();
        assert!(scene.is_lit(2));
    }

    #[test]
    fn panning_moves_the_view_by_the_pointer() {
        let mut scene = placed(&[(0.0, 0.0)], vec![], (800.0, 600.0));
        scene.press((10.0, 10.0));
        scene.drag((25.0, 4.0));
        assert_eq!((scene.view.pan_x, scene.view.pan_y), (15.0, -6.0));
        assert_eq!(scene.release(), None);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut scene = placed(&[(0.0, 0.0)], vec![], (800.0, 600.0));
        scene.view = View {
            scale: 1.0,
            pan_x: 30.0,
            pan_y: -20.0,
        };
        let at = (620.0, 110.0);
        let before = scene.to_world(at);
        scene.zoom(at, -240.0);
        let after = scene.to_world(at);
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
        assert!(scene.view.scale > 1.0);
    }

    #[test]
    fn zoom_stops_at_its_limits() {
        let mut scene = placed(&[(0.0, 0.0)], vec![], (800.0, 600.0));
        for _ in 0..200 {
            scene.zoom((400.0, 300.0), 500.0);
        }
        assert_eq!(scene.view.scale, MIN_ZOOM);
        for _ in 0..200 {
            scene.zoom((400.0, 300.0), -500.0);
        }
        assert_eq!(scene.view.scale, MAX_ZOOM);
    }

    #[test]
    fn a_link_to_a_missing_note_is_drawn_to_its_placeholder() {
        let graph = Graph {
            nodes: vec![
                note("a"),
                GraphNode {
                    id: "Courier contract.md".to_owned(),
                    title: "Courier contract".to_owned(),
                    kind: Kind::Note,
                    exists: false,
                },
            ],
            edges: vec![edge("a", "Courier contract.md"), edge("a", "gone")],
            memories: Vec::new(),
        };
        let mut scene = Scene::default();
        scene.install(Layout::compute(graph, None), &Stepper::default());
        assert_eq!(scene.links.len(), 1);
        assert_eq!(scene.nodes[0].degree, 2);
        assert_eq!(scene.nodes[1].degree, 1);
        assert!(!scene.nodes[1].exists);
    }

    #[test]
    fn a_memory_is_linked_to_each_memory_it_relates_to_once() {
        let memory = |id: &str, related: &[&str]| crate::api::GraphMemory {
            id: id.to_owned(),
            fact: format!("fact {id}"),
            sources: vec!["a".to_owned()],
            related: related.iter().map(|id| (*id).to_owned()).collect(),
        };
        let graph = Graph {
            nodes: vec![note("a")],
            edges: Vec::new(),
            memories: vec![memory("m1", &["m2"]), memory("m2", &["m1"])],
        };
        let mut scene = Scene::default();
        scene.install(Layout::compute(graph, None), &Stepper::default());
        let memory_links = scene
            .links
            .iter()
            .filter(|link| scene.nodes[link.source].memory && scene.nodes[link.target].memory)
            .count();
        assert_eq!(memory_links, 1);
    }
}
