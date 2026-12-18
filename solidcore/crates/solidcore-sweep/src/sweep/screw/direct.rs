//! Direct exact B-rep topology assembly for non-overlapping screw sweeps.
//!
//! For a closed planar profile in one half-plane of the axis with no curve on the axis, every
//! vertex, edge, face, surface and UV trim curve of [`super::sweep_pieces`] is known in closed
//! form before any B-rep entity is created. Assembling the closed manifold solid directly through
//! [`crate::topology::brep::p10::make_topology_from_data`] skips creating and deleting temporary
//! full-turn cylinders, splitting long flank edges across half-turn vertices, and general
//! 3D stitching. Curved profiles use the general construction.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use super::{
    at, bad, joined_knots, max2, min2, path_curve, plane_nearest, profile_step_failed,
    screw_stations, screw_wall, Nurbs, Screw, ScrewSweep, Stations, Walls, OP,
};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::sweep::ProfileCurveStep;
use crate::error::Result;
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::{approx_tol_3d, SmallTopoType, ZONE_TOL_3D};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::surface::cone::Cone;
use crate::surface::plane::Plane;
use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::brep::p10::{
    make_topology_from_data, MakeTopologyOptions, TopologyEnv, HEALER_VERSION,
};
use crate::topology::brep_data::{
    BrepData, DataSourceType, EdgeData, EuData, FaceData, FaceuseData, Keyed, LoopData, RegionData,
    ShellData, TopologyData, VertexData, NO_OBJECT, UNSURE,
};
use crate::topology::loopuse::notify_ref;
use crate::topology::topology::NotifyRecords;
use crate::topology::Brep;

fn undefined_topo() -> TopologyData {
    TopologyData {
        flags: 0,
        user_index1: 0,
        user_index2: 0,
        ..TopologyData::default()
    }
}

/// The index after `i` of a closed loop of `n` (`i < n`): `i + 1`, or 0 after the last. The
/// remainder `(i + 1) % n` without a divisor that could be nought.
fn next_index(i: usize, n: usize) -> usize {
    if i + 1 < n {
        i + 1
    } else {
        0
    }
}

