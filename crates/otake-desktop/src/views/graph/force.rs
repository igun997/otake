//! The force layout of the graph: d3-force 3.0.1 (the layout of the web
//! graph) ported step for step. Same forces, constants, integration and
//! jiggle sequence, so the picture matches the web one.

use super::quadtree::{Quad, Quadtree, NONE};

/// The simulation stops once its energy falls below this.
pub const ALPHA_MIN: f64 = 0.001;
/// The energy decays to `ALPHA_MIN` in this many ticks.
const ALPHA_TICKS: f64 = 300.0;
/// Velocities are multiplied by this each tick (d3's friction 0.4).
const VELOCITY_DECAY: f64 = 0.6;
const LINK_DISTANCE: f64 = 70.0;
const CHARGE: f64 = -180.0;
/// The Barnes-Hut opening angle, squared.
const THETA2: f64 = 0.81;
/// Closer nodes are pushed as if this far apart, squared.
const DISTANCE_MIN2: f64 = 1.0;
const INITIAL_RADIUS: f64 = 10.0;

/// A node's position and velocity. A pinned node (`fx`, `fy` set) stays where it is put.
#[derive(Clone, Copy, Debug, Default)]
pub struct Body {
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub fx: Option<f64>,
    pub fy: Option<f64>,
}

struct Link {
    source: usize,
    target: usize,
    bias: f64,
    strength: f64,
}

/// A quadrant still to visit: a cell of the tree and its bounds.
#[derive(Clone, Copy)]
struct Visit {
    id: u32,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

/// d3's linear congruential generator. The jiggle of coincident nodes
/// follows the same sequence in every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = (1_664_525 * self.0 + 1_013_904_223) % (1 << 32);
        self.0 as f64 / 4_294_967_296.0
    }

    fn jiggle(&mut self) -> f64 {
        (self.next() - 0.5) * 1e-6
    }
}

pub struct Simulation {
    bodies: Vec<Body>,
    links: Vec<Link>,
    /// The distance each node keeps from the others: its radius plus the gap.
    radius: Vec<f64>,
    alpha: f64,
    alpha_target: f64,
    alpha_decay: f64,
    random: Lcg,
    tree: Quadtree,
    stack: Vec<Visit>,
    points: Vec<(f64, f64)>,
}

impl Simulation {
    /// A simulation of `radius.len()` nodes joined by `edges` (node indices).
    /// Nodes start on a sunflower spiral, as d3 places them.
    pub fn new(radius: Vec<f64>, edges: &[(usize, usize)]) -> Simulation {
        let n = radius.len();
        let initial_angle = std::f64::consts::PI * (3.0 - 5f64.sqrt());
        let bodies = (0..n)
            .map(|i| {
                let r = INITIAL_RADIUS * (0.5 + i as f64).sqrt();
                let angle = i as f64 * initial_angle;
                Body {
                    x: r * angle.cos(),
                    y: r * angle.sin(),
                    ..Body::default()
                }
            })
            .collect();

        let mut count = vec![0usize; n];
        for &(source, target) in edges {
            count[source] += 1;
            count[target] += 1;
        }
        let links = edges
            .iter()
            .map(|&(source, target)| {
                let (cs, ct) = (count[source] as f64, count[target] as f64);
                Link {
                    source,
                    target,
                    bias: cs / (cs + ct),
                    strength: 1.0 / cs.min(ct),
                }
            })
            .collect();

        Simulation {
            bodies,
            links,
            radius,
            alpha: 1.0,
            alpha_target: 0.0,
            alpha_decay: 1.0 - ALPHA_MIN.powf(1.0 / ALPHA_TICKS),
            random: Lcg(1),
            tree: Quadtree::default(),
            stack: Vec::new(),
            points: Vec::with_capacity(n),
        }
    }

    pub fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    /// Pins node `i` at `(x, y)`, as a drag does.
    pub fn pin(&mut self, i: usize, x: f64, y: f64) {
        let body = &mut self.bodies[i];
        body.fx = Some(x);
        body.fy = Some(y);
    }

    pub fn unpin(&mut self, i: usize) {
        let body = &mut self.bodies[i];
        body.fx = None;
        body.fy = None;
    }

    /// The energy the layout settles towards. A drag raises it.
    pub fn set_alpha_target(&mut self, target: f64) {
        self.alpha_target = target;
    }

