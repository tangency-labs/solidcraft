//! Certified healing of consecutive coincident / partially coincident face edges (`SmFace`
//! tests 33 and 34, `SmLoop` test 2) and degenerate UV trims on valid-length edges (`SmEdgeuse`
//! test 11) without loosening validity checks or growing any tolerance.

use std::collections::BTreeSet;

use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::ZONE_TOL_3D;
use crate::heal::stitch::bounds;
use crate::heal::tolerance_defects::{
    affected_faces, b_spline_of, curve_of, end_on_vertex, face_gaps_on_edge,
    grow_plane_domain_for_trim, invalid, local_check, positive, re_end_curve, try_certified_edit,
    try_remake_trims, within, EditCheckScope, Healed, Refusal, GAP_SHARE, MAX_EDGES,
};
use crate::kernel::Kernel;
use crate::math::{Point3, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::NOW;
use crate::topology::brep::p1;
use crate::topology::brep::p3::{fold_two_edge_hairpin, merge_vertex_into};
use crate::topology::brep::p9::{self, make_vertex_split_edge_with_curve_identity, CurveIdentity};
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::p2 as face2;
use crate::topology::loopuse as lu1;
use crate::topology::{vertex, Brep, EdgeId, EdgeuseId, FaceId, LoopId, ObjectHandle, VertexId};

const OP: &str = "heal::coincident_edges";

/// Whether `trim`'s NURBS control points all lie within [`ZONE_TOL_3D`] of the first point.
fn trim_is_zero_length(trim: &Curve) -> Result<bool> {
    let Some(s) = b_spline_of(trim) else {
        return Ok(false);
    };
    let nurb = s.nurb_ref()?;
    let cpts = nurb.cpts();
    let Some(first) = cpts.first() else {
        return Ok(false);
    };
    let w0 = if first.w == NOW { 1.0 } else { first.w };
    if !positive(w0) {
        return Ok(false);
    }
    let p0 = Point3::new(first.x / w0, first.y / w0, 0.0);
    for q in cpts {
        let w = if q.w == NOW { 1.0 } else { q.w };
        if !positive(w) {
            return Ok(false);
        }
        let p = Point3::new(q.x / w, q.y / w, 0.0);
        if p.distance(p0) > ZONE_TOL_3D {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `e` is strictly longer than its own tolerance (distinguishing valid-length edges
/// from short edges handled by [`super::tolerance_defects::collapse_short_edges`]).
fn edge_is_non_short(b: &Brep, e: EdgeId) -> Result<bool> {
    let tol = edge::tolerance(b, e)?;
    let (Some(v0), Some(v1)) = edge::start_end_vertices(b, e)? else {
        return Ok(false);
    };
    if v0 != v1 && bounds::points_lower(vertex::point(b, v0)?, vertex::point(b, v1)?)? > tol {
        return Ok(true);
    }
    let ivl = edge::interval(b, e)?;
    let t0 = ivl.min();
    let t1 = ivl.max();
    let c = curve_of(b, e)?;
    let p0 = vertex::point(b, v0)?;
    for frac in [0.5, 0.25, 0.75] {
        let t = t0 + frac * (t1 - t0);
        if matches!(bounds::point_at_curve_lower(p0, c, t), Ok(lower) if lower > tol) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Rebuilds degenerate (zero-length) UV trim curves on valid-length edges whose 3D curves are
/// certified within half their edge tolerance of every adjacent face, keeping tolerances fixed
/// and expanding planar domains when needed.
pub(crate) fn rebuild_degenerate_trims_on_valid_edges(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let edges = p1::edges(b, None)?;
    if edges.len() > MAX_EDGES {
        return Err(invalid("more edges than a heal pass takes"));
    }
    let mut any = false;
    for e in edges {
        k.check_cancelled(OP)?;
        if !edge_is_non_short(b, e)? {
            continue;
        }
        let mut needs_rebuild = false;
        for eu in edge::edgeuses(b, e, None, None)? {
            if eu1::face(b, eu)?.is_none() {
                continue;
            }
            if let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 {
                if trim_is_zero_length(trim)? {
                    needs_rebuild = true;
                    break;
                }
            }
        }
        if !needs_rebuild {
            continue;
        }
        let Ok(gaps) = face_gaps_on_edge(k, b, e)? else {
            continue;
        };
        let check_faces = affected_faces(b, &[e], &[])?;
        let rebuilt = b.with_rollback(
            |b| {
                let before_local = local_check(k, b, &check_faces, &[e])?;
                let tol_before = edge::tolerance(b, e)?;
                let (sv, ev) = edge::start_end_vertices(b, e)?;
                let sv_tol_before = sv.map(|v| vertex::tolerance(b, v)).transpose()?;
                let ev_tol_before = ev.map(|v| vertex::tolerance(b, v)).transpose()?;
                let eus = edge::edgeuses(b, e, None, None)?;
                let mut rebuilt_for_domains: Vec<(FaceId, Curve)> = Vec::new();
                for &eu in &eus {
                    eu1::delete_uv_trim_curve(b, eu)?;
                }
                for &eu in &eus {
                    if eu1::uv_trim_curve(b, eu)?.0.is_some() {
                        continue;
                    }
                    let Some(f) = eu1::face(b, eu)? else {
                        continue;
                    };
                    match eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true) {
                        Ok(res) if res.status.is_ok() => {}
                        Err(err) if err.is_unported_or_cancelled() => return Err(err),
                        Ok(_) | Err(_) => return Ok(false),
                    }
                    let Some(trim) = eu1::uv_trim_curve(b, eu)?.0.cloned() else {
                        return Ok(false);
                    };
                    if trim_is_zero_length(&trim)? {
                        return Ok(false);
                    }
                    rebuilt_for_domains.push((f, trim));
                }
                let edge_tol_now = edge::tolerance(b, e)?;
                if edge_tol_now > tol_before || edge_tol_now.is_nan() {
                    return Ok(false);
                }
                for (v_opt, old_opt) in [(sv, sv_tol_before), (ev, ev_tol_before)] {
                    if let (Some(v), Some(old)) = (v_opt, old_opt) {
                        let now_v = vertex::tolerance(b, v)?;
                        if now_v > old || now_v.is_nan() {
                            return Ok(false);
                        }
                    }
                }
                for (f, trim) in rebuilt_for_domains {
                    grow_plane_domain_for_trim(b, f, &trim)?;
                }
                let after_local = match local_check(k, b, &check_faces, &[e]) {
                    Ok(c) => c,
                    Err(err) if err.is_unported_or_cancelled() => return Err(err),
                    Err(_) => return Ok(false),
                };
                let regressed = match (before_local.as_ref(), after_local.as_ref()) {
                    (Some(before), Some(after)) => after.regressed_from(before),
                    _ => false,
                };
                Ok(!regressed)
            },
            |r| matches!(r, Ok(true)),
        )?;
        let _ = env;
        if rebuilt {
            let _ = gaps;
            healed.rebuilt_trims.push(e);
            any = true;
        }
    }
    Ok(any)
}

/// Finds an interior parameter on `curve` over `ivl` closest to `point`, returning `None` when
/// the closest point lies at or too close to either interval endpoint.
pub(super) fn closest_interior_param(
    k: &Kernel,
    curve: &Curve,
    ivl: &Extent1d,
    point: Point3,
) -> Result<Option<f64>> {
    let span = ivl.max() - ivl.min();
    if !positive(span) {
        return Ok(None);
    }
    let param = if let CurveKind::Line(_) = curve.kind() {
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        let d = p1 - p0;
        let len_sq = d.dot(d);
        if !positive(len_sq) {
            return Ok(None);
        }
        let u = (point - p0).dot(d) / len_sq;
        ivl.min() + u * span
    } else {
        let sols = curve.global_point_solve::<ObjectHandle>(
            k,
            ivl,
            SolverOperation::Minimize,
            point,
            ZONE_TOL_3D,
            SolutionRequested::Single,
            &GlobalPointSolveOptions::default(),
        )?;
        if sols.is_empty() {
            return Ok(None);
        }
        let first = sols.at(0)?;
        first.start.param(0)?
    };
    let margin = (span * 1.0e-9).max(EFF_ZERO);
    if param > ivl.min() + margin && param < ivl.max() - margin {
        Ok(Some(param))
    } else {
        Ok(None)
    }
}

/// The endpoints `(start_vertex, end_vertex)` traversed by `eu` (reversing edge start/end when
/// `eu` has [`OrientType::Opposite`]).
fn edgeuse_endpoints(b: &Brep, eu: EdgeuseId) -> Result<Option<(VertexId, VertexId)>> {
    let Some(e) = eu1::edge(b, eu)? else {
        return Ok(None);
    };
    let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    Ok(Some(if eu1::orientation(b, eu)? == OrientType::Same {
        (s, t)
    } else {
        (t, s)
    }))
}

/// Checks that `e_a` and `e_b` are distinct manifold solid edges, each with two uses on `face`
/// and two uses on a single other face (`other_a != other_b`), and that their radial partners
/// pair cleanly with `fu0` / `fu1` of `face`.
fn verify_hairpin_manifold(
    b: &Brep,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    e_a: EdgeId,
    e_b: EdgeId,
) -> Result<Option<(FaceId, FaceId)>> {
    if e_a == e_b {
        return Ok(None);
    }
    let (lu0, Some(lu1)) = lu1::loop_loopuses(b, loop_id)? else {
        return Ok(None);
    };
    let fu0 = b.loopuse(lu0)?.faceuse;
    let fu1 = b.loopuse(lu1)?.faceuse;
    if fu0.is_none() || fu0 == fu1 {
        return Ok(None);
    }
    let mut other_faces = [None, None];
    for (slot, (e, eu_on_lu0)) in [(e_a, eu_a), (e_b, eu_b)].into_iter().enumerate() {
        let eus = &b.edge(e)?.edgeuses;
        if eus.len() != 4 {
            return Ok(None);
        }
        let mut on_face = Vec::new();
        let mut off_face = Vec::new();
        for &eu in eus {
            if eu1::face(b, eu)? == Some(face) {
                on_face.push(eu);
            } else {
                off_face.push(eu);
            }
        }
        let ([f0, f1], [o0, o1]) = (on_face.as_slice(), off_face.as_slice()) else {
            return Ok(None);
        };
        if !on_face.contains(&eu_on_lu0) {
            return Ok(None);
        }
        let Some(mate_on_lu1) = eu1::mate(b, eu_on_lu0)? else {
            return Ok(None);
        };
        if !((*f0 == eu_on_lu0 && *f1 == mate_on_lu1) || (*f1 == eu_on_lu0 && *f0 == mate_on_lu1)) {
            return Ok(None);
        }
        if eu1::loopuse(b, mate_on_lu1)? != Some(lu1) {
            return Ok(None);
        }
        let Some(other) = eu1::face(b, *o0)? else {
            return Ok(None);
        };
        if other == face || eu1::face(b, *o1)? != Some(other) {
            return Ok(None);
        }
        let (Some(r0), Some(r1)) = (eu1::radial(b, *o0)?, eu1::radial(b, *o1)?) else {
            return Ok(None);
        };
        let rfu0 = eu1::faceuse(b, r0)?;
        let rfu1 = eu1::faceuse(b, r1)?;
        if !((rfu0 == fu0 && rfu1 == fu1) || (rfu0 == fu1 && rfu1 == fu0)) {
            return Ok(None);
        }
        if let Some(target) = other_faces.get_mut(slot) {
            *target = Some(other);
        }
    }
    let (Some(oa), Some(ob)) = (other_faces[0], other_faces[1]) else {
        return Ok(None);
    };
    if oa == ob {
        return Ok(None);
    }
    Ok(Some((oa, ob)))
}

/// Parameter endpoints of `e` ordered as `(param_at_v0, param_at_v1)` where `v0, v1` are
/// `[v0, v1]`. Returns `None` if the edge's vertex assignment is corrupt.
fn params_for_vertices(
    b: &Brep,
    e: EdgeId,
    v0: VertexId,
    v1: VertexId,
) -> Result<Option<[f64; 2]>> {
    let ivl = edge::interval(b, e)?;
    let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    if s == v0 && t == v1 {
        Ok(Some([ivl.min(), ivl.max()]))
    } else if s == v1 && t == v0 {
        Ok(Some([ivl.max(), ivl.min()]))
    } else {
        Ok(None)
    }
}

/// One way to read consecutive edges meeting at `v_tip` on `face` as a partially coincident
/// hairpin: `e_short` runs from `v_tip` to `v_mid`, which lies in the interior of `e_long`
/// (from `v_tip` to `v_far`). Each edge's single other face is `other_short` / `other_long`.
#[derive(Clone, Copy)]
pub(super) struct SplitHairpinSides {
    pub(super) e_long: EdgeId,
    pub(super) e_short: EdgeId,
    pub(super) other_long: FaceId,
    pub(super) other_short: FaceId,
    pub(super) v_tip: VertexId,
    pub(super) v_far: VertexId,
    pub(super) v_mid: VertexId,
}

/// The two readings ([`SplitHairpinSides`]) of the consecutive edge uses `(eu_a, eu_b)` of
/// `loop_id` on `face` as a split hairpin (either edge as the long one): empty unless `eu_a` ends
/// where `eu_b` starts, at a vertex neither returns to, and both edges are manifold solid edges
/// with distinct other faces ([`verify_hairpin_manifold`]).
pub(super) fn split_hairpin_sides(
    b: &Brep,
    face: FaceId,
    loop_id: LoopId,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
) -> Result<Vec<SplitHairpinSides>> {
    let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
        return Ok(Vec::new());
    };
    let (Some((v_a, v_tip_a)), Some((v_tip_b, v_b))) =
        (edgeuse_endpoints(b, eu_a)?, edgeuse_endpoints(b, eu_b)?)
    else {
        return Ok(Vec::new());
    };
    if v_tip_a != v_tip_b || v_a == v_tip_a || v_b == v_tip_a {
        return Ok(Vec::new());
    }
    let Some((other_a, other_b)) = verify_hairpin_manifold(b, face, loop_id, eu_a, eu_b, e_a, e_b)?
    else {
        return Ok(Vec::new());
    };
    let v_tip = v_tip_a;
    Ok(vec![
        SplitHairpinSides {
            e_long: e_a,
            e_short: e_b,
            other_long: other_a,
            other_short: other_b,
            v_tip,
            v_far: v_a,
            v_mid: v_b,
        },
        SplitHairpinSides {
            e_long: e_b,
            e_short: e_a,
            other_long: other_b,
            other_short: other_a,
            v_tip,
            v_far: v_b,
            v_mid: v_a,
        },
    ])
}

/// Certified plan for splitting `e_long` at `t_split`, snapping the split vertex to `v_mid`,
/// and folding `(e_near, e_short)` out of `face`.
pub(super) struct SplitHairpinPlan {
    e_long: EdgeId,
    e_short: EdgeId,
    other_long: FaceId,
    other_short: FaceId,
    v_tip: VertexId,
    v_mid: VertexId,
    t_split: f64,
    keep_short: bool,
    c_far: Curve,
    far_gaps: Vec<(FaceId, f64)>,
    keep_curve: Option<Curve>,
    keep_gaps: Vec<(FaceId, f64)>,
    bound: f64,
}

/// Certifies a split-and-fold plan where `v_mid` (the non-shared end of `e_short`) lies in the
/// interior of `e_long` within tolerance, and the near piece of `e_long` matches `e_short`.
/// The one split-hairpin construction of the heal: [`heal_coincident_hairpins`] runs it as it
/// finds the hairpin, and [`super::partial_coincidence`] runs it after moving `v_mid` onto the
/// midpoint of its gap to `e_long`, or with a two-edge face collapse after the fold.
pub(super) fn certify_split_hairpin(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    sides: &SplitHairpinSides,
) -> Result<Option<SplitHairpinPlan>> {
    let SplitHairpinSides {
        e_long,
        e_short,
        other_long,
        other_short,
        v_tip,
        v_far,
        v_mid,
    } = *sides;
    if v_far == v_mid || v_far == v_tip || v_mid == v_tip {
        return Ok(None);
    }
    let tol_long = edge::tolerance(b, e_long)?;
    let tol_short = edge::tolerance(b, e_short)?;
    let tol_mid = vertex::tolerance(b, v_mid)?;
    let tol_keep = tol_long.max(tol_short);
    if !tol_keep.is_finite() {
        return Ok(None);
    }
    let Some([t_long_tip, t_long_far]) = params_for_vertices(b, e_long, v_tip, v_far)? else {
        return Ok(None);
    };
    let Some([t_short_tip, t_short_mid]) = params_for_vertices(b, e_short, v_tip, v_mid)? else {
        return Ok(None);
    };
    let ivl_long = edge::interval(b, e_long)?;
    let c_long = curve_of(b, e_long)?;
    let c_short = curve_of(b, e_short)?;
    let p_mid = vertex::point(b, v_mid)?;
    let p_tip = vertex::point(b, v_tip)?;
    let p_far = vertex::point(b, v_far)?;
    let Some(t_split) = closest_interior_param(k, c_long, &ivl_long, p_mid)? else {
        return Ok(None);
    };
    let Ok(dist_mid) = bounds::point_at_curve(p_mid, c_long, t_split) else {
        return Ok(None);
    };
    if !within(dist_mid, tol_mid) {
        return Ok(None);
    }
    if !(bounds::points_lower(p_mid, p_tip)? > tol_keep
        && bounds::points_lower(p_mid, p_far)? > tol_long)
    {
        return Ok(None);
    }
    let Ok(coincident_bound) = bounds::curves(
        c_long,
        [t_long_tip, t_split],
        c_short,
        [t_short_tip, t_short_mid],
    ) else {
        return Ok(None);
    };
    if !within(coincident_bound, tol_keep) {
        return Ok(None);
    }

    // Build and certify the replacement far piece `e_far` between `v_mid` and `v_far`.
    let far_split_at_start = t_split < t_long_far;
    let far_ivl = Extent1d::from_min_max(t_split, t_long_far);
    let Some(c_far) = re_end_curve(k, c_long, far_ivl, far_split_at_start, p_mid)? else {
        return Ok(None);
    };
    let far_range = c_far.natural_interval();
    let (far_mid_t, far_far_t) = if far_split_at_start {
        (far_range.min(), far_range.max())
    } else {
        (far_range.max(), far_range.min())
    };
    if end_on_vertex(b, Some(v_mid), &c_far, far_mid_t)?.is_err()
        || end_on_vertex(b, Some(v_far), &c_far, far_far_t)?.is_err()
    {
        return Ok(None);
    }
    let Ok(far_moved) = bounds::curves(
        c_long,
        [t_split, t_long_far],
        &c_far,
        [far_mid_t, far_far_t],
    ) else {
        return Ok(None);
    };
    let Ok(far_gaps) = face_gaps_against(k, b, &c_far, tol_long, &[face, other_long])? else {
        return Ok(None);
    };

    // Prefer keeping `e_short` unmodified when its tolerance covers `e_long` and its curve fits
    // both `other_short` and `other_long`.
    if within(tol_long, tol_short) {
        let ivl_s = edge::interval(b, e_short)?;
        if let Ok(gaps) = face_gaps_against_interval(
            k,
            b,
            c_short,
            [ivl_s.min(), ivl_s.max()],
            tol_short,
            &[other_short, other_long],
        )? {
            return Ok(Some(SplitHairpinPlan {
                e_long,
                e_short,
                other_long,
                other_short,
                v_tip,
                v_mid,
                t_split,
                keep_short: true,
                c_far,
                far_gaps,
                keep_curve: None,
                keep_gaps: gaps,
                bound: coincident_bound.max(far_moved),
            }));
        }
    }

    // Otherwise keep `e_near` (re-ended at `p_mid`) when `tol_long >= tol_short`.
    if within(tol_short, tol_long) {
        let near_split_at_start = t_split < t_long_tip;
        let near_ivl = Extent1d::from_min_max(t_long_tip, t_split);
        let Some(c_near) = re_end_curve(k, c_long, near_ivl, near_split_at_start, p_mid)? else {
            return Ok(None);
        };
        let near_range = c_near.natural_interval();
        let (near_mid_t, near_tip_t) = if near_split_at_start {
            (near_range.min(), near_range.max())
        } else {
            (near_range.max(), near_range.min())
        };
        if end_on_vertex(b, Some(v_mid), &c_near, near_mid_t)?.is_err()
            || end_on_vertex(b, Some(v_tip), &c_near, near_tip_t)?.is_err()
        {
            return Ok(None);
        }
        let Ok(near_moved) = bounds::curves(
            c_long,
            [t_long_tip, t_split],
            &c_near,
            [near_tip_t, near_mid_t],
        ) else {
            return Ok(None);
        };
        let Ok(near_to_short) = bounds::curves(
            c_short,
            [t_short_tip, t_short_mid],
            &c_near,
            [near_tip_t, near_mid_t],
        ) else {
            return Ok(None);
        };
        if let Ok(gaps) = face_gaps_against(k, b, &c_near, tol_long, &[other_long, other_short])? {
            return Ok(Some(SplitHairpinPlan {
                e_long,
                e_short,
                other_long,
                other_short,
                v_tip,
                v_mid,
                t_split,
                keep_short: false,
                c_far,
                far_gaps,
                keep_curve: Some(c_near),
                keep_gaps: gaps,
                bound: coincident_bound
                    .max(far_moved)
                    .max(near_moved)
                    .max(near_to_short),
            }));
        }
    }
    Ok(None)
}

/// Certifies that `c` (over `c.natural_interval()`) lies within `GAP_SHARE * tol` of each face
/// in `faces`.
fn face_gaps_against(
    k: &Kernel,
    b: &Brep,
    c: &Curve,
    tol: f64,
    faces: &[FaceId],
) -> Result<std::result::Result<Vec<(FaceId, f64)>, ()>> {
    let range = c.natural_interval();
    face_gaps_against_interval(k, b, c, [range.min(), range.max()], tol, faces)
}

/// Certifies that `c` (over `range`) lies within `GAP_SHARE * tol` of each face in `faces`.
fn face_gaps_against_interval(
    k: &Kernel,
    b: &Brep,
    c: &Curve,
    range: [f64; 2],
    tol: f64,
    faces: &[FaceId],
) -> Result<std::result::Result<Vec<(FaceId, f64)>, ()>> {
    let mut gaps = Vec::new();
    for &f in faces {
        let gap = match b_spline_of(c) {
            Some(s) => crate::query::curve_surface_gap::curve_face_gap_bound(
                k,
                b,
                f,
                s,
                range,
                tol / 100.0,
            )?,
            None => None,
        };
        match gap {
            Some(g) if g <= GAP_SHARE * tol => gaps.push((f, g)),
            _ => return Ok(Err(())),
        }
    }
    Ok(Ok(gaps))
}

/// Finds the 4 edgeuses on `face` belonging to `(keep, gone)` in `loop_id`.
fn hairpin_edgeuses_on_face(
    b: &Brep,
    face: FaceId,
    loop_id: LoopId,
    keep: EdgeId,
    gone: EdgeId,
) -> Result<Option<[EdgeuseId; 4]>> {
    let (lu0, Some(lu1)) = lu1::loop_loopuses(b, loop_id)? else {
        return Ok(None);
    };
    let mut keep_lu0 = None;
    let mut gone_lu0 = None;
    for eu in lu1::edgeuses(b, lu0, None, None)? {
        if eu1::face(b, eu)? != Some(face) {
            continue;
        }
        match eu1::edge(b, eu)? {
            Some(e) if e == keep && keep_lu0.is_none() => keep_lu0 = Some(eu),
            Some(e) if e == gone && gone_lu0.is_none() => gone_lu0 = Some(eu),
            _ => {}
        }
    }
    let (Some(k0), Some(g0)) = (keep_lu0, gone_lu0) else {
        return Ok(None);
    };
    let (Some(k1), Some(g1)) = (eu1::mate(b, k0)?, eu1::mate(b, g0)?) else {
        return Ok(None);
    };
    if eu1::loopuse(b, k1)? != Some(lu1) || eu1::loopuse(b, g1)? != Some(lu1) {
        return Ok(None);
    }
    Ok(Some([k0, g0, g1, k1]))
}

/// Applies a certified [`SplitHairpinPlan`].
pub(super) fn apply_split_hairpin(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
    loop_id: LoopId,
    plan: SplitHairpinPlan,
) -> Result<std::result::Result<f64, Refusal>> {
    let split = make_vertex_split_edge_with_curve_identity(
        k,
        b,
        plan.e_long,
        plan.t_split,
        env,
        CurveIdentity::Actual(&p9::issue_curve_identity),
    )?;
    let (Some(v_split), Some([e1, e2])) = (split.vertex, split.edges) else {
        return Ok(Err(Refusal::CheckRegressed { cut: false }));
    };
    let e1_verts = edge::start_end_vertices(b, e1)?;
    let (e_near, e_far) = if e1_verts.0 == Some(plan.v_tip) || e1_verts.1 == Some(plan.v_tip) {
        (e1, e2)
    } else {
        (e2, e1)
    };
    merge_vertex_into(k, b, env, plan.v_mid, v_split)?;
    edge::replace_3d_curve(b, e_far, Some(plan.c_far), env)?;
    if let Err(refusal) = try_remake_trims(k, b, e_far, &plan.far_gaps, false)? {
        return Ok(Err(refusal));
    }

    let (keep, gone) = if plan.keep_short {
        (plan.e_short, e_near)
    } else {
        (e_near, plan.e_short)
    };
    if let Some(c_keep) = plan.keep_curve {
        edge::replace_3d_curve(b, keep, Some(c_keep), env)?;
    }
    if edge::start_end_vertices(b, keep)? != edge::start_end_vertices(b, gone)? {
        edge::reverse_orientation(k, b, gone)?;
    }
    let Some(unlink) = hairpin_edgeuses_on_face(b, face, loop_id, keep, gone)? else {
        return Ok(Err(Refusal::CheckRegressed { cut: false }));
    };
    if !fold_two_edge_hairpin(k, b, env, face, loop_id, unlink, keep, gone)? {
        return Ok(Err(Refusal::CheckRegressed { cut: false }));
    }
    if let Err(refusal) = try_remake_trims(k, b, keep, &plan.keep_gaps, false)? {
        return Ok(Err(refusal));
    }
    let _ = (plan.other_long, plan.other_short);
    Ok(Ok(plan.bound))
}

/// Tries to fold one consecutive coincident or partially coincident hairpin on `face`.
fn fold_face_hairpin_once(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
) -> Result<Option<f64>> {
    for loop_id in face2::loops(b, face, false, None)? {
        let lu0 = lu1::loop_loopuses(b, loop_id)?.0;
        let eus = lu1::edgeuses(b, lu0, None, None)?;
        if eus.len() < 4 {
            continue;
        }
        for i in 0..eus.len() {
            let Some(&eu_a) = eus.get(i) else {
                continue;
            };
            let next_i = match i.checked_add(1) {
                Some(n) if n < eus.len() => n,
                _ => 0,
            };
            let Some(&eu_b) = eus.get(next_i) else {
                continue;
            };
            let (Some(e_a), Some(e_b)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
                continue;
            };
            let (Some((v_a, v_tip_a)), Some((v_tip_b, v_b))) =
                (edgeuse_endpoints(b, eu_a)?, edgeuse_endpoints(b, eu_b)?)
            else {
                continue;
            };
            if v_tip_a != v_tip_b || v_a == v_tip_a || v_b == v_tip_a {
                continue;
            }
            let Some((other_a, other_b)) =
                verify_hairpin_manifold(b, face, loop_id, eu_a, eu_b, e_a, e_b)?
            else {
                continue;
            };
            let v_tip = v_tip_a;

            // Equal-endpoint hairpin (`v_a == v_b`, loop must retain at least 3 edges).
            if v_a == v_b && eus.len() >= 5 {
                let tol_a = edge::tolerance(b, e_a)?;
                let tol_b = edge::tolerance(b, e_b)?;
                let (keep, gone, other_keep, other_gone) = if within(tol_b, tol_a) {
                    (e_a, e_b, other_a, other_b)
                } else {
                    (e_b, e_a, other_b, other_a)
                };
                let tol_keep = edge::tolerance(b, keep)?;
                let Some([tk0, tk1]) = params_for_vertices(b, keep, v_tip, v_a)? else {
                    continue;
                };
                let Some([tg0, tg1]) = params_for_vertices(b, gone, v_tip, v_a)? else {
                    continue;
                };
                let Ok(d) = bounds::curves(
                    curve_of(b, keep)?,
                    [tk0, tk1],
                    curve_of(b, gone)?,
                    [tg0, tg1],
                ) else {
                    continue;
                };
                if !within(d, tol_keep) {
                    continue;
                }
                let ivl_keep = edge::interval(b, keep)?;
                let Ok(gaps) = face_gaps_against_interval(
                    k,
                    b,
                    curve_of(b, keep)?,
                    [ivl_keep.min(), ivl_keep.max()],
                    tol_keep,
                    &[other_keep, other_gone],
                )?
                else {
                    continue;
                };
                let check_faces = affected_faces(b, &[keep, gone], &[v_tip, v_a])?;
                let scope = EditCheckScope {
                    watched_edges: &[keep, gone],
                    extra_vertices: &[v_tip, v_a],
                    check_faces: &check_faces,
                    check_edges: &[keep, gone],
                    cut: false,
                };
                let folded = try_certified_edit(k, b, env, scope, |k, b, env| {
                    if edge::start_end_vertices(b, keep)? != edge::start_end_vertices(b, gone)? {
                        edge::reverse_orientation(k, b, gone)?;
                    }
                    let Some(unlink) = hairpin_edgeuses_on_face(b, face, loop_id, keep, gone)?
                    else {
                        return Ok(Err(Refusal::CheckRegressed { cut: false }));
                    };
                    if fold_two_edge_hairpin(k, b, env, face, loop_id, unlink, keep, gone)? {
                        try_remake_trims(k, b, keep, &gaps, false)
                    } else {
                        Ok(Err(Refusal::CheckRegressed { cut: false }))
                    }
                })?;
                if folded.is_ok() {
                    return Ok(Some(d));
                }
                continue;
            }

            // Asymmetric partially coincident hairpin: split `e_a` at `v_b`, or `e_b` at `v_a`.
            for sides in split_hairpin_sides(b, face, loop_id, eu_a, eu_b)? {
                let SplitHairpinSides {
                    e_long,
                    e_short,
                    v_far,
                    v_mid,
                    ..
                } = sides;
                if let Some(plan) = certify_split_hairpin(k, b, face, &sides)? {
                    let check_faces =
                        affected_faces(b, &[e_long, e_short], &[v_tip, v_far, v_mid])?;
                    let scope = EditCheckScope {
                        watched_edges: &[e_long, e_short],
                        extra_vertices: &[v_tip, v_far, v_mid],
                        check_faces: &check_faces,
                        check_edges: &[e_long, e_short],
                        cut: false,
                    };
                    let folded = try_certified_edit(k, b, env, scope, |k, b, env| {
                        apply_split_hairpin(k, b, env, face, loop_id, plan)
                    })?;
                    if let Ok(bound) = folded {
                        return Ok(Some(bound));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Folds one hairpin of `face` (two edges of one loop that run up and back along each other, as
/// far as the shorter goes), as the heal does: proved within the edges' own tolerances, and taken
/// back where the faces beside it fail a check they passed. Returns whether one was folded; run
/// inside an edit.
///
/// # Errors
///
/// Those of the topology walks and edits, a cancelled operation among them.
pub fn fold_face_hairpin(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    face: FaceId,
) -> Result<bool> {
    Ok(fold_face_hairpin_once(k, b, env, face)?.is_some())
}

/// Folds consecutive coincident / partially coincident face edge hairpins across `b` until none
/// remain. Returns `true` if any hairpin was folded.
pub(crate) fn heal_coincident_hairpins(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    healed: &mut Healed,
) -> Result<bool> {
    let mut any = false;
    let mut seen_done: BTreeSet<FaceId> = BTreeSet::new();
    let max_rounds = p1::edges(b, None)?.len().min(MAX_EDGES).saturating_add(1);
    for _ in 0..max_rounds {
        k.check_cancelled(OP)?;
        let mut progress = false;
        for f in p1::faces(b, None)? {
            k.check_cancelled(OP)?;
            if seen_done.contains(&f) {
                continue;
            }
            if let Some(bound) = fold_face_hairpin_once(k, b, env, f)? {
                healed.folded_hairpins.push((f, bound));
                any = true;
                progress = true;
                // Adjacent faces may now expose a new fold, so clear the skip set.
                seen_done.clear();
                break;
            }
            seen_done.insert(f);
        }
        if !progress {
            break;
        }
    }
    Ok(any)
}