/// 2D straight-line B-spline from `p0` to `p1` parameterized over `ivl`.
fn uv_line(p0: Point2, p1: Point2, ivl: Extent1d) -> Result<Curve> {
    let pts = [Point3::new(p0.x, p0.y, 0.0), Point3::new(p1.x, p1.y, 0.0)];
    let bs = BSplineCurve::create_canonical(&CanonicalData {
        dim: 2,
        degree: 1,
        control_points: &pts,
        form: BSplineCurveForm::PolylineForm,
        knot_multiplicities: &[2, 2],
        knots: &[ivl.min(), ivl.max()],
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;
    Ok(Curve::from(bs))
}

/// The largest cell coordinate [`corners_apart`] bins a corner by: below `2^40` the rounding of a
/// coordinate over the cell width moves it by at most `2^-13` of a cell.
const CORNER_CELL_LIMIT: f64 = 1_099_511_627_776.0;

/// The comparisons [`corners_apart`]'s pair-by-pair scan makes between two cancellation polls.
const CORNER_POLL_PAIRS: usize = 1024;

/// Whether every two of `verts` lie farther apart than `gap`, by the same distance test as
/// comparing every pair. Each corner is compared only with those binned in its own cell and the
/// 26 around it, of a grid `2 gap` wide (in a `BTreeMap`, so the order is the same on every run):
/// two corners within `gap` lie at most half a cell apart on each axis, and with rounding still
/// at most one cell, so no close pair is missed. Until a close pair is found every cell holds
/// corners more than `gap` apart, a bounded few, so the scan costs a map lookup per corner
/// instead of a comparison per pair. Corners off the grid's range (a cell coordinate at or past
/// [`CORNER_CELL_LIMIT`], or not finite), or a `gap` that is not positive, are compared pair by
/// pair as before. Cancellation is polled once per corner, and pair by pair every
/// [`CORNER_POLL_PAIRS`] comparisons too.
fn corners_apart(k: &Kernel, verts: &[Point3], gap: f64) -> Result<bool> {
    let close = |a: Point3, b: Point3| (a - b).length() <= gap;
    let cell = 2.0 * gap;
    let cells: Option<Vec<[i64; 3]>> = if cell > 0.0 && cell.is_finite() {
        verts
            .iter()
            .map(|p| {
                let c = [p.x, p.y, p.z].map(|x| (x / cell).floor());
                c.iter()
                    .all(|x| x.abs() < CORNER_CELL_LIMIT)
                    .then(|| c.map(|x| x as i64))
            })
            .collect()
    } else {
        None
    };
    let Some(cells) = cells else {
        // pair by pair, polled once per corner and every `CORNER_POLL_PAIRS` comparisons
        let mut since_poll = 0_usize;
        for (i, &a) in verts.iter().enumerate() {
            k.check_cancelled(OP)?;
            for &b in verts.iter().skip(i + 1) {
                since_poll = since_poll.saturating_add(1);
                if since_poll >= CORNER_POLL_PAIRS {
                    since_poll = 0;
                    k.check_cancelled(OP)?;
                }
                if close(a, b) {
                    return Ok(false);
                }
            }
        }
        return Ok(true);
    };
    let mut grid: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
    for (i, (&p, &[cx, cy, cz])) in verts.iter().zip(&cells).enumerate() {
        k.check_cancelled(OP)?;
        for dx in -1..=1_i64 {
            for dy in -1..=1_i64 {
                for dz in -1..=1_i64 {
                    // |c| < 2^40: no step leaves i64.
                    let key = [
                        cx.saturating_add(dx),
                        cy.saturating_add(dy),
                        cz.saturating_add(dz),
                    ];
                    for &j in grid.get(&key).map_or(&[][..], Vec::as_slice) {
                        if close(*at(verts, j)?, p) {
                            return Ok(false);
                        }
                    }
                }
            }
        }
        grid.entry([cx, cy, cz]).or_default().push(i);
    }
    Ok(true)
}

/// The distance from `p` to the segment from `a` to `b`, in the meridian plane.
fn point_segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let (px, pz) = (p.0 - a.0, p.1 - a.1);
    let dd = dx * dx + dz * dz;
    let t = if dd > 0.0 {
        ((px * dx + pz * dz) / dd).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (qx, qz) = (px - t * dx, pz - t * dz);
    (qx * qx + qz * qz).sqrt()
}

/// Which side of the line through `a` and `b` the point `c` lies on (twice the signed area).
fn orient(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// Whether the segments `ab` and `cd` stay farther than `gap` apart: they do not cross (each
/// one's ends strictly on opposite sides of the other's line) and no end of one comes within
/// `gap` of the other. Two segments with no end near the other and no crossing are apart by at
/// least the least such end distance.
fn segments_apart(ab: [(f64, f64); 2], cd: [(f64, f64); 2], gap: f64) -> bool {
    let [a, b] = ab;
    let [c, d] = cd;
    let (s_c, s_d) = (orient(a, b, c), orient(a, b, d));
    let (s_a, s_b) = (orient(c, d, a), orient(c, d, b));
    let crossing = ((s_c > 0.0 && s_d < 0.0) || (s_c < 0.0 && s_d > 0.0))
        && ((s_a > 0.0 && s_b < 0.0) || (s_a < 0.0 && s_b > 0.0));
    !crossing
        && point_segment_distance(a, c, d) > gap
        && point_segment_distance(b, c, d) > gap
        && point_segment_distance(c, a, b) > gap
        && point_segment_distance(d, a, b) > gap
}

/// Whether the closed polygon through `pts` (meridian coordinates `(r, z)`, its corners already
/// more than `gap` apart) is simple with room to spare: no two edges that share no corner cross
/// or come within `gap` of each other, and of two edges that share a corner neither's far end
/// comes within `gap` of the other (no fold back along it). Concave loops are simple. The edges
/// are swept in order of their least `r` (ties by index, so the same on every run) against the
/// ones whose `r` range reaches theirs, so a profile of many short edges compares each with its
/// few neighbours, not with every edge; cancellation is polled once per edge. A corner that is
/// not finite is not simple.
fn loop_is_simple(k: &Kernel, pts: &[(f64, f64)], gap: f64) -> Result<bool> {
    let n = pts.len();
    if n < 3 || pts.iter().any(|p| !(p.0.is_finite() && p.1.is_finite())) {
        return Ok(false);
    }
    let edge =
        |i: usize| -> Result<[(f64, f64); 2]> { Ok([*at(pts, i)?, *at(pts, next_index(i, n))?]) };
    let mut order = Vec::new();
    for i in 0..n {
        let [a, b] = edge(i)?;
        order.push((a.0.min(b.0), a.0.max(b.0), i));
    }
    order.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.2.cmp(&q.2)));
    // The edges whose `r` range may still reach the next one's, with their greatest `r`.
    let mut active: Vec<(f64, usize)> = Vec::new();
    for &(lo, hi, i) in &order {
        k.check_cancelled(OP)?;
        active.retain(|&(top, _)| !(top < lo - gap));
        let this = edge(i)?;
        for &(_, j) in &active {
            let other = edge(j)?;
            let apart = if next_index(i, n) == j {
                // `this` ends where `other` starts
                point_segment_distance(this[0], other[0], other[1]) > gap
                    && point_segment_distance(other[1], this[0], this[1]) > gap
            } else if next_index(j, n) == i {
                point_segment_distance(other[0], this[0], this[1]) > gap
                    && point_segment_distance(this[1], other[0], other[1]) > gap
            } else {
                segments_apart(this, other, gap)
            };
            if !apart {
                return Ok(false);
            }
        }
        active.push((hi, i));
    }
    Ok(true)
}

/// Checks if the profile is a clean single closed planar loop in one half-plane of the axis with
/// no curve on the axis, returning `(e_radial, corner_points, signed_area_rz)`.
fn closed_meridian_loop(
    k: &Kernel,
    profile: &[Curve],
    walls: &[Nurbs],
    axial: &[bool],
    m: &Screw,
    reach: f64,
    farthest: Vec3,
    tol: f64,
) -> Result<Option<(Vec3, Vec<Point3>, f64)>> {
    let n = profile.len();
    // Only line segments have a polygonal area determined by their endpoints.
    // Keep curved and rational profiles on the general sweep.
    if n < 3
        || axial.iter().any(|&a| a)
        || walls.iter().any(|w| {
            w.degree != 1
                || w.points.len() != 2
                || w.weights.windows(2).any(|p| matches!(p, [a, b] if a != b))
        })
    {
        return Ok(None);
    }
    let e = if m.offsets.is_empty() {
        farthest * (1.0 / reach)
    } else {
        m.e
    };
    if plane_nearest(walls, m.o, m.k, e, reach).is_none() {
        return Ok(None);
    }
    let mut verts = Vec::new();
    let mut ends_all = Vec::new();
    for curve in profile {
        if !matches!(
            curve.kind(),
            crate::curve::curve::CurveKind::Line(_) | crate::curve::curve::CurveKind::BSpline(_)
        ) {
            return Ok(None);
        }
        let ivl = curve.natural_interval();
        if !(ivl.length() > tol) {
            return Ok(None);
        }
        let ends = curve.ends(k)?;
        verts.push(ends.start);
        ends_all.push(ends);
    }
    for i in 0..n {
        let end_i = at(&ends_all, i)?.end;
        let next_start = at(&ends_all, next_index(i, n))?.start;
        if (end_i - next_start).length() > tol {
            return Ok(None);
        }
    }
    if !corners_apart(k, &verts, 10.0 * tol)? {
        return Ok(None);
    }
    // The caps are built in the meridian plane through the first corner (along `e` and the
    // axis) and given the body's tolerance, as their edges are: every control point of the
    // profile (each curve is the segment between its two) must lie on that plane within it, or
    // a cap's boundary would leave the cap. A section only near the plane goes the general way,
    // which builds each cap on the section's own curves.
    let first = *at(&verts, 0)?;
    let across = e.cross(m.k);
    if walls
        .iter()
        .flat_map(|w| &w.points)
        .any(|&p| !((p - first).dot(across).abs() <= tol))
    {
        return Ok(None);
    }
    // A loop that crosses itself has a signed area too, but caps without a corner at the
    // crossing: only a simple loop is assembled here.
    let meridian: Vec<(f64, f64)> = verts
        .iter()
        .map(|&v| {
            let w = v - m.o;
            (w.dot(e), w.dot(m.k))
        })
        .collect();
    if !loop_is_simple(k, &meridian, 10.0 * tol)? {
        return Ok(None);
    }
    let twice_area = verts
        .iter()
        .zip(verts.iter().cycle().skip(1))
        .map(|(&a, &b)| {
            let (a, b) = (a - m.o, b - m.o);
            a.dot(e) * b.dot(m.k) - b.dot(e) * a.dot(m.k)
        })
        .sum::<f64>();
    if twice_area.abs() <= 1e-12 * reach * reach {
        return Ok(None);
    }
    Ok(Some((e, verts, 0.5 * twice_area)))
}

struct EdgeRec {
    start_v: usize,
    end_v: usize,
    curve: Curve,
    interval: Extent1d,
}

struct GridBuilder<'a> {
    m: &'a Screw,
    profile: &'a [Curve],
    verts: &'a [Point3],
    breaks: &'a [f64],
    pieces: &'a [Stations],
    v_map: BTreeMap<(usize, usize), usize>,
    v_points: Vec<Point3>,
    edges: Vec<EdgeRec>,
    helix_edges: BTreeMap<(usize, usize), usize>,
    prof_edges: BTreeMap<(usize, usize), usize>,
    placements: Vec<Option<Axis2Placement>>,
}

