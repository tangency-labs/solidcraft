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
//! vertex on the plane. As a [`Sectioner`], the segments are chained into closed rings through
//! their shared nodes and filled even-odd, like the B-rep sectioner's outlines. Open ends are
//! paired closest first and joined by straight lines: silently within [`JOIN`], counted
//! ([`Bridged`]) within the `mesh_gap` setting; an end left farther refuses the section
//! ([`FlatError::MeshOpen`]). Each connected component of the mesh (triangles sharing a welded
//! vertex, found once by union-find) is chained, gap-closed and filled on its own, and the
//! components' regions are united: separate shells that interpenetrate (wheels through a body)
//! unite instead of cancelling where they overlap. The rings are thinned within half the chord
//! ([`region::simplify_ring`]), pieces under [`MIN_PIECE_AREA`] dropped, and the points held to
//! [`MAX_SECTION_SAMPLES`]. The last [`MEMO_SIZE`] sections are kept, so a style sectioning
//! one plane twice (waffle probing, plated base) cuts it once.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::flat::region;
use std::collections::VecDeque;

use crate::flat::section::{drop_repeats, near, nudge, sorted_coords, MAX_SECTION_SAMPLES};
use crate::flat::slice::{Axis, Sectioner, Warning, MAX_LENGTH, MESH_GAP_LIMIT};
use crate::flat::{FlatError, FlatResult, Region, Ring, P2};
use crate::math::det;

/// How close (mm) two points of a ring must be to repeat each other (the B-rep sectioner's):
/// the zero-length segments of a plane through a vertex.
const REPEAT: f64 = 1e-9;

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

/// Open ends at most this far apart (mm) are joined silently: the micro gaps a weld cell
/// boundary or a dropped sliver triangle leaves.
pub const JOIN: f64 = 1e-3;

/// The most open ends a section may have; more refuse it (the mesh is mostly holes there).
pub const MAX_OPEN_ENDS: usize = 2_000;

/// The most slabs a per-axis bucket index has.
const MAX_SLABS: usize = 4096;

/// The section rings are thinned within this share of the chord: a mesh section is exact (no
/// curve tracing or sampling error to share the chord with), so half of it goes to thinning
/// the thousands of tiny segments of a scan.
const THIN_SHARE: f64 = 0.5;

/// Pieces of a section with less material than this (mm²) are dropped: bridged scan noise.
pub const MIN_PIECE_AREA: f64 = 1e-6;

/// How many of the last sections are kept for a repeated plane.
pub const MEMO_SIZE: usize = 4;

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
    /// Each kept triangle's connected component (numbered in order of first triangle).
    component: Vec<usize>,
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
    /// The gaps wider than [`JOIN`] the last section bridged.
    bridged: Bridged,
    /// The [`Warning::GapsClosed`] of the sections since the warnings were last taken.
    gap_warnings: Vec<Warning>,
    /// Whether [`Warning::MeshRepaired`] was taken already.
    repair_told: bool,
    /// The last [`MEMO_SIZE`] sections, oldest first.
    memo: VecDeque<Memo>,
}

/// A section kept for a repeated plane: the axis and position asked for (its bits), the
/// region and the gaps it bridged.
#[derive(Clone, Debug)]
struct Memo {
    axis: Axis,
    at: u64,
    region: Region,
    bridged: Bridged,
}

