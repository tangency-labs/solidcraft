//! The section of a triangle mesh by a plane square to a model axis, for slicing mesh bodies
//! (STL / PLY imports) directly, defects and all.
//!
//! [`MeshSection::new`] prepares the mesh once: it refuses a point that is not a number, welds
//! vertices on a [`WELD`] grid (an STL is a triangle soup whose corners are not shared), drops
//! degenerate triangles (two equal corners after welding, zero area, or a corner index out of
//! range) and duplicate faces (the same three corners in either winding), and counts open and
//! non-manifold edges into a [`MeshReport`]. It keeps the bounds of the used vertices and their
//! sorted coordinates per axis, so a plane is nudged off the vertices by the same rule as the
//! B-rep sectioner ([`crate::flat::section`]).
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
        })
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
    fn mesh_section_empty_has_nan_bounds() {
        let m = MeshSection::new(&[], &[], 0.01, None).unwrap();
        assert!(m.bounds().iter().all(|c| c.is_nan()));
        assert!(m.triangles().is_empty());
    }
}
