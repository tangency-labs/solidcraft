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
        for j in (i + 1)..n {
            if (*at(&verts, i)? - *at(&verts, j)?).length() <= 10.0 * tol {
                return Ok(None);
            }
        }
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
