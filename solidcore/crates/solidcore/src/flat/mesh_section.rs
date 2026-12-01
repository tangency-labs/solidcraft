//! The section of a triangle mesh by a plane square to a model axis, for slicing mesh bodies
//! (STL / PLY imports) directly, defects and all.
//!
//! [`MeshSection::new`] prepares the mesh once: it refuses a point that is not a number, welds
//! vertices on a [`WELD`] grid (an STL is a triangle soup whose corners are not shared), drops
//! degenerate triangles (two equal corners after welding, zero area, or a corner index out of
//! range) and duplicate faces (the same three corners in either winding), and counts open and
//! non-manifold edges into a [`MeshReport`]. It keeps the bounds of the used vertices and their
//! sorted coordinates per axis, so a plane is nudged off the vertices by the same rule as the
//! B-rep sectioner ([`crate::flat::section`]). The triangles a plane may cut are found through
//! per-axis buckets ([`Buckets`]), built on the first query along that axis.
//! [`MeshSection::cut`] cuts those triangles into [`Segment`]s between [`Node`]s, a node being
//! the crossed edge (its welded ids in ascending order), by a sign rule that never leaves a
//! vertex on the plane.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::flat::section::{nudge, sorted_coords};
use crate::flat::slice::Axis;
use crate::flat::{FlatError, FlatResult};

/// The vertex weld grid (mm): points rounding to the same grid point are one vertex.
pub const WELD: f64 = 1e-6;

/// A triangle whose doubled area is at most this times the squared diagonal of the mesh's box
/// has no area: it is dropped as degenerate.
const DEGENERATE_AREA: f64 = 1e-12;

/// The most triangles a mesh may have (the kernel's mesh body limit).
pub const MAX_MESH_TRIANGLES: usize = 20_000_000;

/// The smallest automatic `mesh_gap` (mm).
const MIN_AUTO_GAP: f64 = 1.0;

/// The automatic `mesh_gap` as a share of the mesh's largest bounds side.
const AUTO_GAP_SHARE: f64 = 0.05;

/// The most slabs a per-axis bucket index has.
const MAX_SLABS: usize = 4096;

/// What [`MeshSection::new`] repaired or found in the mesh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshReport {
    /// Duplicate faces dropped (the same three corners, either winding).
    pub duplicates: usize,
    /// Degenerate triangles dropped (two equal corners, no area, or an index out of range).
    pub degenerate: usize,
    /// Edges shared by more than two of the kept triangles.
    pub non_manifold_edges: usize,
    /// Edges used by only one of the kept triangles (the borders of holes).
    pub open_edges: usize,
}

impl MeshReport {
    /// Whether the mesh needed no repair and is closed and manifold.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        *self == MeshReport::default()
    }
}

/// A cleaned, welded triangle mesh ready to be sectioned by planes square to an axis.
#[derive(Clone, Debug)]
pub struct MeshSection {
    /// The welded vertices (mm), each the first original point of its weld cell.
    points: Vec<[f64; 3]>,
    /// The kept triangles, as indices into `points`.
    triangles: Vec<[usize; 3]>,
    /// What was repaired or found.
    report: MeshReport,
    /// `[x0, y0, z0, x1, y1, z1]` of the used vertices; NaN when no triangle is left.
    bounds: [f64; 6],
    /// The used vertices' coordinates along X, Y and Z, sorted (for [`nudge`]).
    sorted: [Vec<f64>; 3],
    /// The caller's chord tolerance (mm).
    chord: f64,
    /// Open ends up to this far apart (mm) are bridged with a straight line.
    mesh_gap: f64,
    /// The bucket index along X, Y and Z, each built on the first query along its axis.
    buckets: [Option<Buckets>; 3],
}

/// The triangles of a mesh sorted into equal slabs along one axis: each triangle is in every
/// slab its extent along the axis touches, so a plane's candidates are in its own slab.
#[derive(Clone, Debug)]
struct Buckets {
    /// The low end of the slabs (the mesh's low bound along the axis).
    lo: f64,
    /// The slab width (mm), positive and finite.
    width: f64,
    /// The number of slabs, at least 1.
    count: usize,
    /// Each triangle's `[min, max]` along the axis.
    spans: Vec<[f64; 2]>,
    /// The triangle indices in each slab, ascending.
    slabs: Vec<Vec<usize>>,
}

