//! How far a point lies from a triangle mesh: a box hierarchy over the triangles and the closest
//! point of a triangle. A display level's error says how coarse it is drawn. [`MeshDistance`]
//! serves previews and native mesh bodies, whose triangles are their geometry: what such a body
//! itself measures goes by it ([`crate::mesh_shape`]).
//!
//! [`closest_on_triangle`] is plain maths on three points, and any application may call it.

use std::cmp::Ordering;

use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// Most items in a leaf.
const LEAF: usize = 4;

/// An axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Aabb3 {
    pub(super) min: Vec3,
    pub(super) max: Vec3,
}

impl Aabb3 {
    pub(super) const EMPTY: Aabb3 = Aabb3 {
        min: Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        max: Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    fn is_empty(&self) -> bool {
        !(self.min.x <= self.max.x && self.min.y <= self.max.y && self.min.z <= self.max.z)
    }
    pub(super) fn add(&mut self, p: Vec3) {
        if p.is_finite() {
            self.min = self.min.min(p);
            self.max = self.max.max(p);
        }
    }
    fn union(&self, o: &Aabb3) -> Aabb3 {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Aabb3 {
            min: self.min.min(o.min),
            max: self.max.max(o.max),
        }
    }
    /// How far `p` lies outside the box (0 inside).
    pub(super) fn gap(&self, p: Vec3) -> f64 {
        let d = |v: f64, lo: f64, hi: f64| (lo - v).max(v - hi).max(0.0);
        Vec3::new(
            d(p.x, self.min.x, self.max.x),
            d(p.y, self.min.y, self.max.y),
            d(p.z, self.min.z, self.max.z),
        )
        .len()
    }
    fn center(&self) -> Vec3 {
        if self.is_empty() {
            Vec3::ZERO
        } else {
            (self.min + self.max) * 0.5
        }
    }
    fn size(&self) -> Vec3 {
        if self.is_empty() {
            Vec3::ZERO
        } else {
            self.max - self.min
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Node {
    bounds: Aabb3,
    /// A leaf: the first of its `count` items in [`Bvh::order`]. Otherwise its children are
    /// `first` and `first + 1`.
    first: u32,
    count: u32,
}

/// A hierarchy over boxes; items are the boxes' indices.
#[derive(Clone, Debug, Default)]
pub(super) struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

/// How many items [`Bvh::new_while`] looks at before it says so.
const ASK: usize = 4096;

impl Bvh {
    /// The hierarchy over `boxes` (empty boxes are left out).
    pub(super) fn new(boxes: &[Aabb3]) -> Bvh {
        Bvh::new_while(boxes, &mut |_| true).unwrap_or_default()
    }

    /// [`Bvh::new`], telling `go_on` how many items it looks at next, at most [`ASK`] at a time;
    /// `None` once that says no. What it does not say is the halving of a span, one pass over it.
    fn new_while(boxes: &[Aabb3], go_on: &mut impl FnMut(usize) -> bool) -> Option<Bvh> {
        let mut order: Vec<u32> = (0..boxes.len().min(u32::MAX as usize))
            .filter(|&i| boxes.get(i).is_some_and(|b| !b.is_empty() && finite(b)))
            // Proven: i < u32::MAX, the range being cut there.
            .map(|i| i as u32)
            .collect();
        if order.is_empty() {
            return Some(Bvh::default());
        }
        let item = |i: u32| boxes.get(i as usize).copied().unwrap_or(Aabb3::EMPTY);
        let centre = |i: u32| item(i).center();
        let mut nodes = vec![Node {
            bounds: Aabb3::EMPTY,
            first: 0,
            count: 0,
        }];
        // (node, start, end) in `order` still to be filled in.
        let mut todo = vec![(0usize, 0usize, order.len())];
        while let Some((n, start, end)) = todo.pop() {
            let Some(span) = order.get_mut(start..end) else {
                continue;
            };
            let mut bounds = Aabb3::EMPTY;
            let mut centres = Aabb3::EMPTY;
            for part in span.chunks(ASK) {
                if !go_on(part.len()) {
                    return None;
                }
                for &i in part {
                    bounds = bounds.union(&item(i));
                    centres.add(centre(i));
                }
            }
            let size = centres.size();
            // The coordinate along the longest side.
            let axis: fn(Vec3) -> f64 = if size.x >= size.y && size.x >= size.z {
                |v| v.x
            } else if size.y >= size.z {
                |v| v.y
            } else {
                |v| v.z
            };
            let extent = axis(size);
            if span.len() <= LEAF || extent.partial_cmp(&0.0) != Some(Ordering::Greater) {
                if let Some(node) = nodes.get_mut(n) {
                    // Proven: start and the span's length are at most order.len(), which is at
                    // most u32::MAX (its range is cut there).
                    *node = Node {
                        bounds,
                        first: start as u32,
                        count: span.len() as u32,
                    };
                }
                continue;
            }
            let key = |i: &u32| axis(centre(*i));
            // Proven: the divisor is the constant 2, not zero.
            let mid = span.len() / 2;
            span.select_nth_unstable_by(mid, |a, b| key(a).total_cmp(&key(b)));
            let left = nodes.len();
            nodes.push(Node {
                bounds: Aabb3::EMPTY,
                first: 0,
                count: 0,
            });
            nodes.push(Node {
                bounds: Aabb3::EMPTY,
                first: 0,
                count: 0,
            });
            if let Some(node) = nodes.get_mut(n) {
                // Proven: nodes split spans longer than LEAF (4) in two, so there are fewer
                // than order.len() of them, at most u32::MAX.
                *node = Node {
                    bounds,
                    first: left as u32,
                    count: 0,
                };
            }
            todo.push((left, start, start + mid));
            todo.push((left + 1, start + mid, end));
        }
        Some(Bvh { nodes, order })
    }

    /// The item nearest `p`, and how far it is: `far` says that of an item, never less than its box's gap. The nearer
    /// box is searched first, so a point near the surface looks at few items.
    fn nearest(&self, p: Vec3, far: impl Fn(u32) -> f64) -> Option<(f64, u32)> {
        let gap = |n: usize| {
            self.nodes
                .get(n)
                .map_or(f64::INFINITY, |node| node.bounds.gap(p))
        };
        let mut best = (f64::INFINITY, None);
        let mut stack = vec![(gap(0), 0usize)];
        while let Some((near, n)) = stack.pop() {
            if near >= best.0 {
                continue;
            }
            let Some(node) = self.nodes.get(n) else {
                continue;
            };
            let first = node.first as usize;
            if node.count > 0 {
                let items = self.order.get(first..first + node.count as usize);
                for &i in items.unwrap_or(&[]) {
                    let distance = far(i);
                    if distance < best.0 {
                        best = (distance, Some(i));
                    }
                }
            } else {
                let (left, right) = ((gap(first), first), (gap(first + 1), first + 1));
                let left_first = left.0 <= right.0;
                stack.push(if left_first { right } else { left });
                stack.push(if left_first { left } else { right });
            }
        }
        best.1.map(|i| (best.0, i))
    }

    /// Calls `item` with every item in a leaf whose box, and every box above it, `enter` accepts.
    pub(super) fn visit(&self, mut enter: impl FnMut(&Aabb3) -> bool, mut item: impl FnMut(u32)) {
        let mut stack = vec![0usize];
        while let Some(n) = stack.pop() {
            let Some(node) = self.nodes.get(n) else {
                continue;
            };
            if !enter(&node.bounds) {
                continue;
            }
            if node.count > 0 {
                let (a, b) = (
                    node.first as usize,
                    node.first as usize + node.count as usize,
                );
                for &i in self.order.get(a..b).unwrap_or(&[]) {
                    item(i);
                }
            } else {
                stack.push(node.first as usize + 1);
                stack.push(node.first as usize);
            }
        }
    }
}

/// How far points lie from a triangle mesh, for previews or bodies defined by their own facets
/// ([`crate::mesh_shape`]): never a decision about an exact body.
#[derive(Clone, Debug, Default)]
pub struct MeshDistance {
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    bvh: Bvh,
}

impl MeshDistance {
    /// Over the triangles of `mesh`.
    pub fn new(mesh: &cad_mesh::Mesh) -> MeshDistance {
        MeshDistance::of_while(mesh, |_| true, |_| true).unwrap_or_default()
    }

    /// Over the triangles of `mesh` whose index `keep` accepts. `go_on` is told how many steps come next, a few
    /// thousand at most; `None` once it says no.
    pub fn of_while(
        mesh: &cad_mesh::Mesh,
        keep: impl Fn(usize) -> bool,
        mut go_on: impl FnMut(usize) -> bool,
    ) -> Option<MeshDistance> {
        let mut boxes: Vec<Aabb3> = Vec::new();
        for (i, t) in mesh.triangles.iter().enumerate() {
            if !go_on(1) {
                return None;
            }
            let mut b = Aabb3::EMPTY;
            if keep(i) {
                t.iter()
                    .filter_map(|&i| mesh.positions.get(i as usize))
                    .for_each(|p| b.add(*p));
            }
            boxes.push(b);
        }
        Some(MeshDistance {
            positions: mesh.positions.clone(),
            triangles: mesh.triangles.clone(),
            bvh: Bvh::new_while(&boxes, &mut go_on)?,
        })
    }

    /// How far `p` lies from the mesh; infinite for a mesh with no triangle.
    pub fn measure(&self, p: Vec3) -> f64 {
        self.nearest(p)
            .map_or(f64::INFINITY, |(distance, _)| distance)
    }

    /// How far `p` lies from the mesh, and the index in the mesh of the triangle it is nearest; `None` for a mesh with
    /// no triangle.
    pub fn nearest(&self, p: Vec3) -> Option<(f64, u32)> {
        let at = |i: u32| self.positions.get(i as usize).copied();
        self.bvh.nearest(p, |t| {
            if let Some(&[a, b, c]) = self.triangles.get(t as usize)
                && let (Some(a), Some(b), Some(c)) = (at(a), at(b), at(c))
            {
                closest_on_triangle(p, a, b, c).dist(p)
            } else {
                f64::INFINITY
            }
        })
    }
}

fn finite(b: &Aabb3) -> bool {
    [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z]
        .iter()
        .all(|v| v.is_finite())
}

/// The point of triangle `abc` nearest `p` (Ericson, Real-Time Collision Detection, 5.1.5).
/// Two corners at one point leave a segment, and the answer is the nearest point of that segment.
///
/// Ericson takes the areas `va`, `vb` and `vc` as differences such as `d1 * d4 - d3 * d2`. On a
/// thin triangle those cancel and the point slides along it, so they are taken here as the triple
/// products they equal (Lagrange's identity), each with an edge in it: two vectors to a far `p`
/// are nearly parallel, and their cross product cancels. Where the triangle is so thin that its
/// normal is itself rounding, no area can be trusted, so the nearest point of the edges is
/// measured too: every candidate lies on the triangle, and the closest is the answer.
///
/// A `p` on the triangle is its own nearest point, bit for bit wherever its height over the plane
/// comes out as 0: a pick on a face has distance 0 to it, and rounding does not hand the pick to
/// another face that passes through the same point.
pub fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let (ab, ac, bc) = (b - a, c - a, c - b);
    let ap = p - a;
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let n = ab.cross(ac);
    let vc = n.dot(ab.cross(ap));
    let (height, n2) = (n.dot(ap), n.len2());
    // Within a millionth of the triangle's size of its plane, dropping `p` onto the plane moves it
    // least. Not where the triangle is so thin that `n` is only rounding.
    if height * height <= 1e-12 * n2 * ab.len2().max(ac.len2())
        && n2 > 1e-18 * ab.len2() * ac.len2()
        && vc >= 0.0
        && n.dot(ap.cross(ac)) >= 0.0
        && n.dot(bc.cross(bp)) >= 0.0
    {
        return p - n * (height / n2);
    }
    // `d1 - d3` is the squared length of `ab`: where a and b are one point, edge `ac` answers.
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 && d1 > d3 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = n.dot(ap.cross(ac));
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let den = d2 - d6;
        return if den > 0.0 { a + ac * (d2 / den) } else { a };
    }
    let va = n.dot(bc.cross(bp));
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let den = (d4 - d3) + (d5 - d6);
        return if den > 0.0 {
            b + bc * ((d4 - d3) / den)
        } else {
            b
        };
    }
    let on_edge = |from: Vec3, to: Vec3| {
        let along = to - from;
        let len2 = along.len2();
        if len2 > 0.0 {
            from + along * ((p - from).dot(along) / len2).clamp(0.0, 1.0)
        } else {
            from
        }
    };
    let mut best = on_edge(a, b);
    let mut try_point = |q: Vec3| {
        // Whether `q` is closer, as the difference of the two squared distances in factors: far
        // from the triangle the squares themselves round to one number.
        if (q - best).dot((q - p) + (best - p)) < 0.0 {
            best = q;
        }
    };
    try_point(on_edge(b, c));
    try_point(on_edge(c, a));
    // A negative area is rounding: weights of zero or more keep the point on the triangle.
    let (va, vb, vc) = (va.max(0.0), vb.max(0.0), vc.max(0.0));
    let den = va + vb + vc;
    if den > 0.0 {
        try_point(a + ab * (vb / den) + ac * (vc / den));
    }
    best
}