impl<'a> GridBuilder<'a> {
    fn new(
        m: &'a Screw,
        profile: &'a [Curve],
        verts: &'a [Point3],
        breaks: &'a [f64],
        pieces: &'a [Stations],
    ) -> Self {
        Self {
            m,
            profile,
            verts,
            breaks,
            pieces,
            v_map: BTreeMap::new(),
            v_points: Vec::new(),
            edges: Vec::new(),
            helix_edges: BTreeMap::new(),
            prof_edges: BTreeMap::new(),
            placements: vec![None; breaks.len()],
        }
    }

    fn vertex(&mut self, p_idx: usize, b_idx: usize) -> Result<usize> {
        if let Some(&id) = self.v_map.get(&(p_idx, b_idx)) {
            return Ok(id);
        }
        let a = *at(self.breaks, b_idx)?;
        let p = *at(self.verts, p_idx)?;
        let pt = self.m.at(p, a);
        let id = self.v_points.len();
        self.v_points.push(pt);
        self.v_map.insert((p_idx, b_idx), id);
        Ok(id)
    }

    fn helix_edge(&mut self, p_idx: usize, piece_idx: usize) -> Result<usize> {
        if let Some(&id) = self.helix_edges.get(&(p_idx, piece_idx)) {
            return Ok(id);
        }
        let st = at(self.pieces, piece_idx)?;
        let p = *at(self.verts, p_idx)?;
        let c = path_curve(self.m, p, st)?;
        let ivl = c.natural_interval();
        let sv = self.vertex(p_idx, piece_idx)?;
        let ev = self.vertex(p_idx, piece_idx + 1)?;
        let id = self.edges.len();
        self.edges.push(EdgeRec {
            start_v: sv,
            end_v: ev,
            curve: c,
            interval: ivl,
        });
        self.helix_edges.insert((p_idx, piece_idx), id);
        Ok(id)
    }

    fn profile_edge(
        &mut self,
        k: &Kernel,
        c_idx: usize,
        b_idx: usize,
        is_line_cyl: bool,
    ) -> Result<usize> {
        if let Some(&id) = self.prof_edges.get(&(c_idx, b_idx)) {
            return Ok(id);
        }
        let n_prof = self.profile.len();
        let p0_idx = c_idx;
        let p1_idx = next_index(c_idx, n_prof);
        let sv = self.vertex(p0_idx, b_idx)?;
        let ev = self.vertex(p1_idx, b_idx)?;
        let curve = if is_line_cyl {
            Curve::from(Line::create_line_segment(
                3,
                *at(&self.v_points, sv)?,
                *at(&self.v_points, ev)?,
                None,
            )?)
        } else {
            let a = *at(self.breaks, b_idx)?;
            let plc = if let Some(&p) = self.placements.get(b_idx).and_then(|x| x.as_ref()) {
                p
            } else {
                let p = self.m.placement(a);
                if let Some(slot) = self.placements.get_mut(b_idx) {
                    *slot = Some(p);
                }
                p
            };
            let mut copy = at(self.profile, c_idx)?
                .copy(k)
                .map_err(|cause| profile_step_failed(ProfileCurveStep::Copy, cause))?;
            copy.transform(k, &plc, None)
                .map_err(|cause| profile_step_failed(ProfileCurveStep::Place, cause))?;
            copy
        };
        let ivl = curve.natural_interval();
        let id = self.edges.len();
        self.edges.push(EdgeRec {
            start_v: sv,
            end_v: ev,
            curve,
            interval: ivl,
        });
        self.prof_edges.insert((c_idx, b_idx), id);
        Ok(id)
    }
}

struct PendingFace {
    surface: Surface,
    uv_domain: Extent2d,
    outward_same: bool,
    /// `(edge_idx, forward_in_loop, uv_curve)` in CCW order of the face's natural (`Same`) normal.
    loop_edges: Vec<(usize, bool, Option<Curve>)>,
    wall_curve: Option<usize>,
}