    /// Runs `ticks` steps at once, as d3's `tick(n)`.
    pub fn tick_n(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.tick();
        }
    }

    /// One step of the timer d3 runs by itself, once per frame. Returns
    /// whether the layout is still moving.
    pub fn step(&mut self) -> bool {
        self.tick();
        self.alpha >= ALPHA_MIN
    }

    fn tick(&mut self) {
        self.alpha += (self.alpha_target - self.alpha) * self.alpha_decay;
        self.force_link();
        self.force_charge();
        self.force_center();
        self.force_collide();
        for body in &mut self.bodies {
            match body.fx {
                None => {
                    body.vx *= VELOCITY_DECAY;
                    body.x += body.vx;
                }
                Some(fx) => {
                    body.x = fx;
                    body.vx = 0.0;
                }
            }
            match body.fy {
                None => {
                    body.vy *= VELOCITY_DECAY;
                    body.y += body.vy;
                }
                Some(fy) => {
                    body.y = fy;
                    body.vy = 0.0;
                }
            }
        }
    }

    /// Pulls linked nodes towards `LINK_DISTANCE` from each other.
    fn force_link(&mut self) {
        let alpha = self.alpha;
        for link in &self.links {
            let source = self.bodies[link.source];
            let target = self.bodies[link.target];
            let mut x = target.x + target.vx - source.x - source.vx;
            if x == 0.0 {
                x = self.random.jiggle();
            }
            let mut y = target.y + target.vy - source.y - source.vy;
            if y == 0.0 {
                y = self.random.jiggle();
            }
            let mut l = (x * x + y * y).sqrt();
            l = (l - LINK_DISTANCE) / l * alpha * link.strength;
            x *= l;
            y *= l;
            let bias = link.bias;
            let target = &mut self.bodies[link.target];
            target.vx -= x * bias;
            target.vy -= y * bias;
            let bias = 1.0 - bias;
            let source = &mut self.bodies[link.source];
            source.vx += x * bias;
            source.vy += y * bias;
        }
    }

    /// Every node pushes every other one away: the many-body force, with
    /// Barnes-Hut for far cells.
    fn force_charge(&mut self) {
        self.points.clear();
        self.points
            .extend(self.bodies.iter().map(|body| (body.x, body.y)));
        self.tree.build(&self.points);
        self.tree.accumulate_charge(CHARGE);
        for i in 0..self.bodies.len() {
            charge_on(
                &self.tree,
                &mut self.stack,
                &mut self.random,
                &mut self.bodies,
                i,
                self.alpha,
            );
        }
    }

    /// Moves the centre of the nodes to the origin.
    fn force_center(&mut self) {
        let n = self.bodies.len() as f64;
        let (sx, sy) = self
            .bodies
            .iter()
            .fold((0.0, 0.0), |(sx, sy), body| (sx + body.x, sy + body.y));
        let (sx, sy) = (sx / n, sy / n);
        for body in &mut self.bodies {
            body.x -= sx;
            body.y -= sy;
        }
    }

    /// Keeps the nodes apart by their radii.
    fn force_collide(&mut self) {
        self.points.clear();
        self.points
            .extend(self.bodies.iter().map(|b| (b.x + b.vx, b.y + b.vy)));
        self.tree.build(&self.points);
        self.tree.accumulate_radius(&self.radius);
        for i in 0..self.bodies.len() {
            collide_on(
                &self.tree,
                &mut self.stack,
                &self.radius,
                &mut self.random,
                &mut self.bodies,
                i,
            );
        }
    }
}

/// The visit of the whole tree, if it has any point.
fn root_visit(tree: &Quadtree) -> Option<Visit> {
    (tree.root != NONE).then_some(Visit {
        id: tree.root,
        x0: tree.x0,
        y0: tree.y0,
        x1: tree.x1,
        y1: tree.y1,
    })
}

/// Pushes the children of `quad` in reverse, so that quadrant 0 is popped first.
fn push_children(stack: &mut Vec<Visit>, quad: &Quad, cell: Visit) {
    let xm = (cell.x0 + cell.x1) / 2.0;
    let ym = (cell.y0 + cell.y1) / 2.0;
    for k in (0..4).rev() {
        let child = quad.kids[k];
        if child == NONE {
            continue;
        }
        let (x0, y0, x1, y1) = match k {
            0 => (cell.x0, cell.y0, xm, ym),
            1 => (xm, cell.y0, cell.x1, ym),
            2 => (cell.x0, ym, xm, cell.y1),
            _ => (xm, ym, cell.x1, cell.y1),
        };
        stack.push(Visit {
            id: child,
            x0,
            y0,
            x1,
            y1,
        });
    }
}

fn charge_on(
    tree: &Quadtree,
    stack: &mut Vec<Visit>,
    random: &mut Lcg,
    bodies: &mut [Body],
    i: usize,
    alpha: f64,
) {
    let (xi, yi) = (bodies[i].x, bodies[i].y);
    let (mut vx, mut vy) = (bodies[i].vx, bodies[i].vy);
    stack.clear();
    stack.extend(root_visit(tree));
    while let Some(cell) = stack.pop() {
        let quad = tree.quads[cell.id as usize];
        if quad.value == 0.0 {
            continue;
        }
        let mut x = quad.x - xi;
        let mut y = quad.y - yi;
        let w = cell.x1 - cell.x0;
        let mut l = x * x + y * y;
        // A cell that looks small from here pushes as one charge at its centre.
        if w * w / THETA2 < l {
            if x == 0.0 {
                x = random.jiggle();
                l += x * x;
            }
            if y == 0.0 {
                y = random.jiggle();
                l += y * y;
            }
            if l < DISTANCE_MIN2 {
                l = (DISTANCE_MIN2 * l).sqrt();
            }
            vx += x * quad.value * alpha / l;
            vy += y * quad.value * alpha / l;
            continue;
        }
        if quad.internal {
            push_children(stack, &quad, cell);
            continue;
        }
        // A leaf: each node on its spot pushes directly.
        if quad.point != i as u32 || quad.next != NONE {
            if x == 0.0 {
                x = random.jiggle();
                l += x * x;
            }
            if y == 0.0 {
                y = random.jiggle();
                l += y * y;
            }
            if l < DISTANCE_MIN2 {
                l = (DISTANCE_MIN2 * l).sqrt();
            }
        }
        let mut id = cell.id;
        loop {
            let here = tree.quads[id as usize];
            if here.point != i as u32 {
                let w = CHARGE * alpha / l;
                vx += x * w;
                vy += y * w;
            }
            if here.next == NONE {
                break;
            }
            id = here.next;
        }
    }
    bodies[i].vx = vx;
    bodies[i].vy = vy;
}

