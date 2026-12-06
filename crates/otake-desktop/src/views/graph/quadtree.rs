//! The quadtree of the force layout: d3-quadtree 3.0.2, ported. Points
//! are stored in an arena that is reused from tick to tick.

/// No child, no next point.
pub const NONE: u32 = u32::MAX;

/// A cell of the tree: an inner cell with four children, or a leaf that
/// holds one point and the points that share its spot.
#[derive(Clone, Copy)]
pub struct Quad {
    pub kids: [u32; 4],
    pub internal: bool,
    /// A leaf's point; an inner cell's centre of mass (many-body force).
    pub x: f64,
    pub y: f64,
    /// A leaf's node index.
    pub point: u32,
    /// The next leaf that shares this leaf's spot.
    pub next: u32,
    /// Sum of the strengths below (many-body force).
    pub value: f64,
    /// The largest radius below (collision force).
    pub r: f64,
}

impl Quad {
    fn leaf(point: u32, x: f64, y: f64) -> Quad {
        Quad {
            kids: [NONE; 4],
            internal: false,
            x,
            y,
            point,
            next: NONE,
            value: 0.0,
            r: 0.0,
        }
    }

    fn inner() -> Quad {
        Quad {
            internal: true,
            ..Quad::leaf(NONE, 0.0, 0.0)
        }
    }
}

pub struct Quadtree {
    pub quads: Vec<Quad>,
    pub root: u32,
    /// The extent of the root cell. NaN until the first point.
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// Cells with children before their parents.
    order: Vec<u32>,
    walk: Vec<u32>,
}

impl Default for Quadtree {
    fn default() -> Quadtree {
        Quadtree::new()
    }
}

impl Quadtree {
    pub fn new() -> Quadtree {
        Quadtree {
            quads: Vec::new(),
            root: NONE,
            x0: f64::NAN,
            y0: f64::NAN,
            x1: f64::NAN,
            y1: f64::NAN,
            order: Vec::new(),
            walk: Vec::new(),
        }
    }