/// Attempts direct exact `BrepData` assembly of [`super::sweep_pieces`]. Returns `Ok(None)` when
/// the profile is not a single closed meridian loop, letting the caller use the general builder.
#[allow(clippy::too_many_arguments)]
pub(super) fn try_sweep_pieces_direct(
    k: &mut Kernel,
    profile: &[Curve],
    m: &Screw,
    walls: &[Nurbs],
    curves: &[BSplineCurve],
    radius: &[f64],
    axial: &[bool],
    motion: &ScrewMotion,
    walls_layout: Walls,
    reach: f64,
    farthest: Vec3,
    tolerance: f64,
    tol_b: f64,
) -> Result<Option<ScrewSweep>> {
    let Some((e_radial, verts, signed_area)) =
        closed_meridian_loop(k, profile, walls, axial, m, reach, farthest, tol_b)?
    else {
        return Ok(None);
    };
    let n_prof = profile.len();
    let area_pos = signed_area > 0.0;

    let total = m.total;
    let (breaks, pieces) = screw_stations(m, radius, tolerance)?;
    let n_pieces = pieces.len();
    let joined = walls_layout == Walls::Joined;

    // 2. Partition `pieces` into groups with their piece index ranges.
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut g_start = 0usize;
    while g_start < n_pieces {
        let mut g_end = g_start + 1;
        while joined && g_end < n_pieces {
            let prev = at(&pieces, g_end - 1)?;
            if m.angles.contains(&prev.end) {
                break;
            }
            g_end += 1;
        }
        groups.push((g_start, g_end));
        g_start = g_end;
    }

    // 3. Allocate unique vertices and shared 3D edges on demand.
    let mut grid = GridBuilder::new(m, profile, &verts, &breaks, &pieces);

    // 4. Build all faces (cylinder pieces, walls, caps) with exact UV trim curves.
    let mut pending: Vec<PendingFace> = Vec::new();
    for &(g_start, g_end) in &groups {
        let group = pieces
            .get(g_start..g_end)
            .ok_or_else(|| bad("invalid piece group range"))?;
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let (t0, t1) = (first.start, last.end);
        let const_offset = m.offset(t0) == m.offset(t1);
        for c in 0..n_prof {
            k.check_cancelled(OP)?;
            let r = *at(radius, c)?;
            let p0_idx = c;
            let p1_idx = next_index(c, n_prof);
            if r > 0.0 && const_offset {
                let a_pt = *at(&verts, p0_idx)?;
                let b_pt = *at(&verts, p1_idx)?;
                let dz = (b_pt - a_pt).dot(m.k);
                let dz_pos = dz > 0.0;
                // Natural normal of `Cone` points radially outward (`+e_r`).
                // For `area_pos`, curve outward normal is `+e_r` when `dz > 0`, `-e_r` when `dz < 0`.
                let outward_same = if area_pos { dz_pos } else { !dz_pos };
                for piece_idx in g_start..g_end {
                    k.check_cancelled(OP)?;
                    let st = at(&pieces, piece_idx)?;
                    let offset_at = r + m.offset(st.start);
                    let (a0, a1) = (st.start, st.end);
                    let w = a_pt - m.o;
                    let radial = w - m.k * w.dot(m.k);
                    let e = radial * (1.0 / radial.length());
                    let x = m.turn(e, a0 - 0.25 * TAU);
                    let y = m.k.cross(x);
                    let z0 = min2((a_pt - m.o).dot(m.k), (b_pt - m.o).dot(m.k))
                        + min2(m.lift(a0), m.lift(a1));
                    let z1 = max2((a_pt - m.o).dot(m.k), (b_pt - m.o).dot(m.k))
                        + max2(m.lift(a0), m.lift(a1));
                    let margin = 0.25 * (z1 - z0) + 1e-3;
                    let height = z1 - z0 + 2.0 * margin;
                    let base = m.o + m.k * (z0 - margin);
                    let mut cyl = Cone::new_cylinder_bounded(
                        base, x, y, offset_at, 0.0, 360.0, height, false, false, false,
                    );
                    cyl.make_nurb(k)?;
                    let cyl_dom = cyl.rev().base().natural_uv_domain();

                    let e_a0 = grid.profile_edge(k, c, piece_idx, true)?;
                    let e_a1 = grid.profile_edge(k, c, piece_idx + 1, true)?;
                    let e_ha = grid.helix_edge(p0_idx, piece_idx)?;
                    let e_hb = grid.helix_edge(p1_idx, piece_idx)?;

                    let uv_at = |pt: Point3, deg: f64| -> Result<Point2> {
                        let h_pt = (pt - base).dot(m.k);
                        cyl.convert_uv_from_step_to_nurbs(k, Point2::new(deg, h_pt))
                    };
                    let deg0 = 90.0;
                    let deg1 = 90.0 + (a1 - a0) * (180.0 / PI);
                    let va0 = *at(&grid.v_points, at(&grid.edges, e_a0)?.start_v)?;
                    let vb0 = *at(&grid.v_points, at(&grid.edges, e_a0)?.end_v)?;
                    let va1 = *at(&grid.v_points, at(&grid.edges, e_a1)?.start_v)?;
                    let vb1 = *at(&grid.v_points, at(&grid.edges, e_a1)?.end_v)?;
                    let uv_a0 = uv_line(
                        uv_at(va0, deg0)?,
                        uv_at(vb0, deg0)?,
                        at(&grid.edges, e_a0)?.interval,
                    )?;
                    let uv_a1 = uv_line(
                        uv_at(va1, deg1)?,
                        uv_at(vb1, deg1)?,
                        at(&grid.edges, e_a1)?.interval,
                    )?;

                    // Use `Surface::drop_curve` so cylinder-piece helical trims keep the exact
                    // rational-quadratic pullback (#22930, proved without bisection <= 1e-10).
                    let cyl_surface = Surface::from(cyl);
                    let drop_helix = |eid: usize| -> Result<Option<Curve>> {
                        let edge = at(&grid.edges, eid)?;
                        let mut dropped = cyl_surface
                            .drop_curve::<NoObject>(
                                k,
                                &cyl_dom,
                                &edge.curve,
                                &edge.interval,
                                tol_b,
                                false,
                                None,
                                false,
                            )?
                            .uv_curves;
                        Ok(if dropped.len() == 1 {
                            dropped.pop()
                        } else {
                            None
                        })
                    };
                    let (Some(uv_ha), Some(uv_hb)) = (drop_helix(e_ha)?, drop_helix(e_hb)?) else {
                        // A split pullback needs the general seam topology.
                        return Ok(None);
                    };

                    // CCW loop in Cone (u = angle, v = height):
                    let loop_edges = if dz_pos {
                        // a is bottom (z_a < z_b), b is top
                        vec![
                            (e_ha, true, Some(uv_ha)),
                            (e_a1, true, Some(uv_a1)),
                            (e_hb, false, Some(uv_hb)),
                            (e_a0, false, Some(uv_a0)),
                        ]
                    } else {
                        // b is bottom (z_b < z_a), a is top
                        vec![
                            (e_hb, true, Some(uv_hb)),
                            (e_a1, false, Some(uv_a1)),
                            (e_ha, false, Some(uv_ha)),
                            (e_a0, true, Some(uv_a0)),
                        ]
                    };
                    pending.push(PendingFace {
                        surface: cyl_surface,
                        uv_domain: cyl_dom,
                        outward_same,
                        loop_edges,
                        wall_curve: Some(c),
                    });
                }
                continue;
            }

            // General / flank B-spline wall across `group`.
            let wall = at(walls, c)?;
            let nurbs = at(curves, c)?;
            let net = screw_wall(m, wall, group)?;
            let domain = net.natural_uv_domain();
            let (stations, _) = joined_knots(group);
            let halves: Vec<f64> = group
                .iter()
                .flat_map(|st| std::iter::repeat_n(st.half, st.spans()))
                .collect();
            let mut surface = Surface::from(net);
            let def = ProceduralSweep::create(nurbs, motion.clone(), &stations, &halves)?;
            surface.set_sweep_definition(def);

            let u0 = domain.u_interval().min();
            let u1 = domain.u_interval().max();
            let e_start = grid.profile_edge(k, c, g_start, false)?;
            let e_end = grid.profile_edge(k, c, g_end, false)?;
            let mut loop_edges = Vec::new();
            // Bottom: u0 -> u1 at v = t0
            loop_edges.push((
                e_start,
                true,
                Some(uv_line(
                    Point2::new(u0, t0),
                    Point2::new(u1, t0),
                    at(&grid.edges, e_start)?.interval,
                )?),
            ));
            // Right: u = u1, v: t0 -> t1 split at every piece in `group`
            for piece_idx in g_start..g_end {
                let st = at(&pieces, piece_idx)?;
                let eh = grid.helix_edge(p1_idx, piece_idx)?;
                loop_edges.push((
                    eh,
                    true,
                    Some(uv_line(
                        Point2::new(u1, st.start),
                        Point2::new(u1, st.end),
                        at(&grid.edges, eh)?.interval,
                    )?),
                ));
            }
            // Top: u1 -> u0 at v = t1
            loop_edges.push((
                e_end,
                false,
                Some(uv_line(
                    Point2::new(u0, t1),
                    Point2::new(u1, t1),
                    at(&grid.edges, e_end)?.interval,
                )?),
            ));
            // Left: u = u0, v: t1 -> t0 reversed across `group`
            for piece_idx in (g_start..g_end).rev() {
                let st = at(&pieces, piece_idx)?;
                let eh = grid.helix_edge(p0_idx, piece_idx)?;
                loop_edges.push((
                    eh,
                    false,
                    Some(uv_line(
                        Point2::new(u0, st.start),
                        Point2::new(u0, st.end),
                        at(&grid.edges, eh)?.interval,
                    )?),
                ));
            }
            // Wall natural normal (`du x dv`) points inward when `area_pos`, outward when `!area_pos`.
            pending.push(PendingFace {
                surface,
                uv_domain: domain,
                outward_same: !area_pos,
                loop_edges,
                wall_curve: Some(c),
            });
        }
    }

    // 5. Build the start and end planar caps using the exact same profile edges.
    for (is_start, b_idx, angle) in [(true, 0usize, 0.0), (false, n_pieces, total)] {
        let cap_origin = m.at(*at(&verts, 0)?, angle);
        let e_turned = m.turn(e_radial, angle);
        let (x_axis, y_axis) = if is_start {
            // `x x y = e x k = -e_theta` (outward at start cap)
            (e_turned, m.k)
        } else {
            // `x x y = k x e_turned = +e_theta_turned` (outward at end cap)
            (m.k, e_turned)
        };
        let plane = Plane::create_canonical(&Axis2Placement::new(cap_origin, x_axis, y_axis))?;
        let mut u_min = f64::INFINITY;
        let mut u_max = f64::NEG_INFINITY;
        let mut v_min = f64::INFINITY;
        let mut v_max = f64::NEG_INFINITY;
        for w in walls {
            for &p in &w.points {
                let q = m.at(p, angle) - cap_origin;
                let u = q.dot(x_axis);
                let v = q.dot(y_axis);
                u_min = min2(u_min, u);
                u_max = max2(u_max, u);
                v_min = min2(v_min, v);
                v_max = max2(v_max, v);
            }
        }
        let pad = 0.25 * max2(u_max - u_min, v_max - v_min) + 1e-2;
        let cap_dom = Extent2d::from_bounds(u_min - pad, v_min - pad, u_max + pad, v_max + pad);

        let mut loop_edges = Vec::new();
        // Swapping the cap axes at the far end reverses the winding.
        let forward = area_pos == is_start;
        for i in 0..n_prof {
            let c = if forward { i } else { n_prof - 1 - i };
            let eid = *grid
                .prof_edges
                .get(&(c, b_idx))
                .ok_or_else(|| bad("missing cap edge"))?;
            loop_edges.push((eid, forward, None));
        }
        // Plane natural normal ALWAYS points outward by construction (`x_axis x y_axis`).
        pending.push(PendingFace {
            surface: Surface::from(plane),
            uv_domain: cap_dom,
            outward_same: true,
            loop_edges,
            wall_curve: None,
        });
    }

    let v_points = grid.v_points;
    let edges = grid.edges;

    // 6. Verify every edge is used exactly twice with opposite outer-shell orientations, then
    //    populate `BrepData` and call `make_topology_from_data`.
    let n_faces = pending.len();
    let n_edges = edges.len();
    let mut edge_uses: Vec<Vec<(usize, bool, bool)>> = vec![Vec::new(); n_edges];
    let mut eu_total = 0usize;
    for f in &pending {
        for &(eid, fwd, _) in &f.loop_edges {
            let slot = edge_uses
                .get_mut(eid)
                .ok_or_else(|| bad("edge index out of bounds"))?;
            slot.push((eu_total, f.outward_same, fwd));
            eu_total += 1;
        }
    }

    // Precompute radial next links for every edgeuse.
    // For a 2-face manifold edge shared by `(eu0, out_same0)` and `(eu1, out_same1)`:
    // Cycle is `outer0 -> inner0 -> inner1 -> outer1 -> outer0`.
    let mut next_eu_arr = vec![0i64; eu_total];
    let mut mate_next_arr = vec![0i64; eu_total];
    let mut prim_eu_arr = vec![NO_OBJECT as i64; n_edges];
    for (eid, uses) in edge_uses.iter().enumerate() {
        let &[(eu0, out0, fwd0), (eu1, out1, fwd1)] = uses.as_slice() else {
            return Ok(None);
        };
        if (out0 == fwd0) == (out1 == fwd1) {
            return Ok(None);
        }
        let i0 = eu0 as i64;
        let i1 = eu1 as i64;
        // Signed edgeuse index: `+i` = Same (`eu1`), `-i - 1` = Opposite (`eu2`).
        let outer0 = if out0 { i0 } else { -i0 - 1 };
        let inner1 = if out1 { -i1 - 1 } else { i1 };
        // `eu0`: enters on `outer0` (`this_top0 = out0`), exits to `inner1`.
        if out0 {
            *next_eu_arr.get_mut(eu0).ok_or_else(|| bad("eu0"))? = -i0 - 1;
            *mate_next_arr.get_mut(eu0).ok_or_else(|| bad("eu0"))? = inner1;
        } else {
            *mate_next_arr.get_mut(eu0).ok_or_else(|| bad("eu0"))? = i0;
            *next_eu_arr.get_mut(eu0).ok_or_else(|| bad("eu0"))? = inner1;
        }
        // `eu1`: enters on `inner1` (`this_top1 = !out1`), exits to `outer0`.
        if out1 {
            *mate_next_arr.get_mut(eu1).ok_or_else(|| bad("eu1"))? = i1;
            *next_eu_arr.get_mut(eu1).ok_or_else(|| bad("eu1"))? = outer0;
        } else {
            *next_eu_arr.get_mut(eu1).ok_or_else(|| bad("eu1"))? = -i1 - 1;
            *mate_next_arr.get_mut(eu1).ok_or_else(|| bad("eu1"))? = outer0;
        }
        *prim_eu_arr.get_mut(eid).ok_or_else(|| bad("eid"))? = outer0;
    }

    let zone = if tol_b > 0.0 { tol_b } else { ZONE_TOL_3D };
    let mut d = BrepData::new(UNSURE, DataSourceType::Usd);
    d.set_healer_version(HEALER_VERSION);
    d.zone_tol_3d = zone;
    d.approx_tol_3d = approx_tol_3d(k, SmallTopoType::default());
    d.start_region = 0;
    d.num_regions = 2;
    d.color = Vec3::new(0.0, 0.0, 0.0);
    d.is_geom_borrowed = false;
    let mut next_key = 0u64;
    let mut key = || {
        next_key += 1;
        ObjectKey(next_key)
    };

    // Region 0 (infinite void, shell 0) and Region 1 (bounded solid, shell 1).
    d.regions.push(RegionData {
        start_shell: 0,
        num_shells: 1,
        is_void: 1,
        topology: undefined_topo(),
    });
    d.regions.push(RegionData {
        start_shell: 1,
        num_shells: 1,
        is_void: 0,
        topology: undefined_topo(),
    });
    d.shells.push(ShellData {
        shell_type: 0,
        faceuse_start: 0,
        num_faceuses: n_faces as u64,
        topology: undefined_topo(),
        ..ShellData::default()
    });
    d.shells.push(ShellData {
        shell_type: 0,
        faceuse_start: n_faces as u64,
        num_faceuses: n_faces as u64,
        topology: undefined_topo(),
        ..ShellData::default()
    });
    for (fi, f) in pending.iter().enumerate() {
        d.faceuses.push(FaceuseData {
            face: fi as u64,
            orientation: i32::from(f.outward_same),
            topology: undefined_topo(),
        });
    }
    for (fi, f) in pending.iter().enumerate() {
        d.faceuses.push(FaceuseData {
            face: fi as u64,
            orientation: i32::from(!f.outward_same),
            topology: undefined_topo(),
        });
    }

    // Vertices.
    for &pt in &v_points {
        d.vertices.push(VertexData {
            zone_tol_3d: zone,
            point: Vec3::new(pt.x, pt.y, pt.z),
            topology: undefined_topo(),
        });
    }

    // Edges & 3D curves.
    for (eid, er) in edges.into_iter().enumerate() {
        let curve_idx = d.curves_3d.len() as u64;
        d.curves_3d.push(Keyed {
            key: key(),
            object: er.curve,
        });
        d.edges.push(EdgeData {
            zone_tol_3d: zone,
            interval: er.interval,
            curve: curve_idx,
            start_vertex: er.start_v as u64,
            end_vertex: er.end_v as u64,
            prim_eu: *at(&prim_eu_arr, eid)?,
            topology: undefined_topo(),
        });
    }

    // Faces, loops, edgeuses & UV trim curves.
    let mut wall_map: Vec<(usize, usize)> = Vec::new();
    let mut eu_idx = 0usize;
    for (fi, f) in pending.into_iter().enumerate() {
        if let Some(c) = f.wall_curve {
            wall_map.push((fi, c));
        }
        let surf_idx = d.surfaces.len() as u64;
        d.surfaces.push(Keyed {
            key: key(),
            object: f.surface,
        });
        let loop_idx = d.loops.len() as u64;
        d.faces.push(FaceData {
            zone_tol_3d: zone,
            surface: surf_idx,
            start_loop: loop_idx,
            num_loops: 1,
            uv_domain: f.uv_domain,
            rectangular_trim: UNSURE,
            topology: undefined_topo(),
        });
        d.loops.push(LoopData {
            loop_type: 0,
            start_eu: eu_idx as u64,
            num_eu: f.loop_edges.len() as u64,
            topology: undefined_topo(),
            ..LoopData::default()
        });
        for (eid, fwd, uv_curve) in f.loop_edges {
            let uv_idx = if let Some(uv) = uv_curve {
                let idx = d.uv_curves.len() as u64;
                d.uv_curves.push(Keyed {
                    key: key(),
                    object: uv,
                });
                idx
            } else {
                NO_OBJECT
            };
            d.edgeuses.push(EuData {
                eu_type: 0,
                edge: eid as u64,
                loop_: loop_idx,
                orientation: i32::from(fwd),
                downward_lu: false,
                uv_curve: uv_idx,
                next_eu: *at(&next_eu_arr, eu_idx)?,
                mate_next_eu: *at(&mate_next_arr, eu_idx)?,
                topology: undefined_topo(),
                ..EuData::default()
            });
            eu_idx += 1;
        }
    }

    let mut brep = Brep::new_with_infinite_region()?;
    let mut store = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let env_next_key = (d.uv_curves.len() + d.curves_3d.len() + d.surfaces.len()) as u64 + 1;
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut store,
        key_of: &notify_ref,
        records: &mut records,
        next_key: env_next_key,
    };
    let options = MakeTopologyOptions {
        make_uv_trim_curves: false,
        add_analytics: false,
        force_same_tol: true,
        check_uv_trim_curves: false,
        always_heal: false,
        healer_enabled: false,
    };
    make_topology_from_data(k, &mut brep, &mut d, &mut env, options)?;
    brep.refresh_cached_topology();

    let face_list = brep.face_list().to_vec();
    let mut wall_faces = Vec::new();
    for (fi, c) in wall_map {
        let fid = *at(&face_list, fi).map_err(|_| bad("direct screw face index"))?;
        wall_faces.push((fid, c));
    }
    Ok(Some(ScrewSweep {
        brep,
        walls: wall_faces,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::{axis_reach, nurbs_of, screw_of};
    use super::*;
    use crate::kernel::CancelToken;
    use crate::math::det;

    const ORIGIN: Point3 = Point3::new(0.0, 0.0, 0.0);

    /// A closed polygon in the half-plane `y = 0, x > 0`, corners `(r, z)`.
    fn polygon(rz: &[(f64, f64)]) -> Vec<Curve> {
        rz.iter()
            .zip(rz.iter().cycle().skip(1))
            .map(|(&(ar, az), &(br, bz))| {
                Curve::from(
                    Line::create_line_segment(
                        3,
                        Point3::new(ar, 0.0, az),
                        Point3::new(br, 0.0, bz),
                        None,
                    )
                    .unwrap(),
                )
            })
            .collect()
    }

    /// [`closed_meridian_loop`] of the polygon `rz` swept a quarter turn about `+z`.
    fn meridian_loop(
        k: &Kernel,
        profile: &[Curve],
        pitch: f64,
        tol: f64,
    ) -> Result<Option<(Vec3, Vec<Point3>, f64)>> {
        let walls = profile.iter().map(nurbs_of).collect::<Result<Vec<_>>>()?;
        let m = screw_of(ORIGIN, Vec3::Z, pitch, 0.25, tol)?;
        let (reach, farthest) = axis_reach(&walls, m.o, m.k);
        let axial = vec![false; profile.len()];
        closed_meridian_loop(k, profile, &walls, &axial, &m, reach, farthest, tol)
    }

    /// Every pair compared, as the scan did before it was binned.
    fn every_pair_apart(verts: &[Point3], gap: f64) -> bool {
        verts.iter().enumerate().all(|(i, &a)| {
            verts
                .iter()
                .skip(i + 1)
                .all(|&b| !((a - b).length() <= gap))
        })
    }

    /// The binned corner scan answers as comparing every pair does: corners well apart, pairs
    /// just within and just past the gap across cell faces, edges and corners, corners far off
    /// the grid's range and not finite, and a gap of nought.
    #[test]
    fn the_corner_scan_answers_as_every_pair_does() {
        let k = Kernel::default();
        let gap = 1e-4;
        let cell = 2.0 * gap;
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut sets: Vec<(Vec<Point3>, f64)> = Vec::new();
        // well apart: a fine ring, as a finely segmented profile's corners lie
        let ring: Vec<Point3> = (0..4000)
            .map(|i| {
                let a = TAU * f64::from(i) / 4000.0;
                Point3::new(5.0 + det::cos(a), 0.0, det::sin(a))
            })
            .collect();
        sets.push((ring.clone(), gap));
        // a pair across every kind of cell boundary, just within and just past the gap
        for scale in [0.999_999, 1.0, 1.000_001] {
            for (dx, dy, dz) in [
                (1.0, 0.0, 0.0),
                (0.0, 1.0, 0.0),
                (0.0, 0.0, 1.0),
                (0.6, 0.8, 0.0),
                (
                    0.577_350_269_189_625_8,
                    0.577_350_269_189_625_8,
                    0.577_350_269_189_625_8,
                ),
                (-0.6, 0.0, -0.8),
            ] {
                for base in [
                    Point3::new(
                        cell * 7.0 - 0.3 * gap,
                        cell * 3.0 - 0.2 * gap,
                        -cell * 2.0 - 0.1 * gap,
                    ),
                    Point3::new(cell * 7.0 - 1e-9, cell * 3.0 - 1e-9, -cell * 2.0 - 1e-9),
                    Point3::new(-cell * 11.0, cell * 5.0, cell * 1e6),
                ] {
                    let d = Vec3::new(dx, dy, dz) * (gap * scale);
                    let mut set = ring.clone();
                    set.push(base);
                    set.push(base + d);
                    sets.push((set, gap));
                }
            }
        }
        // random clouds, some dense enough to hold close pairs
        for (n, size) in [(200, 1.0), (200, 0.004), (2000, 0.05), (30, 0.0003)] {
            let set = (0..n)
                .map(|_| Point3::new(size * next(), size * next(), size * next()))
                .collect();
            sets.push((set, gap));
        }
        // off the grid's range, not finite, and a gap of nought (compared pair by pair)
        let far = Point3::new(1e300, 0.0, 0.0);
        sets.push((
            vec![far, far + Vec3::X * 1e290, Point3::new(1.0, 0.0, 0.0)],
            gap,
        ));
        sets.push((
            vec![far, Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            gap,
        ));
        let nan = Point3::new(f64::NAN, 0.0, 0.0);
        sets.push((vec![nan, nan, Point3::new(1.0, 0.0, 0.0)], gap));
        sets.push((ring.clone(), 0.0));
        let twin = vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
        sets.push((twin, 0.0));
        let mut close = 0;
        for (i, (set, gap)) in sets.iter().enumerate() {
            let expected = every_pair_apart(set, *gap);
            close += usize::from(!expected);
            assert_eq!(corners_apart(&k, set, *gap).unwrap(), expected, "set {i}");
        }
        assert!(close >= 20, "only {close} sets hold a close pair");
    }

    /// A cancelled call stops in the corner scan: the scan polls once per corner, so a profile of
    /// many corners does not compare them all first.
    #[test]
    fn a_cancelled_call_stops_in_the_corner_scan() {
        let n = 64;
        let rz: Vec<(f64, f64)> = (0..n)
            .map(|i| {
                let a = TAU * f64::from(i) / f64::from(n);
                (5.0 + det::cos(a), det::sin(a))
            })
            .collect();
        let profile = polygon(&rz);
        let mut k = Kernel::default();
        assert!(meridian_loop(&k, &profile, 4.0, 1e-5).unwrap().is_some());
        let token = CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let refused = meridian_loop(&k, &profile, 4.0, 1e-5).unwrap_err();
        assert!(refused.is_cancelled(), "{refused:?}");
    }

    /// Corners off the grid's range are compared pair by pair, and that scan polls cancellation
    /// at a fixed number of comparisons, not only once per corner: 3000 corners near `3e8` with a
    /// gap of `1e-4` (cell coordinates past `2^40`) make about 4.5 million comparisons, and the
    /// scan polls at least once per `CORNER_POLL_PAIRS` of them; a token cancelled at its second
    /// poll stops the scan inside the first corner's row.
    #[test]
    fn the_pair_by_pair_corner_scan_polls_at_a_fixed_interval() {
        let n = 3000_u32;
        let far: Vec<Point3> = (0..n)
            .map(|i| Point3::new(3e8 + f64::from(i), 0.0, 0.0))
            .collect();
        let gap = 1e-4;
        let mut k = Kernel::default();
        let counted = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(counted.clone());
        assert!(corners_apart(&k, &far, gap).unwrap());
        let pairs = u64::from(n) * u64::from(n - 1) / 2;
        let polls = counted.polls().unwrap();
        assert!(
            polls >= pairs / CORNER_POLL_PAIRS as u64,
            "{polls} polls over {pairs} comparisons"
        );
        k.set_cancel_token(CancelToken::after_polls(2));
        let stopped = corners_apart(&k, &far, gap).unwrap_err();
        assert!(stopped.is_cancelled(), "{stopped:?}");
    }

    /// A loop that crosses itself is not assembled directly, though its corners are distinct and
    /// its signed area is not nought: radius/height corners `(2, 0)`, `(5, 2)`, `(2, 2)`, `(4, 0)`,
    /// whose first and third edges cross at `(3.2, 0.8)`. Simple loops, concave ones included,
    /// still are; so is a profile of many short edges, which the edge sweep compares only with
    /// their neighbours.
    #[test]
    fn a_profile_that_crosses_itself_goes_the_general_way() {
        let k = Kernel::default();
        let crossing = polygon(&[(2.0, 0.0), (5.0, 2.0), (2.0, 2.0), (4.0, 0.0)]);
        assert!(meridian_loop(&k, &crossing, 5.0, 1e-5).unwrap().is_none());
        // a bow tie whose crossing is at one of its own corners' heights, and a fold back along
        // an edge: no edge crossing inside, but not simple either
        let touching = polygon(&[(2.0, 0.0), (4.0, 0.0), (4.0, 2.0), (3.0, 0.0), (2.0, 2.0)]);
        assert!(meridian_loop(&k, &touching, 5.0, 1e-5).unwrap().is_none());
        let folded = polygon(&[(2.0, 0.0), (4.0, 0.0), (3.0, 0.0), (3.0, 1.0)]);
        assert!(meridian_loop(&k, &folded, 5.0, 1e-5).unwrap().is_none());
        // simple loops: a square, a concave arrow, a thread groove and a fine ring
        let square = polygon(&[(2.0, 0.0), (4.0, 0.0), (4.0, 2.0), (2.0, 2.0)]);
        assert!(meridian_loop(&k, &square, 5.0, 1e-5).unwrap().is_some());
        let arrow = polygon(&[(2.0, 0.0), (5.0, 1.0), (2.0, 2.0), (3.0, 1.0)]);
        assert!(meridian_loop(&k, &arrow, 5.0, 1e-5).unwrap().is_some());
        let groove = polygon(&[(4.1, -1.6), (5.075, -2.1), (5.075, -0.9), (4.1, -1.4)]);
        assert!(meridian_loop(&k, &groove, 1.5, 1e-5).unwrap().is_some());
        let n = 2000;
        let ring: Vec<(f64, f64)> = (0..n)
            .map(|i| {
                let a = TAU * f64::from(i) / f64::from(n);
                (5.0 + det::cos(a), det::sin(a))
            })
            .collect();
        assert!(meridian_loop(&k, &polygon(&ring), 4.0, 1e-5)
            .unwrap()
            .is_some());
    }

    /// The caps are planes through the axis: a section whose corners pass the relative meridian
    /// test but lie farther from that plane than the body's tolerance is not assembled directly
    /// (its caps would not hold their edges), while one exactly in it is.
    #[test]
    fn a_section_off_the_cap_plane_goes_the_general_way() {
        let k = Kernel::default();
        let tol = 1e-5;
        let at_y = |rz: &[(f64, f64, f64)]| -> Vec<Curve> {
            rz.iter()
                .zip(rz.iter().cycle().skip(1))
                .map(|(&(ax, ay, az), &(bx, by, bz))| {
                    Curve::from(
                        Line::create_line_segment(
                            3,
                            Point3::new(ax, ay, az),
                            Point3::new(bx, by, bz),
                            None,
                        )
                        .unwrap(),
                    )
                })
                .collect()
        };
        // the plane y = 0.0002 a hair off the axis at a reach of 1e6: its second corner is 1e-4
        // from the meridian plane through its first
        let offset = at_y(&[
            (1_000_000.0, 0.0002, 0.0),
            (2_000_000.0, 0.0002, 1.0),
            (1_500_000.0, 0.0002, 5.0),
        ]);
        assert!(meridian_loop(&k, &offset, 10.0, tol).unwrap().is_none());
        // a planar triangle tilted 5e-4 across the meridian plane y = 0
        let tilted = at_y(&[
            (1_000_000.0, 0.0, 0.0),
            (999_900.0, 0.0005, 0.0),
            (999_800.0, -0.0005, 100.0),
        ]);
        assert!(meridian_loop(&k, &tilted, 200.0, tol).unwrap().is_none());
        // a long diamond in the plane y = 5e-5
        let diamond = at_y(&[
            (1.0, 0.000_05, 1.0),
            (50_001.0, 0.000_05, 0.0),
            (100_001.0, 0.000_05, 1.0),
            (50_001.0, 0.000_05, 2.0),
        ]);
        assert!(meridian_loop(&k, &diamond, 4.0, tol).unwrap().is_none());
        // the same triangle exactly in the meridian plane y = 0
        let meridional = at_y(&[
            (1_000_000.0, 0.0, 0.0),
            (2_000_000.0, 0.0, 1.0),
            (1_500_000.0, 0.0, 5.0),
        ]);
        assert!(meridian_loop(&k, &meridional, 10.0, tol).unwrap().is_some());
    }
}