fn collide_on(
    tree: &Quadtree,
    stack: &mut Vec<Visit>,
    radius: &[f64],
    random: &mut Lcg,
    bodies: &mut [Body],
    i: usize,
) {
    let ri = radius[i];
    let ri2 = ri * ri;
    let xi = bodies[i].x + bodies[i].vx;
    let yi = bodies[i].y + bodies[i].vy;
    stack.clear();
    stack.extend(root_visit(tree));
    while let Some(cell) = stack.pop() {
        let quad = tree.quads[cell.id as usize];
        if !quad.internal {
            // Each pair is handled once, from the lower index.
            let mut id = cell.id;
            loop {
                let here = tree.quads[id as usize];
                let j = here.point as usize;
                if j > i {
                    let rj = radius[j];
                    let r = ri + rj;
                    let mut x = xi - bodies[j].x - bodies[j].vx;
                    let mut y = yi - bodies[j].y - bodies[j].vy;
                    let mut l = x * x + y * y;
                    if l < r * r {
                        if x == 0.0 {
                            x = random.jiggle();
                            l += x * x;
                        }
                        if y == 0.0 {
                            y = random.jiggle();
                            l += y * y;
                        }
                        let d = l.sqrt();
                        let s = (r - d) / d;
                        x *= s;
                        y *= s;
                        // The bigger node moves less.
                        let rj2 = rj * rj;
                        let share = rj2 / (ri2 + rj2);
                        bodies[i].vx += x * share;
                        bodies[i].vy += y * share;
                        bodies[j].vx -= x * (1.0 - share);
                        bodies[j].vy -= y * (1.0 - share);
                    }
                }
                if here.next == NONE {
                    break;
                }
                id = here.next;
            }
            continue;
        }
        let r = ri + quad.r;
        if cell.x0 > xi + r || cell.x1 < xi - r || cell.y0 > yi + r || cell.y1 < yi - r {
            continue;
        }
        push_children(stack, &quad, cell);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ring of `n` nodes, each linked to the next, with a radius of 8.
    fn ring(n: usize) -> Simulation {
        let edges: Vec<(usize, usize)> = (0..n).map(|i| (i, (i + 1) % n)).collect();
        Simulation::new(vec![8.0 + 14.0; n], &edges)
    }

    #[test]
    fn layout_stays_finite_and_settles() {
        let mut sim = ring(200);
        sim.tick_n(300);
        let mut ticks = 0;
        while sim.step() {
            ticks += 1;
            assert!(ticks < 400, "the layout did not settle");
        }
        assert!(sim
            .bodies()
            .iter()
            .all(|b| b.x.is_finite() && b.y.is_finite()));
    }

    #[test]
    fn coincident_nodes_are_pushed_apart() {
        let mut sim = Simulation::new(vec![22.0, 22.0, 22.0], &[]);
        for body in &mut sim.bodies {
            body.x = 0.0;
            body.y = 0.0;
        }
        sim.tick_n(50);
        let b = sim.bodies();
        let d = |p: &Body, q: &Body| ((p.x - q.x).powi(2) + (p.y - q.y).powi(2)).sqrt();
        assert!(d(&b[0], &b[1]) > 1.0 && d(&b[1], &b[2]) > 1.0 && d(&b[0], &b[2]) > 1.0);
        assert!(b.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    }

    #[test]
    fn pinned_node_stays_put() {
        let mut sim = ring(12);
        sim.tick_n(100);
        sim.pin(3, 40.0, -25.0);
        sim.set_alpha_target(0.3);
        sim.tick_n(20);
        assert_eq!((sim.bodies()[3].x, sim.bodies()[3].y), (40.0, -25.0));
        sim.unpin(3);
        assert!(sim.bodies()[3].fx.is_none());
    }

    #[test]
    fn linked_nodes_end_up_near_the_link_distance() {
        let mut sim = Simulation::new(vec![22.0, 22.0], &[(0, 1)]);
        sim.tick_n(300);
        let b = sim.bodies();
        let gap = ((b[0].x - b[1].x).powi(2) + (b[0].y - b[1].y).powi(2)).sqrt();
        assert!((gap - LINK_DISTANCE).abs() < 25.0, "gap {gap}");
    }
}