    /// Fills the tree with `points`, indexed by their position in the slice.
    pub fn build(&mut self, points: &[(f64, f64)]) {
        self.quads.clear();
        self.root = NONE;
        self.x0 = f64::NAN;
        self.y0 = f64::NAN;
        self.x1 = f64::NAN;
        self.y1 = f64::NAN;
        let Some(&(first_x, first_y)) = points.first() else {
            return;
        };
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (first_x, first_y, first_x, first_y);
        for &(x, y) in &points[1..] {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        self.cover(min_x, min_y);
        self.cover(max_x, max_y);
        for (i, &(x, y)) in points.iter().enumerate() {
            self.add(i as u32, x, y);
        }
    }

    /// Grows the root cell by doubling until it holds `(x, y)`.
    fn cover(&mut self, x: f64, y: f64) {
        let (mut x0, mut y0, mut x1, mut y1) = (self.x0, self.y0, self.x1, self.y1);
        if x0.is_nan() {
            // Whole numbers at the start, so later doublings keep the cell borders.
            x0 = x.floor();
            x1 = x0 + 1.0;
            y0 = y.floor();
            y1 = y0 + 1.0;
        } else {
            let mut z = if x1 - x0 == 0.0 { 1.0 } else { x1 - x0 };
            let mut node = self.root;
            while x0 > x || x >= x1 || y0 > y || y >= y1 {
                let i = (usize::from(y < y0) << 1) | usize::from(x < x0);
                let parent = self.push(Quad::inner());
                self.quads[parent as usize].kids[i] = node;
                node = parent;
                z *= 2.0;
                match i {
                    0 => {
                        x1 = x0 + z;
                        y1 = y0 + z;
                    }
                    1 => {
                        x0 = x1 - z;
                        y1 = y0 + z;
                    }
                    2 => {
                        x1 = x0 + z;
                        y0 = y1 - z;
                    }
                    _ => {
                        x0 = x1 - z;
                        y0 = y1 - z;
                    }
                }
            }
            if self.root != NONE && self.quads[self.root as usize].internal {
                self.root = node;
            }
        }
        self.x0 = x0;
        self.y0 = y0;
        self.x1 = x1;
        self.y1 = y1;
    }

    fn push(&mut self, quad: Quad) -> u32 {
        self.quads.push(quad);
        (self.quads.len() - 1) as u32
    }

    fn replace(&mut self, parent: u32, slot: usize, child: u32) {
        if parent == NONE {
            self.root = child;
        } else {
            self.quads[parent as usize].kids[slot] = child;
        }
    }

    fn add(&mut self, point: u32, x: f64, y: f64) {
        let leaf = self.push(Quad::leaf(point, x, y));
        if self.root == NONE {
            self.root = leaf;
            return;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (self.x0, self.y0, self.x1, self.y1);
        let mut node = self.root;
        let mut parent = NONE;
        let mut slot = 0;
        while self.quads[node as usize].internal {
            let xm = (x0 + x1) / 2.0;
            let right = x >= xm;
            if right {
                x0 = xm;
            } else {
                x1 = xm;
            }
            let ym = (y0 + y1) / 2.0;
            let bottom = y >= ym;
            if bottom {
                y0 = ym;
            } else {
                y1 = ym;
            }
            parent = node;
            slot = (usize::from(bottom) << 1) | usize::from(right);
            let child = self.quads[node as usize].kids[slot];
            if child == NONE {
                self.quads[node as usize].kids[slot] = leaf;
                return;
            }
            node = child;
        }

        let (xp, yp) = (self.quads[node as usize].x, self.quads[node as usize].y);
        if x == xp && y == yp {
            // The same spot: the new point joins the leaf's chain.
            self.quads[leaf as usize].next = node;
            self.replace(parent, slot, leaf);
            return;
        }

        // Split the leaf until the old and the new point fall in different cells.
        let (mut attach, mut attach_slot) = (parent, slot);
        loop {
            let inner = self.push(Quad::inner());
            self.replace(attach, attach_slot, inner);
            let xm = (x0 + x1) / 2.0;
            let ym = (y0 + y1) / 2.0;
            let right = x >= xm;
            if right {
                x0 = xm;
            } else {
                x1 = xm;
            }
            let bottom = y >= ym;
            if bottom {
                y0 = ym;
            } else {
                y1 = ym;
            }
            let i = (usize::from(bottom) << 1) | usize::from(right);
            let j = (usize::from(yp >= ym) << 1) | usize::from(xp >= xm);
            if i != j {
                self.quads[inner as usize].kids[j] = node;
                self.quads[inner as usize].kids[i] = leaf;
                return;
            }
            attach = inner;
            attach_slot = i;
        }
    }

    /// Fills `order` with every cell, children before their parents.
    fn post_order(&mut self) {
        self.order.clear();
        if self.root == NONE {
            return;
        }
        self.walk.clear();
        self.walk.push(self.root);
        while let Some(id) = self.walk.pop() {
            self.order.push(id);
            let quad = self.quads[id as usize];
            for child in quad.kids {
                if child != NONE {
                    self.walk.push(child);
                }
            }
        }
        self.order.reverse();
    }

    /// Strength and centre of mass of every cell, for a uniform strength per point.
    pub fn accumulate_charge(&mut self, strength: f64) {
        self.post_order();
        let order = std::mem::take(&mut self.order);
        for &id in &order {
            let id = id as usize;
            let quad = self.quads[id];
            if quad.internal {
                let (mut value, mut weight, mut sx, mut sy) = (0.0, 0.0, 0.0, 0.0);
                for child in quad.kids {
                    if child == NONE {
                        continue;
                    }
                    let c = self.quads[child as usize];
                    let w = c.value.abs();
                    if w != 0.0 {
                        value += c.value;
                        weight += w;
                        sx += w * c.x;
                        sy += w * c.y;
                    }
                }
                let q = &mut self.quads[id];
                q.x = sx / weight;
                q.y = sy / weight;
                q.value = value;
            } else {
                // Points that share a spot all push with their own strength.
                let mut value = 0.0;
                let mut here = id as u32;
                while here != NONE {
                    value += strength;
                    here = self.quads[here as usize].next;
                }
                self.quads[id].value = value;
            }
        }
        self.order = order;
    }

    /// The largest radius of every cell, for the collision force.
    pub fn accumulate_radius(&mut self, radius: &[f64]) {
        self.post_order();
        let order = std::mem::take(&mut self.order);
        for &id in &order {
            let id = id as usize;
            let quad = self.quads[id];
            let mut r = 0.0f64;
            if quad.internal {
                for child in quad.kids {
                    if child != NONE {
                        r = r.max(self.quads[child as usize].r);
                    }
                }
            } else {
                let mut here = id as u32;
                while here != NONE {
                    let leaf = self.quads[here as usize];
                    r = r.max(radius[leaf.point as usize]);
                    here = leaf.next;
                }
            }
            self.quads[id].r = r;
        }
        self.order = order;
    }
}