/// The gaps wider than [`JOIN`] a section bridged with straight lines.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bridged {
    /// How many.
    pub gaps: usize,
    /// The widest (mm); 0 when none.
    pub widest: f64,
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
        if mesh_gap.is_some_and(|g| !(0.0..=MAX_LENGTH).contains(&g)) {
            return Err(FlatError::Setting {
                name: "mesh_gap",
                limit: MESH_GAP_LIMIT,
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
        let component = components(points.len(), &kept);
        Ok(MeshSection {
            points,
            triangles: kept,
            component,
            report,
            bounds,
            sorted,
            chord,
            mesh_gap,
            buckets: [None, None, None],
            bridged: Bridged::default(),
            gap_warnings: Vec::new(),
            repair_told: false,
            memo: VecDeque::new(),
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

    /// Each kept triangle's connected component (triangles sharing a welded vertex are one),
    /// numbered from 0 in order of their first triangle.
    #[must_use]
    pub fn components(&self) -> &[usize] {
        &self.component
    }

    /// The gaps wider than [`JOIN`] the last successful section bridged (none before the first).
    #[must_use]
    pub fn bridged(&self) -> Bridged {
        self.bridged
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

impl MeshSection {
    /// Notes the gaps the section at `axis = at` bridged: [`MeshSection::bridged`] and, when
    /// any, a [`Warning::GapsClosed`].
    fn record(&mut self, axis: Axis, at: f64, bridged: Bridged) {
        self.bridged = bridged;
        if bridged.gaps > 0 {
            self.gap_warnings.push(Warning::GapsClosed {
                axis,
                at,
                gaps: bridged.gaps,
                widest: bridged.widest,
            });
        }
    }
}

impl Sectioner for MeshSection {
    fn bounds(&self) -> [f64; 6] {
        self.bounds
    }

    /// The section at the nudged position ([`MeshSection::nudged`]): the cut segments of each
    /// connected component chained into rings (open ends paired within the component) and filled
    /// even-odd, then the components' regions united, pieces under [`MIN_PIECE_AREA`] dropped.
    /// The rings are thinned within half the chord. A plane among the last [`MEMO_SIZE`] asked
    /// for is answered from the memo (its gap warning repeated). Its errors name the position
    /// asked for.
    ///
    /// # Errors
    /// [`FlatError::Setting`] for `at` not finite or a million mm or more from the origin;
    /// [`FlatError::MeshOpen`] when an open end is left farther than `mesh_gap` from any other
    /// unpaired one (its gap the `mesh_gap` that pairs that component's ends), or there are
    /// more than [`MAX_OPEN_ENDS`]; [`FlatError::TooBig`] for more
    /// than [`MAX_SECTION_SAMPLES`] points in the thinned rings.
    fn section(&mut self, axis: Axis, at: f64) -> FlatResult<Region> {
        if !(at.is_finite() && at.abs() < region::KM) {
            return Err(FlatError::Setting {
                name: "section position",
                limit: "finite and less than 1000000 mm from the origin",
            });
        }
        let key = at.to_bits();
        let hit = self
            .memo
            .iter()
            .find(|m| m.axis == axis && m.at == key)
            .map(|m| (m.region.clone(), m.bridged));
        if let Some((region, bridged)) = hit {
            self.record(axis, at, bridged);
            return Ok(region);
        }
        let plane = self.nudged(axis, at);
        let mut segments = self.cut(axis, plane);
        let component = |s: &Segment| {
            self.component
                .get(s.triangle)
                .copied()
                .unwrap_or(usize::MAX)
        };
        // stable: one component keeps the cut order, so its rings are as without components
        segments.sort_by_key(component);
        let mut regions: Vec<Region> = Vec::new();
        let mut bridged = Bridged::default();
        let mut budget = MAX_SECTION_SAMPLES;
        let tol = self.chord * THIN_SHARE;
        for group in segments.chunk_by(|a, b| component(a) == component(b)) {
            let (rings, b) = chain(group, self.mesh_gap).map_err(|gap| FlatError::MeshOpen {
                axis,
                at,
                gap,
                limit: self.mesh_gap,
            })?;
            bridged.gaps += b.gaps;
            bridged.widest = bridged.widest.max(b.widest);
            let rings: Vec<Ring> = rings
                .iter()
                .map(|r| region::simplify_ring(r, tol))
                .collect();
            let points: usize = rings.iter().map(Vec::len).sum();
            budget = budget
                .checked_sub(points)
                .ok_or(FlatError::TooBig("section sample points"))?;
            regions.push(region::from_rings(&rings, true));
        }
        let united = if regions.len() > 1 {
            region::union_all(&regions)
        } else {
            regions.pop().unwrap_or_default()
        };
        let result = region::pieces(&united, MIN_PIECE_AREA);
        self.record(axis, at, bridged);
        if self.memo.len() >= MEMO_SIZE {
            self.memo.pop_front();
        }
        self.memo.push_back(Memo {
            axis,
            at: key,
            region: result.clone(),
            bridged,
        });
        Ok(result)
    }

    /// [`Warning::MeshRepaired`] the first time when the mesh was not clean, then the
    /// [`Warning::GapsClosed`] of each section since the last call, in order.
    fn take_warnings(&mut self) -> Vec<Warning> {
        let mut out = Vec::new();
        if !self.repair_told && !self.report.is_clean() {
            let r = self.report;
            out.push(Warning::MeshRepaired {
                duplicates: r.duplicates,
                degenerate: r.degenerate,
                non_manifold_edges: r.non_manifold_edges,
                open_edges: r.open_edges,
            });
        }
        self.repair_told = true;
        out.append(&mut self.gap_warnings);
        out
    }
}

/// A node of the section: its point and the segments ending there.
type Joint = (P2, Vec<usize>);

/// `segments` chained into closed rings through their shared nodes (found by sorting the ends
/// by edge, no hashing). The pairing at a node with more than two segments (a non-manifold
/// edge) is arbitrary: the even-odd region of closed rings depends only on the segments, not on
/// how they are chained. Open ends (nodes with an odd number of segments) are paired first
/// ([`pair_open_ends`]) and each pair joined by a straight segment. Repeated points
/// (zero-length segments) are dropped after the walk, and rings left with fewer than 3 points.
///
/// # Errors
/// The `mesh_gap` (mm) that would pair the open ends ([`pair_open_ends`]).
fn chain(segments: &[Segment], mesh_gap: f64) -> Result<(Vec<Ring>, Bridged), f64> {
    let mut ends: Vec<(Node, usize, usize)> = segments
        .iter()
        .enumerate()
        .flat_map(|(s, g)| {
            let [a, b] = g.ends;
            [(a, s, 0), (b, s, 1)]
        })
        .collect();
    ends.sort_by_key(|(n, _, _)| n.edge);
    let mut nodes: Vec<Joint> = Vec::new();
    // each segment's two nodes (indices into `nodes`)
    let mut node_of = vec![[usize::MAX; 2]; segments.len()];
    let mut last: Option<[usize; 2]> = None;
    for (n, s, k) in ends {
        if last != Some(n.edge) {
            nodes.push((n.at, Vec::new()));
            last = Some(n.edge);
        }
        let id = nodes.len().saturating_sub(1);
        if let Some((_, segs)) = nodes.last_mut() {
            segs.push(s);
        }
        if let Some(slot) = node_of.get_mut(s).and_then(|e| e.get_mut(k)) {
            *slot = id;
        }
    }
    let odd: Vec<(usize, P2)> = nodes
        .iter()
        .enumerate()
        .filter(|(_, (_, segs))| segs.len() & 1 == 1)
        .map(|(id, (p, _))| (id, *p))
        .collect();
    let (pairs, bridged) = pair_open_ends(&odd, mesh_gap)?;
    // each pair becomes a straight segment after the cut ones
    for [a, b] in pairs {
        let s = node_of.len();
        node_of.push([a, b]);
        for id in [a, b] {
            if let Some((_, segs)) = nodes.get_mut(id) {
                segs.push(s);
            }
        }
    }
    let point = |id: usize| nodes.get(id).map(|(p, _)| *p);
    let mut used = vec![false; node_of.len()];
    let mut cursor = vec![0usize; nodes.len()];
    let mut rings = Vec::new();
    for (s0, &[start, first]) in node_of.iter().enumerate() {
        match used.get_mut(s0) {
            Some(u) if !*u => *u = true,
            _ => continue,
        }
        let mut at = first;
        let mut ring: Ring = [start, at].into_iter().filter_map(point).collect();
        // every node has an even number of segments, so the walk ends back at `start`
        while at != start {
            let Some(s) = take_unused(&nodes, &mut cursor, &mut used, at) else {
                break;
            };
            let [a, b] = node_of.get(s).copied().unwrap_or([at, at]);
            at = if a == at { b } else { a };
            ring.extend(point(at));
        }
        let mut ring = drop_repeats(ring);
        while ring.len() > 1
            && ring
                .first()
                .zip(ring.last())
                .is_some_and(|(f, l)| near(*f, *l, REPEAT))
        {
            ring.pop();
        }
        if ring.len() >= 3 {
            rings.push(ring);
        }
    }
    Ok((rings, bridged))
}

/// The open ends `odd` (node id and point) paired greedily, closest pair first, over the pairs
/// at most `max(mesh_gap, JOIN)` apart, with the count and widest of the pairs wider than
/// [`JOIN`]. Pairs within [`JOIN`] are the micro gaps of welding and dropped slivers.
///
/// # Errors
/// When an end is left unpaired: the smallest `mesh_gap` (mm) that pairs them all, the widest
/// pair the same pairing uses with no limit (that `mesh_gap` makes the same pairs); infinite
/// when even that leaves one. For more than [`MAX_OPEN_ENDS`] ends, the gap from the first one
/// to its nearest other end.
fn pair_open_ends(odd: &[(usize, P2)], mesh_gap: f64) -> Result<(Vec<[usize; 2]>, Bridged), f64> {
    let dist = |[x, y]: P2, [qx, qy]: P2| det::hypot(qx - x, qy - y);
    if odd.len() > MAX_OPEN_ENDS {
        let gap = odd.split_first().map_or(f64::INFINITY, |(&(_, p), rest)| {
            rest.iter()
                .map(|&(_, q)| dist(p, q))
                .fold(f64::INFINITY, f64::min)
        });
        return Err(gap);
    }
    let (pairs, bridged, closed) = pair_closest_first(odd, mesh_gap.max(JOIN));
    if closed {
        return Ok((pairs, bridged));
    }
    let (_, needed, closed) = pair_closest_first(odd, f64::INFINITY);
    Err(if closed { needed.widest } else { f64::INFINITY })
}

/// The ends `odd` paired greedily, closest pair first, over the pairs at most `limit` apart:
/// the pairs (node ids), the count and widest of those wider than [`JOIN`], and whether every
/// end was paired.
fn pair_closest_first(odd: &[(usize, P2)], limit: f64) -> (Vec<[usize; 2]>, Bridged, bool) {
    let dist = |[x, y]: P2, [qx, qy]: P2| det::hypot(qx - x, qy - y);
    // (distance, index in `odd`, index in `odd`), in a fixed order for equal distances
    let mut near_pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (i, &(_, p)) in odd.iter().enumerate() {
        for (j, &(_, q)) in odd.iter().enumerate().skip(i + 1) {
            let d = dist(p, q);
            if d <= limit {
                near_pairs.push((d, i, j));
            }
        }
    }
    near_pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut paired = vec![false; odd.len()];
    let mut pairs = Vec::new();
    let mut bridged = Bridged::default();
    for (d, i, j) in near_pairs {
        if paired.get(i).copied().unwrap_or(true) || paired.get(j).copied().unwrap_or(true) {
            continue;
        }
        for k in [i, j] {
            if let Some(f) = paired.get_mut(k) {
                *f = true;
            }
        }
        if let (Some(&(a, _)), Some(&(b, _))) = (odd.get(i), odd.get(j)) {
            pairs.push([a, b]);
        }
        if d > JOIN {
            bridged.gaps += 1;
            bridged.widest = bridged.widest.max(d);
        }
    }
    let closed = paired.iter().all(|&f| f);
    (pairs, bridged, closed)
}

/// The next unused segment at node `at`, marked used; `None` when all are used.
fn take_unused(
    nodes: &[Joint],
    cursor: &mut [usize],
    used: &mut [bool],
    at: usize,
) -> Option<usize> {
    let segs = &nodes.get(at)?.1;
    let c = cursor.get_mut(at)?;
    while let Some(&s) = segs.get(*c) {
        *c += 1;
        if let Some(u) = used.get_mut(s) {
            if !*u {
                *u = true;
                return Some(s);
            }
        }
    }
    None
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

/// Each of `triangles`' connected component, numbered from 0 in order of first triangle:
/// union-find over the `points` welded vertices, a triangle joining its three corners.
fn components(points: usize, triangles: &[[usize; 3]]) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..points).collect();
    for &[a, b, c] in triangles {
        let ra = root(&mut parent, a);
        for v in [b, c] {
            let rv = root(&mut parent, v);
            if let Some(p) = parent.get_mut(rv) {
                *p = ra;
            }
        }
    }
    let mut dense = vec![usize::MAX; points];
    let mut next = 0;
    triangles
        .iter()
        .map(|&[a, _, _]| {
            let r = root(&mut parent, a);
            match dense.get_mut(r) {
                Some(d) if *d != usize::MAX => *d,
                Some(d) => {
                    *d = next;
                    next += 1;
                    *d
                }
                None => usize::MAX,
            }
        })
        .collect()
}

/// The union-find root of `v` in `parent`, halving the path on the way (a vertex out of range
/// is its own root).
fn root(parent: &mut [usize], v: usize) -> usize {
    let mut v = v;
    loop {
        let Some(&p) = parent.get(v) else {
            return v;
        };
        if p == v {
            return v;
        }
        let up = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(v) {
            *slot = up;
        }
        v = up;
    }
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

    /// The area and bounds of two sections agree within `tol`, and both are empty or neither.
    fn same_section(got: &Region, want: &Region, tol: f64, what: &str) {
        assert_eq!(
            got.is_empty(),
            want.is_empty(),
            "{what}: {got:?} vs {want:?}"
        );
        let (a, b) = (region::area(got), region::area(want));
        assert!((a - b).abs() <= tol, "{what}: area {a} vs {b}");
        if let (Some(g), Some(w)) = (region::bounds(got), region::bounds(want)) {
            for (x, y) in g.iter().zip(w) {
                assert!((x - y).abs() <= tol, "{what}: bounds {g:?} vs {w:?}");
            }
        }
    }

    const PLANES: [f64; 6] = [-10.0, -9.999, -3.0, 0.0, 7.5, 10.0];

    fn settings(style: crate::flat::slice::Style) -> crate::flat::slice::FabSettings {
        crate::flat::slice::FabSettings {
            style,
            axis: Axis::Z,
            thickness: 3.0,
            spacing: 0.0,
            count: 3,
            play: 0.2,
            rod_diameter: 8.0,
            rod_at: None,
            dowels: 0,
            dowel_diameter: 6.0,
            wall: 4.0,
            plate_margin: 10.0,
            guide_outline: false,
            min_area: 4.0,
            chord: 0.01,
            mesh_gap: None,
            loose: crate::flat::slice::Loose::Keep,
        }
    }

    #[test]
    fn mesh_section_cube_equals_brep_cube() {
        use crate::flat::section::BrepSection;
        use crate::flat::slice::{make, Style};
        use crate::geom::vector3d::Point3;
        use crate::kernel::Kernel;
        use crate::primitive::api_primitives::create_box;
        let (p, t) = cube(20.0);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(-10.0, -10.0, -10.0), 20.0, 20.0, 20.0).unwrap();
        let mut brep = BrepSection::new(&k, &mut b, 0.01).unwrap();
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            for at in PLANES {
                let got = m.section(axis, at).unwrap();
                let want = brep.section(axis, at).unwrap();
                same_section(&got, &want, 1e-9, &format!("{axis} = {at}"));
            }
        }
        // on the top face the plane is nudged out: nothing; on the bottom face, in: the square
        assert!(m.section(Axis::Z, 10.0).unwrap().is_empty());
        assert!((region::area(&m.section(Axis::Z, -10.0).unwrap()) - 400.0).abs() < 1e-9);
        assert!(m.section(Axis::Z, 50.0).unwrap().is_empty());
        assert!(matches!(
            m.section(Axis::Z, f64::NAN),
            Err(FlatError::Setting { .. })
        ));
        for style in [Style::Stacked, Style::Waffle] {
            let s = settings(style);
            let got = make(&mut m, &s).unwrap();
            let want = make(&mut brep, &s).unwrap();
            assert_eq!(got.parts.len(), want.parts.len(), "{style:?}");
            for (g, w) in got.parts.iter().zip(&want.parts) {
                assert_eq!(g.name, w.name);
                let (a, b) = (region::shape_area(&g.shape), region::shape_area(&w.shape));
                assert!((a - b).abs() < 1e-6, "{style:?} {}: {a} vs {b}", g.name);
            }
        }
    }

    #[test]
    fn mesh_section_inconsistent_winding_changes_nothing() {
        let (p, t) = cube(20.0);
        let flipped: Vec<[u32; 3]> = t
            .iter()
            .enumerate()
            .map(|(i, &[a, b, c])| if i % 2 == 0 { [a, c, b] } else { [a, b, c] })
            .collect();
        let mut plain = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let mut m = MeshSection::new(&p, &flipped, 0.01, None).unwrap();
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            for at in PLANES {
                let got = m.section(axis, at).unwrap();
                let want = plain.section(axis, at).unwrap();
                same_section(&got, &want, 1e-12, &format!("{axis} = {at}"));
            }
        }
    }

    #[test]
    fn mesh_section_vertex_on_plane_is_nudged_never_refused() {
        let (p, t) = octahedron(10.0);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        // the equator holds 4 vertices: nudged up by 0.01 mm, the square |u| + |v| = 9.99
        let square = 2.0 * 9.99 * 9.99;
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            let r = m.section(axis, 0.0).unwrap();
            assert_eq!(r.len(), 1, "{axis}");
            // within the overlay's integer grid rounding
            assert!(
                (region::area(&r) - square).abs() < 1e-6,
                "{axis}: {}",
                region::area(&r)
            );
        }
        // at the top tip the plane is nudged out: nothing
        assert!(m.section(Axis::Z, 10.0).unwrap().is_empty());
        // at the bottom tip it is nudged in by 0.01 mm: a square of 2e-4 mm², nothing to cut
        assert!(region::area(&m.section(Axis::Z, -10.0).unwrap()) < 1e-3);
    }

    /// `b` moved by `d`, its triangles after `a`'s points.
    fn joined(
        (mut p, mut t): (Vec<[f64; 3]>, Vec<[u32; 3]>),
        (q, u): (Vec<[f64; 3]>, Vec<[u32; 3]>),
        d: [f64; 3],
    ) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let n = p.len() as u32;
        p.extend(q.iter().map(|&[x, y, z]| [x + d[0], y + d[1], z + d[2]]));
        t.extend(u.iter().map(|tri| tri.map(|i| i + n)));
        (p, t)
    }

    #[test]
    fn mesh_section_non_manifold_edge_any_pairing() {
        // two cubes sharing the edge x = y = 10: its node has 4 segments
        let (p, t) = joined(cube(20.0), cube(20.0), [20.0, 20.0, 0.0]);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert_eq!(m.report().non_manifold_edges, 1);
        for at in [-3.0, 0.0, 7.5] {
            let r = m.section(Axis::Z, at).unwrap();
            assert!((region::area(&r) - 800.0).abs() < 1e-9, "{at}: {r:?}");
            assert_eq!(region::bounds(&r), Some([-10.0, -10.0, 30.0, 30.0]));
        }
    }

    #[test]
    fn mesh_section_fin_is_bridged_onto_itself() {
        // an outward fin on the edge x = y = 10: its section is a dangling segment from that
        // edge's node (3 segments) to (12.5, 12.5) (1 segment), 3.54 mm; the auto gap (1.25 mm)
        // refuses the layer, a mesh_gap of 3.6 bridges it back onto itself where the fin is
        // that short: the plain square
        let (mut p, mut t) = cube(20.0);
        p.push([15.0, 15.0, 0.0]);
        t.push([2, 6, 8]);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert_eq!(m.report().non_manifold_edges, 1);
        assert_eq!(m.mesh_gap(), 1.25);
        match m.section(Axis::Z, 5.0) {
            Err(FlatError::MeshOpen {
                axis,
                at,
                gap,
                limit,
            }) => {
                assert_eq!((axis, at, limit), (Axis::Z, 5.0, 1.25));
                assert!((gap - det::hypot(2.5, 2.5)).abs() < 1e-12, "{gap}");
            }
            other => panic!("{other:?}"),
        }
        // a plane that misses the fin is the plain square
        assert!((region::area(&m.section(Axis::X, -5.0).unwrap()) - 400.0).abs() < 1e-9);
        let mut m = MeshSection::new(&p, &t, 0.01, Some(3.6)).unwrap();
        for at in [-5.0, 5.0, 7.5] {
            let r = m.section(Axis::Z, at).unwrap();
            assert!((region::area(&r) - 400.0).abs() < 1e-9, "{at}: {r:?}");
            assert_eq!(region::bounds(&r), Some([-10.0, -10.0, 10.0, 10.0]));
            let b = m.bridged();
            assert_eq!(b.gaps, 1, "{at}");
            // the fin's tip at Z = at is 5 * (1 - |at| / 10) mm out along the diagonal
            let reach = 5.0 * (1.0 - at.abs() / 10.0);
            assert!(
                (b.widest - det::hypot(reach, reach)).abs() < 1e-9,
                "{at}: {b:?}"
            );
        }
    }

    #[test]
    fn mesh_section_missing_triangle_is_bridged_within_mesh_gap() {
        // the side x = 10 lost its triangle (1, 2, 6): at Z = z the open ends are (10, z) and
        // (10, 10) on that side, joined by a straight line along it
        let (p, t) = cube(20.0);
        let mut open = t.clone();
        open.remove(6);
        let mut plain = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let mut m = MeshSection::new(&p, &open, 0.01, Some(25.0)).unwrap();
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            for at in PLANES {
                let got = m.section(axis, at).unwrap();
                let want = plain.section(axis, at).unwrap();
                same_section(&got, &want, 1e-9, &format!("{axis} = {at}"));
            }
        }
        m.section(Axis::Z, 0.0).unwrap();
        assert_eq!(
            m.bridged(),
            Bridged {
                gaps: 1,
                widest: 10.0
            }
        );
        // mesh_gap 0 never bridges: the layer is refused, naming the position asked for
        let mut m = MeshSection::new(&p, &open, 0.01, Some(0.0)).unwrap();
        match m.section(Axis::Z, 7.5) {
            Err(FlatError::MeshOpen {
                axis,
                at,
                gap,
                limit,
            }) => {
                assert_eq!((axis, at, limit), (Axis::Z, 7.5, 0.0));
                assert!((gap - 2.5).abs() < 1e-12, "{gap}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn mesh_section_open_base_refused_by_default_bridged_when_raised() {
        // a cube without its bottom, sliced along X: each section is a U whose ends are 20 mm
        // apart, wider than the auto gap (1 mm)
        let (p, mut t) = cube(20.0);
        t.drain(0..2);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        match m.section(Axis::X, -3.0) {
            Err(FlatError::MeshOpen {
                axis,
                at,
                gap,
                limit,
            }) => {
                assert_eq!((axis, at, limit), (Axis::X, -3.0, 1.0));
                assert!((gap - 20.0).abs() < 1e-12, "{gap}");
            }
            other => panic!("{other:?}"),
        }
        let mut m = MeshSection::new(&p, &t, 0.01, Some(25.0)).unwrap();
        for at in [-9.999, -3.0, 0.0, 7.5] {
            let r = m.section(Axis::X, at).unwrap();
            assert!((region::area(&r) - 400.0).abs() < 1e-9, "{at}: {r:?}");
            assert_eq!(m.bridged().gaps, 1);
            assert!((m.bridged().widest - 20.0).abs() < 1e-12);
        }
    }

    #[test]
    fn mesh_section_refusal_names_the_mesh_gap_that_closes_the_layer() {
        // a cube without its bottom and without the top triangle (4, 5, 6), sliced at X = -3:
        // open ends (y, z) = (-10, -10) and (10, -10) 20 mm apart below, (-10, 10) and (-3, 10)
        // 7 mm apart on top. The closest two ends are 7 mm apart, but closing the layer takes
        // the 20 mm pair too: the refusal names 20, and that mesh_gap slices the layer
        let (p, mut t) = cube(20.0);
        t.drain(0..3);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let gap = match m.section(Axis::X, -3.0) {
            Err(FlatError::MeshOpen {
                axis,
                at,
                gap,
                limit,
            }) => {
                assert_eq!((axis, at, limit), (Axis::X, -3.0, 1.0));
                assert!((gap - 20.0).abs() < 1e-12, "{gap}");
                gap
            }
            other => panic!("{other:?}"),
        };
        let mut m = MeshSection::new(&p, &t, 0.01, Some(gap)).unwrap();
        let r = m.section(Axis::X, -3.0).unwrap();
        assert!((region::area(&r) - 400.0).abs() < 1e-9, "{r:?}");
        assert_eq!(
            m.bridged(),
            Bridged {
                gaps: 2,
                widest: 20.0
            }
        );
        // the closest pair's 7 mm alone still leaves the 20 mm one open, and says so
        let mut m = MeshSection::new(&p, &t, 0.01, Some(7.0)).unwrap();
        assert!(matches!(
            m.section(Axis::X, -3.0),
            Err(FlatError::MeshOpen { gap, .. }) if (gap - 20.0).abs() < 1e-12
        ));
    }

    /// Two cubes of side 20 as separate shells, the second moved by `shift`.
    fn two_cubes(shift: [f64; 3]) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let (mut p, mut t) = cube(20.0);
        let (q, s) = cube(20.0);
        let base = p.len() as u32;
        p.extend(
            q.iter()
                .map(|c| [c[0] + shift[0], c[1] + shift[1], c[2] + shift[2]]),
        );
        t.extend(s.iter().map(|tri| tri.map(|i| i + base)));
        (p, t)
    }

    #[test]
    fn mesh_section_interpenetrating_shells_unite() {
        // the cubes overlap in a 10 mm cube: each section is 400 + 400 - 100, not the even-odd 600
        let (p, t) = two_cubes([10.0, 10.0, 10.0]);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        assert!(m.report().is_clean(), "{:?}", m.report());
        let ids = m.components();
        assert_eq!(ids.len(), 24);
        assert!(ids[..12].iter().all(|&c| c == 0), "{ids:?}");
        assert!(ids[12..].iter().all(|&c| c == 1), "{ids:?}");
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            let r = m.section(axis, 3.0).unwrap();
            assert!((region::area(&r) - 700.0).abs() < 1e-6, "{axis}: {r:?}");
            assert_eq!(r.len(), 1, "{axis}: {r:?}");
            // only the first cube
            let r = m.section(axis, -5.0).unwrap();
            assert!((region::area(&r) - 400.0).abs() < 1e-6, "{axis}: {r:?}");
        }
    }

    #[test]
    fn mesh_section_separate_shells_are_separate_pieces() {
        let (p, t) = two_cubes([30.0, 0.0, 0.0]);
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let r = m.section(Axis::Z, 3.0).unwrap();
        assert_eq!(r.len(), 2, "{r:?}");
        assert!((region::area(&r) - 800.0).abs() < 1e-6, "{r:?}");
        // a plane through one cube only
        let r = m.section(Axis::X, 30.0).unwrap();
        assert_eq!(r.len(), 1, "{r:?}");
        assert!((region::area(&r) - 400.0).abs() < 1e-6, "{r:?}");
    }

    #[test]
    fn mesh_section_micro_gap_joined_silently() {
        // triangle (1, 6, 5) uses its own copy of corner 6, 1e-4 mm off: the two crossings of
        // edge 1-6 differ by less than JOIN, joined even with mesh_gap 0 and not counted
        let (mut p, mut t) = cube(20.0);
        p.push([10.0, 10.0, 10.0 - 1e-4]);
        if let Some(tri) = t.get_mut(7) {
            *tri = [1, 8, 5];
        }
        let mut m = MeshSection::new(&p, &t, 0.01, Some(0.0)).unwrap();
        for at in [-3.0, 0.0, 7.5] {
            let r = m.section(Axis::Z, at).unwrap();
            assert!((region::area(&r) - 400.0).abs() < 1e-3, "{at}: {r:?}");
            assert_eq!(m.bridged(), Bridged::default(), "{at}");
        }
    }

    #[test]
    fn mesh_section_make_warns_repair_first_then_once_per_bridged_layer() {
        use crate::flat::slice::{make, PartKind, Style, Warning};
        // the cube of the missing-triangle test, with one face repeated: at Z = z the side
        // x = 10 is open from y = z to y = 10, a gap every stacked layer bridges
        let (p, t) = cube(20.0);
        let mut open = t.clone();
        open.remove(6);
        open.push([0, 2, 1]);
        let mut m = MeshSection::new(&p, &open, 0.01, Some(25.0)).unwrap();
        let res = make(&mut m, &settings(Style::Stacked)).unwrap();
        assert_eq!(
            res.warnings.first(),
            Some(&Warning::MeshRepaired {
                duplicates: 1,
                degenerate: 0,
                non_manifold_edges: 0,
                open_edges: 3,
            }),
            "{:?}",
            res.warnings
        );
        let repaired = res
            .warnings
            .iter()
            .filter(|w| matches!(w, Warning::MeshRepaired { .. }))
            .count();
        assert_eq!(repaired, 1);
        let mut closed: Vec<f64> = Vec::new();
        for w in &res.warnings {
            if let Warning::GapsClosed {
                axis,
                at,
                gaps,
                widest,
            } = w
            {
                assert_eq!((*axis, *gaps), (Axis::Z, 1), "{w:?}");
                assert!((widest - (10.0 - at)).abs() < 1e-9, "{w:?}");
                closed.push(*at);
            }
        }
        let mut layers: Vec<f64> = res
            .parts
            .iter()
            .filter(|q| q.kind == PartKind::Slice)
            .filter_map(|q| q.frame.origin.get(2).copied())
            .collect();
        layers.sort_by(f64::total_cmp);
        closed.sort_by(f64::total_cmp);
        assert!(!layers.is_empty());
        assert_eq!(closed, layers);
        // taken once: a second take has nothing left
        assert!(m.take_warnings().is_empty());
    }

    /// A UV sphere of radius `r` about the origin: `seg` points per latitude ring, `rings`
    /// bands from pole to pole, outward triangles. Ring `k` (1..rings) is at
    /// `z = r cos(pi k / rings)`; point `1 + (k - 1) * seg + i` is point `i` of ring `k`.
    fn uv_sphere(r: f64, seg: u32, rings: u32) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        let mut p = vec![[0.0, 0.0, r]];
        for k in 1..rings {
            let (st, ct) = det::sin_cos(std::f64::consts::PI * f64::from(k) / f64::from(rings));
            for i in 0..seg {
                let (sp, cp) = det::sin_cos(std::f64::consts::TAU * f64::from(i) / f64::from(seg));
                p.push([r * st * cp, r * st * sp, r * ct]);
            }
        }
        p.push([0.0, 0.0, -r]);
        let south = rings.saturating_sub(1) * seg + 1;
        let at = |k: u32, i: u32| 1 + (k - 1) * seg + i % seg;
        let mut t = Vec::new();
        for i in 0..seg {
            t.push([0, at(1, i), at(1, i + 1)]);
            for k in 1..rings.saturating_sub(1) {
                t.push([at(k, i), at(k + 1, i), at(k + 1, i + 1)]);
                t.push([at(k, i), at(k + 1, i + 1), at(k, i + 1)]);
            }
            t.push([south, at(rings - 1, i + 1), at(rings - 1, i)]);
        }
        (p, t)
    }

    /// A deterministic linear congruential generator (Knuth's MMIX constants).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() as usize) % n
        }
    }

    #[test]
    fn mesh_section_scan_like_sphere_matches_clean() {
        let (seg, rings) = (128, 64);
        let (mut p, clean) = uv_sphere(20.0, seg, rings);
        let mut rng = Lcg(7);
        let mut t = clean.clone();
        // three far-apart triangles of the band just above the equator (z in 0..0.98)
        let band = |i: u32| 2 * (31 - 1) + 1 + i * (2 * (rings - 2) + 2);
        for i in [80, 40, 0] {
            t.remove(band(i) as usize);
        }
        for tri in &mut t {
            if rng.below(10) < 3 {
                tri.swap(1, 2);
            }
        }
        let dups = t.len() / 20;
        for _ in 0..dups {
            let k = rng.below(t.len());
            let mut d = t[k];
            if rng.below(2) == 0 {
                d.swap(0, 1);
            }
            t.push(d);
        }
        for i in 0..5 {
            t.push([1 + i, 1 + i, 2 + i]);
        }
        // a fin on a ring edge, flat and outward, 0.5 mm: non-manifold, never crossed
        let (a, b) = (1 + 9 * seg + 3, 1 + 9 * seg + 4);
        let (pa, pb) = (p[a as usize], p[b as usize]);
        let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0, pa[2]];
        let out = 1.0 + 0.5 / det::hypot(mid[0], mid[1]);
        p.push([mid[0] * out, mid[1] * out, mid[2]]);
        t.push([a, b, (p.len() - 1) as u32]);
        for k in (1..t.len()).rev() {
            let j = rng.below(k + 1);
            t.swap(k, j);
        }
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let mut want = MeshSection::new(&p, &clean, 0.01, None).unwrap();
        assert_eq!(
            *m.report(),
            MeshReport {
                duplicates: dups,
                degenerate: 5,
                non_manifold_edges: 1,
                open_edges: 9 + 2,
            }
        );
        let mut layers: Vec<f64> = (-6..=6).map(|k| f64::from(k) * 3.0).collect();
        layers.push(0.5);
        for at in layers {
            let got = m.section(Axis::Z, at).unwrap();
            let clean = want.section(Axis::Z, at).unwrap();
            let (a, c) = (region::area(&got), region::area(&clean));
            assert!(c > 0.0 && (a - c).abs() <= 0.01 * c, "Z = {at}: {a} vs {c}");
            assert_eq!(got.len(), 1, "Z = {at}");
            let w = m.take_warnings();
            let closed: Vec<&Warning> = w
                .iter()
                .filter(|w| matches!(w, Warning::GapsClosed { .. }))
                .collect();
            // Z = 0 is on the equator ring, nudged up into the band of the deleted triangles
            if (0.0..1.0).contains(&at) {
                assert!(
                    matches!(closed.as_slice(), [Warning::GapsClosed { gaps: 3, .. }]),
                    "{w:?}"
                );
            } else {
                assert!(closed.is_empty(), "Z = {at}: {w:?}");
            }
        }
    }

    #[test]
    fn mesh_section_thins_rings_within_half_the_chord() {
        let (p, t) = uv_sphere(20.0, 512, 64);
        let mut fine = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let mut coarse = MeshSection::new(&p, &t, 0.5, None).unwrap();
        let a = fine.section(Axis::Z, 1.0).unwrap();
        let b = coarse.section(Axis::Z, 1.0).unwrap();
        let (na, nb) = (region::point_count(&a), region::point_count(&b));
        // the 512-gon of the fine section loses points under the coarse chord
        assert!(nb < na / 4, "{na} vs {nb}");
        let (aa, ab) = (region::area(&a), region::area(&b));
        let perimeter = std::f64::consts::TAU * 20.0;
        assert!((aa - ab).abs() <= 0.25 * perimeter, "{aa} vs {ab}");
    }

    #[test]
    fn mesh_section_memo_answers_repeated_planes() {
        let (p, t) = cube(20.0);
        let mut open = t.clone();
        open.remove(6);
        let mut m = MeshSection::new(&p, &open, 0.01, Some(25.0)).unwrap();
        let first = m.section(Axis::Z, 3.0).unwrap();
        assert_eq!(m.memo.len(), 1);
        let again = m.section(Axis::Z, 3.0).unwrap();
        assert_eq!(first, again);
        assert_eq!(m.memo.len(), 1);
        // the repeated plane repeats its gap warning; make keeps one per plane
        let w = m.take_warnings();
        let closed = w
            .iter()
            .filter(|w| matches!(w, Warning::GapsClosed { .. }))
            .count();
        assert_eq!(closed, 2, "{w:?}");
        for k in 0..6 {
            m.section(Axis::X, f64::from(k)).unwrap();
        }
        assert_eq!(m.memo.len(), MEMO_SIZE);
        assert!(m.memo.iter().all(|e| e.axis == Axis::X));
        // the same position along another axis is another section
        assert!(m.section(Axis::Y, 3.0).is_ok());
        assert_eq!(m.memo.back().map(|e| e.axis), Some(Axis::Y));
    }

    #[test]
    fn mesh_section_drops_sliver_pieces() {
        // a thin box 20 x 20 x 2 and a separate sliver tetra-box 1e-4 x 1e-4 x 2 beside it
        let (mut p, mut t) = cube(1.0);
        for q in &mut p {
            *q = [q[0] * 20.0, q[1] * 20.0, q[2] * 2.0];
        }
        let (sp, st) = cube(1.0);
        for q in sp {
            p.push([q[0] * 1e-4 + 30.0, q[1] * 1e-4, q[2] * 2.0]);
        }
        t.extend(st.iter().map(|tri| tri.map(|v| v + 8)));
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let r = m.section(Axis::Z, 0.0).unwrap();
        assert_eq!(r.len(), 1);
        assert!((region::area(&r) - 400.0).abs() < 1e-9);
    }

    /// A UV sphere of about 50 000 triangles (radius 20).
    fn big_sphere() -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
        uv_sphere(20.0, 200, 126)
    }

    #[test]
    fn mesh_section_candidates_per_layer_far_fewer_than_triangles() {
        let (p, t) = big_sphere();
        let n = t.len();
        assert!(n > 49_000, "{n}");
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        for k in 0..30 {
            let at = -19.5 + 39.0 * f64::from(k) / 29.0;
            let plane = m.nudged(Axis::Z, at);
            let candidates = m.candidates(Axis::Z, plane).len();
            // the slab the query scans, before its span filter: bucketing, not a full scan
            let scanned = m.buckets[2]
                .as_ref()
                .and_then(|b| b.slabs.get(b.slab(plane)))
                .map_or(usize::MAX, Vec::len);
            assert!(candidates <= scanned, "Z = {at}");
            assert!(scanned * 10 < n, "Z = {at}: {scanned} of {n}");
        }
    }

    /// Run with `cargo test --release -p solidcore --lib -- --ignored mesh_slice_speed`.
    #[test]
    #[ignore = "timing; release builds only"]
    fn mesh_slice_speed() {
        use crate::flat::slice::{make, Style};
        let (p, t) = big_sphere();
        let start = std::time::Instant::now();
        let mut m = MeshSection::new(&p, &t, 0.01, None).unwrap();
        let mut s = settings(Style::Stacked);
        s.thickness = 40.0 / 30.0;
        let res = make(&mut m, &s).unwrap();
        let took = start.elapsed();
        assert!(res.parts.len() >= 25, "{}", res.parts.len());
        assert!(took.as_secs_f64() < 1.0, "{took:?}");
    }
}