impl Buckets {
    /// Sorts `triangles` into `clamp(ceil(sqrt(n)), 1, MAX_SLABS)` equal slabs over `[lo, hi]`
    /// along axis `i`.
    fn new(points: &[[f64; 3]], triangles: &[[usize; 3]], i: usize, lo: f64, hi: f64) -> Self {
        let n = triangles.len();
        let root = n.isqrt();
        let want = if root.saturating_mul(root) < n {
            root + 1
        } else {
            root
        }
        .clamp(1, MAX_SLABS);
        let width = (hi - lo) / want as f64;
        // a mesh flat along the axis (or empty) gets one slab
        let (count, width) = if width > 0.0 && width.is_finite() {
            (want, width)
        } else {
            (1, 1.0)
        };
        let coord = |v: usize| {
            points
                .get(v)
                .and_then(|p| p.get(i))
                .copied()
                .unwrap_or(f64::NAN)
        };
        let spans: Vec<[f64; 2]> = triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(coord);
                [a.min(b).min(c), a.max(b).max(c)]
            })
            .collect();
        let mut buckets = Buckets {
            lo,
            width,
            count,
            spans: Vec::new(),
            slabs: vec![Vec::new(); count],
        };
        for (t, &[min, max]) in spans.iter().enumerate() {
            for k in buckets.slab(min)..=buckets.slab(max) {
                if let Some(slab) = buckets.slabs.get_mut(k) {
                    slab.push(t);
                }
            }
        }
        buckets.spans = spans;
        buckets
    }

    /// The slab holding coordinate `c`, clamped into the slabs (NaN gives the first).
    fn slab(&self, c: f64) -> usize {
        let last = self.count.saturating_sub(1) as f64;
        // float to int `as` saturates and maps NaN to 0, it never panics
        let at = ((c - self.lo) / self.width).floor();
        if at > last {
            last as usize
        } else if at > 0.0 {
            at as usize
        } else {
            0
        }
    }

    /// The triangles whose extent along the axis holds `plane` (`min <= plane <= max`),
    /// ascending.
    fn query(&self, plane: f64) -> Vec<usize> {
        self.slabs
            .get(self.slab(plane))
            .map(|slab| {
                slab.iter()
                    .copied()
                    .filter(|&t| {
                        self.spans
                            .get(t)
                            .is_some_and(|&[min, max]| min <= plane && plane <= max)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl MeshSection {
    /// Prepares `positions` (mm) and `triangles` (indices into them) for sectioning within
    /// `chord` mm. `mesh_gap` is the widest gap (mm) bridged in an open mesh; `None` takes
    /// `max(1, 5 % of the largest bounds side)` mm, `0` never bridges.
    ///
    /// # Errors
    /// [`FlatError::Setting`] for a point that is not a number or a `mesh_gap` that is negative
    /// or not a number; [`FlatError::TooBig`] for more than [`MAX_MESH_TRIANGLES`] triangles.
    pub fn new(
        positions: &[[f64; 3]],
        triangles: &[[u32; 3]],
        chord: f64,
        mesh_gap: Option<f64>,
    ) -> FlatResult<Self> {
        if positions.iter().flatten().any(|c| !c.is_finite()) {
            return Err(FlatError::Setting {
                name: "mesh points",
                limit: "numbers (the mesh has a point that is not a number)",
            });
        }
        if mesh_gap.is_some_and(|g| !(g >= 0.0 && g.is_finite())) {
            return Err(FlatError::Setting {
                name: "mesh_gap",
                limit: "at least 0 mm",
            });
        }
        if triangles.len() > MAX_MESH_TRIANGLES {
            return Err(FlatError::TooBig(
                "the mesh has more than 20 000 000 triangles",
            ));
        }
        let (points, weld_id) = weld(positions);
        let mut report = MeshReport::default();
        let diag2 = diagonal_squared(&box_of(positions.iter()));
        let limit = DEGENERATE_AREA * diag2;
        let mut kept: Vec<[usize; 3]> = Vec::new();
        for t in triangles {
            match welded_triangle(t, &weld_id, &points, limit) {
                Some(w) => kept.push(w),
                None => report.degenerate += 1,
            }
        }
        let before = kept.len();
        let kept = without_duplicates(kept);
        report.duplicates = before.saturating_sub(kept.len());
        let (open, non_manifold) = edge_census(&kept);
        report.open_edges = open;
        report.non_manifold_edges = non_manifold;
        let mut used = vec![false; points.len()];
        for i in kept.iter().flatten() {
            if let Some(u) = used.get_mut(*i) {
                *u = true;
            }
        }
        let used_points = || {
            points
                .iter()
                .zip(&used)
                .filter(|(_, u)| **u)
                .map(|(p, _)| p)
        };
        let bounds = box_of(used_points());
        let axis_coords =
            |i: usize| sorted_coords(used_points().filter_map(|p| p.get(i).copied()).collect());
        let sorted = [axis_coords(0), axis_coords(1), axis_coords(2)];
        let largest = (0..3)
            .filter_map(|i| Some(bounds.get(i + 3)? - bounds.get(i)?))
            .fold(0.0_f64, f64::max);
        let mesh_gap = mesh_gap.unwrap_or_else(|| MIN_AUTO_GAP.max(AUTO_GAP_SHARE * largest));
        Ok(MeshSection {
            points,
            triangles: kept,
            report,
            bounds,
            sorted,
            chord,
            mesh_gap,
            buckets: [None, None, None],
        })
    }

    /// The kept triangles (indices into [`MeshSection::triangles`], ascending) whose extent
    /// along `axis` holds `plane`: the only ones a plane square to `axis` at `plane` can cut.
    /// Builds the axis's bucket index on its first query.
    pub fn candidates(&mut self, axis: Axis, plane: f64) -> Vec<usize> {
        let i = axis.index();
        let lo = self.bounds.get(i).copied().unwrap_or(f64::NAN);
        let hi = self.bounds.get(i + 3).copied().unwrap_or(f64::NAN);
        let (points, triangles) = (&self.points, &self.triangles);
        self.buckets
            .get_mut(i)
            .map(|b| {
                b.get_or_insert_with(|| Buckets::new(points, triangles, i, lo, hi))
                    .query(plane)
            })
            .unwrap_or_default()
    }

    /// What was repaired or found in the mesh.
    #[must_use]
    pub fn report(&self) -> &MeshReport {
        &self.report
    }

    /// The welded vertices (mm).
    #[must_use]
    pub fn points(&self) -> &[[f64; 3]] {
        &self.points
    }

    /// The kept triangles, as indices into [`MeshSection::points`].
    #[must_use]
    pub fn triangles(&self) -> &[[usize; 3]] {
        &self.triangles
    }

    /// `[x0, y0, z0, x1, y1, z1]` of the used vertices (NaN when no triangle is left).
    #[must_use]
    pub fn bounds(&self) -> [f64; 6] {
        self.bounds
    }

    /// The chord tolerance (mm) the sections keep to.
    #[must_use]
    pub fn chord(&self) -> f64 {
        self.chord
    }

    /// The widest gap (mm) bridged in an open mesh (the automatic one when none was given).
    #[must_use]
    pub fn mesh_gap(&self) -> f64 {
        self.mesh_gap
    }

    /// The plane position actually sectioned for `axis = at`: the B-rep sectioner's rule
    /// ([`nudge`]) on the mesh's vertices.
    #[must_use]
    pub fn nudged(&self, axis: Axis, at: f64) -> f64 {
        let i = axis.index();
        let lo = self.bounds.get(i).copied().unwrap_or(f64::NAN);
        let hi = self.bounds.get(i + 3).copied().unwrap_or(f64::NAN);
        let sorted = self.sorted.get(i).map_or(&[][..], Vec::as_slice);
        nudge(sorted, lo, hi, at)
    }

    /// The segments the plane square to `axis` at `plane` cuts out of the mesh, one per cut
    /// triangle, in slice coordinates (`u`, `v` of [`Axis::directions`]). `plane` is used as
    /// given (nudge it first with [`MeshSection::nudged`]).
    ///
    /// Sign rule: a vertex is above the plane when `coord - plane >= 0`, else below, so every
    /// vertex has one side shared by all its triangles and adjacent triangles agree whether
    /// their common edge is crossed. A triangle with corners on both sides crosses exactly two
    /// edges; one on the plane counts as above, which may give a zero-length segment whose ends
    /// still chain. Triangle winding is never read.
    pub fn cut(&mut self, axis: Axis, plane: f64) -> Vec<Segment> {
        let i = axis.index();
        let (_, u, v) = axis.directions();
        let mut out = Vec::new();
        for t in self.candidates(axis, plane) {
            let Some(&[a, b, c]) = self.triangles.get(t) else {
                continue;
            };
            let mut ends = [(a, b), (b, c), (c, a)]
                .into_iter()
                .filter_map(|(p, q)| crossing(&self.points, i, plane, (u, v), p, q));
            if let (Some(from), Some(to)) = (ends.next(), ends.next()) {
                out.push(Segment {
                    ends: [from, to],
                    triangle: t,
                });
            }
        }
        out
    }
}

/// One end of a section segment: the mesh edge the plane crosses there and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    /// The crossed edge's welded vertex ids, ascending: the same key in every triangle sharing
    /// the edge.
    pub edge: [usize; 2],
    /// The crossing point in slice coordinates (mm), computed from the edge in canonical order,
    /// so bitwise the same in every triangle sharing the edge.
    pub at: [f64; 2],
}

/// The piece of a section one triangle gives: from one crossed edge to the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    /// The two ends.
    pub ends: [Node; 2],
    /// The cut triangle (an index into [`MeshSection::triangles`]).
    pub triangle: usize,
}

/// Where the plane at `plane` along axis `i` crosses the edge between vertices `a` and `b`,
/// projected on `(u, v)`; `None` when both ends are on the same side by the sign rule.
fn crossing(
    points: &[[f64; 3]],
    i: usize,
    plane: f64,
    (u, v): ([f64; 3], [f64; 3]),
    a: usize,
    b: usize,
) -> Option<Node> {
    let edge = if a < b { [a, b] } else { [b, a] };
    let [lo, hi] = edge;
    let p = *points.get(lo)?;
    let q = *points.get(hi)?;
    let dp = p.get(i)? - plane;
    let dq = q.get(i)? - plane;
    if (dp >= 0.0) == (dq >= 0.0) {
        return None;
    }
    // the signs differ, so `dp - dq` is not zero
    let s = dp / (dp - dq);
    let [px, py, pz] = p;
    let [qx, qy, qz] = q;
    let (x, y, z) = (px + (qx - px) * s, py + (qy - py) * s, pz + (qz - pz) * s);
    let dot = |[dx, dy, dz]: [f64; 3]| x * dx + y * dy + z * dz;
    Some(Node {
        edge,
        at: [dot(u), dot(v)],
    })
}

/// The weld grid key of `p`. Finite points only; a coordinate beyond the i64 range saturates.
fn weld_key(p: &[f64; 3]) -> [i64; 3] {
    // float to int `as` saturates, it never panics
    p.map(|c| (c / WELD).round() as i64)
}

/// Welds `positions` on the [`WELD`] grid by sorting their keys: the welded points (the first
/// original point of each key, in key order) and each original point's welded id.
fn weld(positions: &[[f64; 3]]) -> (Vec<[f64; 3]>, Vec<usize>) {
    let mut keyed: Vec<([i64; 3], usize)> = positions
        .iter()
        .enumerate()
        .map(|(i, p)| (weld_key(p), i))
        .collect();
    keyed.sort_unstable();
    let mut points = Vec::new();
    let mut id = vec![0_usize; positions.len()];
    let mut last: Option<[i64; 3]> = None;
    for (key, i) in keyed {
        if last != Some(key) {
            if let Some(p) = positions.get(i) {
                points.push(*p);
            }
            last = Some(key);
        }
        if let Some(slot) = id.get_mut(i) {
            *slot = points.len().saturating_sub(1);
        }
    }
    (points, id)
}

/// Triangle `t` on the welded ids, or `None` when it is degenerate: an index out of range, two
/// equal welded corners, or a doubled area of at most `limit.sqrt()`.
fn welded_triangle(
    t: &[u32; 3],
    weld_id: &[usize],
    points: &[[f64; 3]],
    limit: f64,
) -> Option<[usize; 3]> {
    let id = |c: u32| {
        usize::try_from(c)
            .ok()
            .and_then(|c| weld_id.get(c).copied())
    };
    let [t0, t1, t2] = *t;
    let (w0, w1, w2) = (id(t0)?, id(t1)?, id(t2)?);
    if w0 == w1 || w1 == w2 || w0 == w2 {
        return None;
    }
    let [ax, ay, az] = *points.get(w0)?;
    let [bx, by, bz] = *points.get(w1)?;
    let [cx, cy, cz] = *points.get(w2)?;
    let (ux, uy, uz) = (bx - ax, by - ay, bz - az);
    let (vx, vy, vz) = (cx - ax, cy - ay, cz - az);
    let (nx, ny, nz) = (uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx);
    let cross2 = nx * nx + ny * ny + nz * nz;
    // |cross| <= limit, compared squared
    (cross2 > limit * limit).then_some([w0, w1, w2])
}

/// `triangles` without duplicate faces (the same sorted corner triple, either winding), the
/// first of each kept, in their original order.
fn without_duplicates(triangles: Vec<[usize; 3]>) -> Vec<[usize; 3]> {
    let mut keyed: Vec<([usize; 3], usize, [usize; 3])> = triangles
        .into_iter()
        .enumerate()
        .map(|(i, t)| {
            let mut k = t;
            k.sort_unstable();
            (k, i, t)
        })
        .collect();
    keyed.sort_unstable();
    keyed.dedup_by(|b, a| a.0 == b.0);
    keyed.sort_unstable_by_key(|e| e.1);
    keyed.into_iter().map(|e| e.2).collect()
}

/// The number of undirected edges used once (open) and more than twice (non-manifold).
fn edge_census(triangles: &[[usize; 3]]) -> (usize, usize) {
    let mut edges: Vec<(usize, usize)> = triangles
        .iter()
        .flat_map(|&[a, b, c]| [(a, b), (b, c), (c, a)])
        .map(|(a, b)| (a.min(b), a.max(b)))
        .collect();
    edges.sort_unstable();
    let (mut open, mut non_manifold) = (0, 0);
    let mut count = |run: usize| match run {
        1 => open += 1,
        2 => {}
        _ => non_manifold += 1,
    };
    let mut run = 0_usize;
    let mut last: Option<(usize, usize)> = None;
    for e in edges {
        if last == Some(e) {
            run += 1;
        } else {
            if last.is_some() {
                count(run);
            }
            last = Some(e);
            run = 1;
        }
    }
    if last.is_some() {
        count(run);
    }
    (open, non_manifold)
}

/// `[x0, y0, z0, x1, y1, z1]` of `points`; NaN when there are none.
fn box_of<'a>(points: impl Iterator<Item = &'a [f64; 3]>) -> [f64; 6] {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let mut any = false;
    for &[x, y, z] in points {
        any = true;
        let [x0, y0, z0, x1, y1, z1] = b;
        b = [
            x0.min(x),
            y0.min(y),
            z0.min(z),
            x1.max(x),
            y1.max(y),
            z1.max(z),
        ];
    }
    if any {
        b
    } else {
        [f64::NAN; 6]
    }
}

/// The squared diagonal of box `b` (0 for an empty box).
fn diagonal_squared(b: &[f64; 6]) -> f64 {
    let [x0, y0, z0, x1, y1, z1] = *b;
    let (dx, dy, dz) = (x1 - x0, y1 - y0, z1 - z0);
    let d2 = dx * dx + dy * dy + dz * dz;
    if d2.is_finite() {
        d2
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cube of side `s` centred on the origin: 8 corners, 12 outward triangles.
    fn cube(s: f64) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let h = s / 2.0;
        let p = vec![
            [-h, -h, -h],
            [h, -h, -h],
            [h, h, -h],
            [-h, h, -h],
            [-h, -h, h],
            [h, -h, h],
            [h, h, h],
            [-h, h, h],
        ];
        let t = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        (p, t)
    }

    #[test]
    fn mesh_section_cube_is_clean() {
        let (p, t) = cube(20.0);
        let m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert!(m.report().is_clean(), "{:?}", m.report());
        assert_eq!(m.points().len(), 8);
        assert_eq!(m.triangles().len(), 12);
        assert_eq!(m.bounds(), [-10.0, -10.0, -10.0, 10.0, 10.0, 10.0]);
        // auto gap: max(1, 5 % of 20)
        assert_eq!(m.mesh_gap(), 1.0);
        // a plane on the top face is nudged off it, as for the B-rep cube
        assert_ne!(m.nudged(Axis::Z, 10.0), 10.0);
        assert_eq!(m.nudged(Axis::Z, 0.0), 0.0);
    }

    #[test]
    fn mesh_section_auto_gap_follows_size() {
        let (p, t) = cube(100.0);
        let m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert!((m.mesh_gap() - 5.0).abs() < 1e-12);
        let m = MeshSection::new(&p, &t, 0.01, Some(0.0)).unwrap();
        assert_eq!(m.mesh_gap(), 0.0);
        assert!(MeshSection::new(&p, &t, 0.01, Some(-1.0)).is_err());
    }

    #[test]
    fn mesh_section_duplicates_counted_either_winding() {
        let (p, mut t) = cube(20.0);
        t.push([0, 2, 1]);
        t.push([0, 1, 2]);
        let m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert_eq!(
            *m.report(),
            MeshReport {
                duplicates: 2,
                ..MeshReport::default()
            }
        );
        assert_eq!(m.triangles().len(), 12);
    }

    #[test]
    fn mesh_section_missing_triangle_leaves_three_open_edges() {
        let (p, mut t) = cube(20.0);
        t.remove(6);
        let m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert_eq!(
            *m.report(),
            MeshReport {
                open_edges: 3,
                ..MeshReport::default()
            }
        );
    }

    #[test]
    fn mesh_section_fin_is_non_manifold() {
        let (mut p, mut t) = cube(20.0);
        p.push([0.0, -20.0, 10.0]);
        // a fin on the edge 4-5: that edge is used three times, the fin's two others once
        t.push([4, 5, 8]);
        let m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert_eq!(m.report().non_manifold_edges, 1);
        assert_eq!(m.report().open_edges, 2);
    }

    #[test]
    fn mesh_section_welds_near_equal_soup() {
        // STL-style soup: every triangle its own three points, jittered below the weld grid
        let (p, t) = cube(20.0);
        let mut soup = Vec::new();
        let mut tris = Vec::new();
        for (k, tri) in t.iter().enumerate() {
            let mut ids = [0_u32; 3];
            for (j, &c) in tri.iter().enumerate() {
                let q = p[c as usize];
                let jitter = if (k + j) % 2 == 0 { 1e-8 } else { -1e-8 };
                ids[j] = soup.len() as u32;
                soup.push(q.map(|x| x + jitter));
            }
            tris.push(ids);
        }
        let m = MeshSection::new(&soup, &tris, 0.01, None).unwrap();
        assert!(m.report().is_clean(), "{:?}", m.report());
        assert_eq!(m.points().len(), 8);
    }

    #[test]
    fn mesh_section_degenerate_triangles_dropped() {
        let (mut p, mut t) = cube(20.0);
        // out of range, two equal corners, zero area (three collinear points)
        p.push([0.0, -10.0, -10.0]);
        t.push([0, 1, 99]);
        t.push([2, 2, 3]);
        t.push([0, 8, 1]);
        let m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert_eq!(
            *m.report(),
            MeshReport {
                degenerate: 3,
                ..MeshReport::default()
            }
        );
        // the unused point does not widen the bounds
        assert_eq!(m.bounds(), [-10.0, -10.0, -10.0, 10.0, 10.0, 10.0]);
    }

    #[test]
    fn mesh_section_refuses_nan_point() {
        let (mut p, t) = cube(20.0);
        p[3][1] = f64::NAN;
        assert!(matches!(
            MeshSection::new(&p, &t, 0.01, None),
            Err(FlatError::Setting { .. })
        ));
    }

    #[test]
    fn mesh_section_bucket_query_equals_brute_force() {
        // deterministic LCG
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        let mut p = Vec::new();
        let mut t = Vec::new();
        for k in 0..2000_u32 {
            // mostly small triangles, every tenth a long one spanning much of the box
            let size = if k % 10 == 0 { 60.0 } else { 3.0 };
            let c = [next() * 100.0 - 50.0, next() * 80.0, next() * 40.0 - 5.0];
            for _ in 0..3 {
                p.push([
                    c[0] + (next() - 0.5) * size,
                    c[1] + (next() - 0.5) * size,
                    c[2] + (next() - 0.5) * size,
                ]);
            }
            t.push([3 * k, 3 * k + 1, 3 * k + 2]);
        }
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert_eq!(m.triangles().len(), 2000, "{:?}", m.report());
        assert!(m.buckets.iter().all(Option::is_none), "buckets are lazy");
        let b = m.bounds();
        let mut total = 0;
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            let i = axis.index();
            let (lo, hi) = (b[i], b[i + 3]);
            let mut planes: Vec<f64> = (0..100)
                .map(|_| lo - 5.0 + next() * (hi - lo + 10.0))
                .collect();
            // the bounds themselves and a triangle corner exactly
            planes.extend([lo, hi, m.points()[m.triangles()[7][0]][i]]);
            for plane in planes {
                let brute: Vec<usize> = m
                    .triangles()
                    .iter()
                    .enumerate()
                    .filter(|(_, tri)| {
                        let c = tri.map(|v| m.points()[v][i]);
                        c[0].min(c[1]).min(c[2]) <= plane && plane <= c[0].max(c[1]).max(c[2])
                    })
                    .map(|(k, _)| k)
                    .collect();
                let got = m.candidates(axis, plane);
                assert_eq!(got, brute, "{axis} = {plane}");
                total += got.len();
            }
            assert!(m.buckets[i].is_some());
        }
        assert!(total > 0);
        // ceil(sqrt(2000)) = 45 slabs
        assert_eq!(m.buckets[0].as_ref().unwrap().count, 45);
    }

    #[test]
    fn mesh_section_bucket_flat_and_empty() {
        // a mesh flat along Z: one slab, every triangle a candidate at its height only
        let p = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]];
        let mut m = MeshSection::new(&p, &[[0, 1, 2]], 0.01, None).unwrap();
        assert_eq!(m.candidates(Axis::Z, 1.0), vec![0]);
        assert!(m.candidates(Axis::Z, 1.5).is_empty());
        assert_eq!(m.buckets[2].as_ref().unwrap().count, 1);
        let mut e = MeshSection::new(&[], &[], 0.01, None).unwrap();
        assert!(e.candidates(Axis::X, 0.0).is_empty());
    }

    #[test]
    fn mesh_section_empty_has_nan_bounds() {
        let m = MeshSection::new(&[], &[], 0.01, None).unwrap();
        assert!(m.bounds().iter().all(|c| c.is_nan()));
        assert!(m.triangles().is_empty());
    }

    /// An octahedron with tips at distance `r` on each axis: 6 corners, 8 outward triangles.
    fn octahedron(r: f64) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let p = vec![
            [r, 0.0, 0.0],
            [0.0, r, 0.0],
            [-r, 0.0, 0.0],
            [0.0, -r, 0.0],
            [0.0, 0.0, r],
            [0.0, 0.0, -r],
        ];
        let t = vec![
            [0, 1, 4],
            [1, 2, 4],
            [2, 3, 4],
            [3, 0, 4],
            [1, 0, 5],
            [2, 1, 5],
            [3, 2, 5],
            [0, 3, 5],
        ];
        (p, t)
    }

    /// Checks that every node of `segs` is used exactly twice with bitwise the same point (a
    /// closed section), and returns the number of distinct nodes.
    fn closed_nodes(segs: &[Segment]) -> usize {
        let mut ends: Vec<Node> = segs.iter().flat_map(|s| s.ends).collect();
        ends.sort_by_key(|n| n.edge);
        let mut nodes = 0;
        for run in ends.chunk_by(|a, b| a.edge == b.edge) {
            assert_eq!(run.len(), 2, "node {:?} used twice", run[0].edge);
            assert_eq!(run[0].at.map(f64::to_bits), run[1].at.map(f64::to_bits));
            nodes += 1;
        }
        nodes
    }

    fn zero_length(segs: &[Segment]) -> usize {
        segs.iter().filter(|s| s.ends[0].at == s.ends[1].at).count()
    }

    #[test]
    fn mesh_section_cut_cube_segment_counts() {
        let (p, t) = cube(20.0);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let on_square = |segs: &[Segment]| {
            segs.iter().flat_map(|s| s.ends).all(|n| {
                let [u, v] = n.at;
                (u.abs().max(v.abs()) - 10.0).abs() < 1e-12
            })
        };
        // through no vertex: the 8 side triangles, 4 vertical edges + 4 side diagonals
        let s = m.cut(Axis::Z, 0.0);
        assert_eq!(s.len(), 8);
        assert_eq!(closed_nodes(&s), 8);
        assert_eq!(zero_length(&s), 0);
        assert!(on_square(&s));
        // on the top face (not nudged): its corners count as above, so the side triangles are
        // cut at the top; the 4 with one top corner give zero-length segments
        let s = m.cut(Axis::Z, 10.0);
        assert_eq!(s.len(), 8);
        assert_eq!(closed_nodes(&s), 8);
        assert_eq!(zero_length(&s), 4);
        assert!(on_square(&s));
        // on the bottom face every corner is above: nothing
        assert!(m.cut(Axis::Z, -10.0).is_empty());
        assert!(m.cut(Axis::Z, 10.5).is_empty());
        // along X the slice coordinates are (y, z)
        let s = m.cut(Axis::X, 3.0);
        assert_eq!(s.len(), 8);
        assert_eq!(closed_nodes(&s), 8);
        assert!(on_square(&s));
        assert!(s.iter().all(|s| s.triangle < m.triangles().len()));
    }

    #[test]
    fn mesh_section_cut_octahedron_segment_counts() {
        let (p, t) = octahedron(10.0);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        // at the equator its 4 corners count as above: the lower 4 triangles give the square
        let s = m.cut(Axis::Z, 0.0);
        assert_eq!(s.len(), 4);
        assert_eq!(closed_nodes(&s), 4);
        assert_eq!(zero_length(&s), 0);
        let mut corners: Vec<[f64; 2]> = s.iter().flat_map(|s| s.ends).map(|n| n.at).collect();
        corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
        corners.dedup();
        assert_eq!(
            corners,
            vec![[-10.0, 0.0], [0.0, -10.0], [0.0, 10.0], [10.0, 0.0]]
        );
        // halfway up: a diamond |u| + |v| = 5 from the upper 4 triangles
        let s = m.cut(Axis::Z, 5.0);
        assert_eq!(s.len(), 4);
        assert_eq!(closed_nodes(&s), 4);
        assert!(s
            .iter()
            .flat_map(|s| s.ends)
            .all(|n| (n.at[0].abs() + n.at[1].abs() - 5.0).abs() < 1e-12));
        // at the top tip: 4 zero-length segments there, still closed, never a refusal
        let s = m.cut(Axis::Z, 10.0);
        assert_eq!(s.len(), 4);
        assert_eq!(closed_nodes(&s), 4);
        assert_eq!(zero_length(&s), 4);
        assert!(s.iter().flat_map(|s| s.ends).all(|n| n.at == [0.0, 0.0]));
        // at the bottom tip every corner is above: nothing
        assert!(m.cut(Axis::Z, -10.0).is_empty());
        // along X the slice coordinates are (y, z): the tips at y = ±10, z = ±10
        let s = m.cut(Axis::X, 0.0);
        assert_eq!(s.len(), 4);
        assert_eq!(closed_nodes(&s), 4);
        let mut corners: Vec<[f64; 2]> = s.iter().flat_map(|s| s.ends).map(|n| n.at).collect();
        corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
        corners.dedup();
        assert_eq!(
            corners,
            vec![[-10.0, 0.0], [0.0, -10.0], [0.0, 10.0], [10.0, 0.0]]
        );
    }
}
