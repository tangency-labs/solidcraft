//! The edge and edge-use checks, and the virtual curve check.
//!
//! Upstream: `source/SMLib/src/SmEdge.cpp`, `SmEdgeuse.cpp`, `SmCurve.cpp`,
//! `SmBSplineCurve.cpp`, `SmLine.cpp`, `SmEllipse.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `edge` | `SmEdge::AssertValid` |
//! | `assert_test_edge14` | `sm_AssertTestEdge14` |
//! | `edgeuse` | `SmEdgeuse::AssertValid` |
//! | `edge_ends`, `faces_tangent_at` (fork, WR-668); `bounds_plane` (not in the fork, tangency-labs/solidcraft#26442) | the edge lookups of `sm_IsZeroSpeedTangentEnd` |
//! | `tangent_sections::tangent_directions` (not upstream, #18639) | none: test 9's directions past the contact band of tangent planes and cylinders |
//! | `curve`, `curve_in_walk` | the virtual `SmCurve::AssertValid` (`m_pCurve->AssertValid`, `m_pUVTrimCurve->AssertValid`; the compound and Hermite overrides are in `curves`) |
//!
//! Deviations: the radial edge-use walks are bounded by the edge's use count (upstream
//! loops forever on a non-loop edge use) and return
//! [`crate::SolidError::InvalidInput`] past it or at a missing mate. Statuses upstream
//! ignores leave uninitialised points there; here a failed binormal or curve
//! evaluation propagates its error. Loop membership of an edge use (test 14) and wire
//! membership (test 13) read sets built once per loop use / shell. `SmHyperbola` and
//! `SmParabola` use the inherited `SmBSplineCurve` check with their own `MakeNurb`,
//! `IsAnalytic` and `IsBounded`. Not upstream (WR-540, #383): where two faces round an
//! edge leave it within `SM_ANG_TOL_DEG` of each other, test 9 orders every face by the
//! direction to its point 20 edge tolerances into the face, square to the edge (the
//! fork's tangency-labs/smlib@5533bbb). Not upstream (#18639): round a line edge whose
//! faces are all planes and cylinders along it, test 9 reads them instead at the step
//! `tangent_sections` certifies in closed form, past the band in which the tangent faces
//! are within the contact tolerance of each other, wherever one is certified. Not upstream (WR-668, tangency-labs/smlib
//! ecf1963, the default since its flag was retired): the edge check and edge-use
//! check build the edge's [`EdgeEnds`] (its interval and whether its faces are tangent
//! at each end) before checking its curve or a UV trim, since a Rust curve does not
//! point back to its edge as the fork's check reads it.
//! Only `SmBSplineCurve`, parabola and hyperbola checks take it; a line has too few
//! control points for a zero-speed end and an ellipse's conic segments have no
//! coincident end control points. Not upstream: one edge's check evaluates each edge
//! use's binormal at a parameter once while the B-rep is unwritten (`Binormals`): the
//! edge-use check, the radial walk and the radial order read the same ones.

use crate::math::det;
use std::collections::{BTreeMap, BTreeSet};

use super::{base, class, curves, geometry_key, seams, Cx};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result};
use crate::geom::assert_array::{AssertArray, ObjectKey};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::{is_zero, ScaledZero, ANG_TOL_DEG, ZONE_TOL_3D};
use crate::kernel::Kernel;
use crate::math::{rad_to_deg, Point3, EFF_ZERO, PI, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::p3::{DerivedOverrides, EdgeEnds};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::validation::EDGE_CURVE_SPACE;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{
    edge as tedge, vertexuse as tvu, Brep, EdgeId, EdgeuseId, EdgeuseOwner, LoopuseId, ShellId,
};

/// `m_pCurve->AssertValid(pAList, eTestLevel, SM_NO_WALK)` dispatched on the curve's
/// class: the curve object reports as `key`, an ellipse's polar converter as
/// `polar_key`. `trim_surface` is the face's surface of a UV trim (WR-560, read by the
/// `SmBSplineCurve` checks).
/// `edge_ends` is the edge the curve is the 3D curve or a UV trim of (WR-668, read by
/// the `SmBSplineCurve` checks; see [`edge_ends`]).
#[allow(clippy::too_many_arguments)]
pub(super) fn curve(
    k: &Kernel,
    c: &mut Curve,
    list: Option<&mut AssertArray>,
    level: u8,
    key: ObjectKey,
    polar_key: ObjectKey,
    trim_surface: Option<&Surface>,
    edge_ends: Option<&EdgeEnds>,
) -> Result<bool> {
    let mut walk = curves::Walk::new(key);
    curve_in_walk(
        k,
        c,
        list,
        level,
        key,
        polar_key,
        trim_surface,
        edge_ends,
        &mut walk,
    )
}

/// Whether [`ensure_curve_nurb`] needs to mutate `c` to materialize a missing NURB.
fn needs_curve_nurb(c: &Curve, level: u8) -> bool {
    let given = level == super::LEVEL_GIVEN;
    match c.kind() {
        CurveKind::Line(x) if !given => x.base().nurb.is_none(),
        CurveKind::Ellipse(x) if !given => x.base().nurb.is_none(),
        CurveKind::Parabola(x) => x.base().nurb.is_none(),
        CurveKind::Hyperbola(x) => x.base().nurb.is_none(),
        _ => false,
    }
}

/// Materializes any missing NURB cached on `c` before [`curve_readonly_in_walk`] runs
/// (the only mutation the virtual curve check performs).
fn ensure_curve_nurb(k: &Kernel, c: &mut Curve, level: u8) -> Result<()> {
    let given = level == super::LEVEL_GIVEN;
    let owner = c.owner();
    match c.kind_mut() {
        CurveKind::Line(x) if !given => x.ensure_nurb_for_assert(),
        CurveKind::Ellipse(x) if !given => x.ensure_nurb_for_assert(k),
        CurveKind::Parabola(x) if x.base().nurb.is_none() => {
            crate::error::ignored(x.make_nurb(owner)).map(|_| ())
        }
        CurveKind::Hyperbola(x) if x.base().nurb.is_none() => {
            crate::error::ignored(x.make_nurb(owner)).map(|_| ())
        }
        _ => Ok(()),
    }
}

/// [`ensure_curve_nurb`] on the curve of edge `e`, written only where a NURB is missing, so a
/// check that builds none leaves the B-rep's write stamps as they are.
fn give_edge_nurb(k: &Kernel, b: &mut Brep, e: EdgeId, level: u8) -> Result<()> {
    if (b.edge(e)?.curve.as_ref()).is_some_and(|c| needs_curve_nurb(c, level)) {
        if let Some(c) = b.edge_mut(e)?.curve.as_mut() {
            ensure_curve_nurb(k, c, level)?;
        }
    }
    Ok(())
}

/// [`give_edge_nurb`] for the UV trim of edge use `eu`.
fn give_trim_nurb(k: &Kernel, b: &mut Brep, eu: EdgeuseId, level: u8) -> Result<()> {
    if (b.edgeuse(eu)?.uv_trim_curve.as_ref()).is_some_and(|c| needs_curve_nurb(c, level)) {
        if let Some(c) = b.edgeuse_mut(eu)?.uv_trim_curve.as_mut() {
            ensure_curve_nurb(k, c, level)?;
        }
    }
    Ok(())
}

/// [`curve`] within the walk `walk` over an outer curve's contained objects.
#[allow(clippy::too_many_arguments)]
pub(super) fn curve_in_walk(
    k: &Kernel,
    c: &mut Curve,
    list: Option<&mut AssertArray>,
    level: u8,
    key: ObjectKey,
    polar_key: ObjectKey,
    trim_surface: Option<&Surface>,
    edge_ends: Option<&EdgeEnds>,
    walk: &mut curves::Walk,
) -> Result<bool> {
    ensure_curve_nurb(k, c, level)?;
    curve_readonly_in_walk(
        k,
        c,
        list,
        level,
        key,
        polar_key,
        trim_surface,
        edge_ends,
        walk,
    )
}

/// Read-only virtual curve check, once [`ensure_curve_nurb`] has materialized any
/// missing NURB on `c`. Takes `&Curve` so callers can borrow surfaces directly from
/// `&Brep` and evaluate multiple edges in parallel.
#[allow(clippy::too_many_arguments)]
fn curve_readonly(
    k: &Kernel,
    c: &Curve,
    list: Option<&mut AssertArray>,
    level: u8,
    key: ObjectKey,
    polar_key: ObjectKey,
    trim_surface: Option<&Surface>,
    edge_ends: Option<&EdgeEnds>,
) -> Result<bool> {
    let mut walk = curves::Walk::new(key);
    curve_readonly_in_walk(
        k,
        c,
        list,
        level,
        key,
        polar_key,
        trim_surface,
        edge_ends,
        &mut walk,
    )
}

#[allow(clippy::too_many_arguments)]
fn curve_readonly_in_walk(
    k: &Kernel,
    c: &Curve,
    list: Option<&mut AssertArray>,
    level: u8,
    key: ObjectKey,
    polar_key: ObjectKey,
    trim_surface: Option<&Surface>,
    edge_ends: Option<&EdgeEnds>,
    walk: &mut curves::Walk,
) -> Result<bool> {
    let given = level == super::LEVEL_GIVEN;
    let mut list = list;
    match c.kind() {
        CurveKind::BSpline(x) => {
            x.assert_valid_on_edge(k, list, given, key, trim_surface, edge_ends)
        }
        CurveKind::Line(x) => x.assert_valid_on_prepared(k, list, given, key, trim_surface),
        CurveKind::Ellipse(x) => {
            x.assert_valid_on_prepared(k, list, given, key, polar_key, trim_surface)
        }
        CurveKind::Parabola(x) => {
            let analytic = x.is_analytic();
            let bounded = x.is_bounded();
            let base = x.base();
            let is_degenerate = |tol: f64| base.is_degenerate(k, tol, None);
            base.assert_valid_with(
                k,
                list.as_deref_mut(),
                given,
                key,
                &DerivedOverrides {
                    degree: None,
                    analytic,
                    bounded,
                    is_degenerate: &is_degenerate,
                    trim_surface,
                    edge_ends,
                },
            )
        }
        CurveKind::Hyperbola(x) => {
            let analytic = x.is_analytic();
            let bounded = x.is_bounded();
            let base = x.base();
            let is_degenerate = |tol: f64| base.is_degenerate(k, tol, None);
            base.assert_valid_with(
                k,
                list.as_deref_mut(),
                given,
                key,
                &DerivedOverrides {
                    degree: None,
                    analytic,
                    bounded,
                    is_degenerate: &is_degenerate,
                    trim_surface,
                    edge_ends,
                },
            )
        }
        CurveKind::Hermite(_) => curves::hermite_curve(k, c, list, level, key),
        CurveKind::Projected(_) => curves::projected_curve(k, c, list, level, key, walk),
        CurveKind::Offset(_) => curves::offset_curve(k, c, list, level, key),
        CurveKind::CrvOnSurf(_) | CurveKind::TangentField(_) => {
            curves::crv_on_surf(k, c, list, level, key, walk)
        }
        CurveKind::CrvInVolume(_) => curves::crv_in_volume(k, c, list, level, key, walk),
        // no override: SmCurve::AssertValid
        CurveKind::Iso(_) | CurveKind::Conic(_) | CurveKind::Composite(_) => {
            c.assert_valid(list, given, key)
        }
    }
}

/// The membership sets the edge-use checks share across a run.
#[derive(Default)]
pub(super) struct EdgeSets {
    loopuse_edgeuses: BTreeMap<LoopuseId, BTreeSet<EdgeuseId>>,
    wire_edges: BTreeMap<ShellId, BTreeSet<EdgeId>>,
}

/// Not upstream (fork tangency-labs/smlib ecf1963, WR-668): what the fork's
/// `sm_IsZeroSpeedTangentEnd` reads from the edge `e` of a curve it checks, built
/// before the check since a Rust curve does not point back to its edge.
///
/// # Errors
///
/// The arena lookups'.
pub(crate) fn edge_ends(k: &Kernel, b: &Brep, e: EdgeId) -> Result<EdgeEnds> {
    let interval = b.edge(e)?.interval;
    Ok(EdgeEnds {
        interval,
        faces_tangent: [
            faces_tangent_at(k, b, e, interval.min()),
            faces_tangent_at(k, b, e, interval.max()),
        ],
        bounds_plane: bounds_plane(b, e)?,
        section_radius: section_radius(b, e)?,
    })
}

/// Not in the fork (tangency-labs/solidcraft#38974): where the faces of the edge's uses
/// lie on exactly one plane (unit normal `n`) and one cylinder (radius `R`, unit axis
/// `a`, semi-angle exactly 0) and the plane crosses the axis (`n . a` not 0), the
/// smallest radius of curvature of the plane's section of the cylinder: `R |n . a|`.
///
/// The section is an ellipse with semi-axes `R` and `R / |n . a|` (a plane at the angle
/// `θ` to the axis, `|n . a| = |cos θ|`, stretches the circle by `1 / |n . a|` across
/// the axis), and an ellipse with semi-axes `b <= a_e` has its smallest radius of
/// curvature `b^2 / a_e` at the ends of its major axis (Goldman, "Curvature formulas for
/// implicit curves and surfaces", *Computer Aided Geometric Design* 22, 2005, the plane
/// curve's curvature from its implicit equation), so every arc of the section turns no
/// tighter than `R^2 / (R / |n . a|) = R |n . a|`. A plane nearly parallel to the axis
/// gives a long, thin ellipse whose ends turn very tightly: their radius is that small,
/// and so is the edge's curve there.
///
/// `None` for any other set of faces, a cone, a frame whose axes are not finite or of
/// zero length, and a plane parallel to the axis (`n . a` of 0: two lines, no ends).
///
/// # Errors
///
/// The arena lookups'.
fn section_radius(b: &Brep, e: EdgeId) -> Result<Option<f64>> {
    let mut normal = None;
    let mut cylinder = None;
    for &eu in &b.edge(e)?.edgeuses {
        let Some(f) = eu1::face(b, eu)? else {
            continue;
        };
        match b.face(f)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Plane(plane)) => {
                let n = plane.is_planar().1;
                let same = normal.is_some_and(|m: crate::math::Vec3| m.cross(n).length() == 0.0);
                if normal.is_some() && !same {
                    return Ok(None);
                }
                normal = Some(n);
            }
            Some(SurfaceKind::Cone(cone)) if cone.semi_angle_deg() == 0.0 => {
                let axis = cone.rev().position.z_axis();
                let radius = cone.base_radius().abs();
                if cylinder.is_some_and(|(a, r): (crate::math::Vec3, f64)| {
                    a.cross(axis).length() != 0.0 || r != radius
                }) {
                    return Ok(None);
                }
                cylinder = Some((axis, radius));
            }
            Some(_) => return Ok(None),
            None => {}
        }
    }
    let (Some(n), Some((a, radius))) = (normal, cylinder) else {
        return Ok(None);
    };
    let (ln, la) = (n.length(), a.length());
    // (written to accept: a NaN fails)
    let usable = ln > 0.0 && la > 0.0 && ln.is_finite() && la.is_finite() && radius.is_finite();
    if !usable {
        return Ok(None);
    }
    let cos = (n.dot(a) / (ln * la)).abs();
    let rho = radius * cos;
    Ok((rho > 0.0 && rho.is_finite()).then_some(rho))
}

/// Whether the edge bounds a planar outline, excluding an edge supported entirely
/// by two or more planes. Distinct intersecting planes constrain their common edge
/// to a line: coincident poles there are a removable parametrisation defect, not
/// the intrinsic zero-speed end of a curved glyph. Coplanar supports still use the
/// existing tangent-face rule. A sheet outline and a cap adjoining a curved wall
/// retain the planar-boundary exemption.
///
/// # Errors
///
/// The arena lookups'.
fn bounds_plane(b: &Brep, e: EdgeId) -> Result<bool> {
    let mut planes = BTreeSet::new();
    let mut has_other_support = false;
    for &eu in &b.edge(e)?.edgeuses {
        let Some(f) = eu1::face(b, eu)? else {
            continue;
        };
        match b.face(f)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Plane(_)) => {
                planes.insert(f);
            }
            Some(_) => has_other_support = true,
            None => {}
        }
    }
    Ok(!planes.is_empty() && (planes.len() == 1 || has_other_support))
}

/// Whether the faces of the edge `e`'s uses are tangent at its parameter `edge_end`:
/// each face's normal at its use's UV trim point there (the trim's parameter clamped
/// to its natural interval) parallel to the first one's within `SM_CONTINUITY_ANGLE`,
/// and at least two such faces (the fork's face loop of `sm_IsZeroSpeedTangentEnd`).
/// A use without face, surface or UV trim is passed over; a failed evaluation is
/// `false`. `Err` only for [`crate::SolidError::Unported`] and arena lookups.
fn faces_tangent_at(k: &Kernel, b: &Brep, e: EdgeId, edge_end: f64) -> Result<bool> {
    // SM_CONTINUITY_ANGLE is SM_ANG_TOL_DEG
    let sin_tol = det::sin(ANG_TOL_DEG * (PI / 180.0));
    let mut faces = 0usize;
    let mut first_normal = crate::math::Vec3::ZERO;
    for &eu in &b.edge(e)?.edgeuses {
        let Some(f) = eu1::face(b, eu)? else {
            continue;
        };
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            continue;
        };
        let Some(trim) = b.edgeuse(eu)?.uv_trim_curve.as_ref() else {
            continue;
        };
        let t = trim.natural_interval().clamp_value(edge_end);
        let uv = match trim.evaluate_point(k, t) {
            Ok(p) => crate::geom::vector2d::Point2::new(p.x, p.y),
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => return Ok(false),
        };
        let normal = match surface.evaluate_normal(
            k,
            uv,
            crate::nurbs::knots::Side::Left,
            crate::nurbs::knots::Side::Left,
        ) {
            Ok(n) => n,
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => return Ok(false),
        };
        if faces == 0 {
            first_normal = normal;
        } else if first_normal.cross(normal).length() > sin_tol {
            return Ok(false);
        }
        faces += 1;
    }
    Ok(faces >= 2)
}

/// Whether checking curve `c` through [`curve_readonly_in_walk`] can ever read
/// [`EdgeEnds`] (`is_zero_speed_tangent_end`, WR-668): only `BSpline`, `Parabola`, and
/// `Hyperbola` checks pass `edge_ends`, and `is_zero_speed_tangent_end` returns `false`
/// before reading `edge_ends` unless the NURB has `n >= 2` and a start or end control
/// point pair coincides within `EFF_ZERO * (1 + max_dimension)`.
fn curve_may_read_edge_ends(c: &Curve) -> bool {
    let base = match c.kind() {
        CurveKind::BSpline(b) => b,
        CurveKind::Parabola(p) => p.base(),
        CurveKind::Hyperbola(h) => h.base(),
        _ => return false,
    };
    let Some(nurb) = base.nurb.as_ref() else {
        // Parabola / Hyperbola may materialize their NURB inside `ensure_curve_nurb`.
        return matches!(c.kind(), CurveKind::Parabola(_) | CurveKind::Hyperbola(_));
    };
    let n = nurb.n();
    if n < 2 {
        return false;
    }
    let pw = nurb.cpts();
    let end_coincident = |i_end: usize, i_next: usize| {
        let (Some(&p_end), Some(&p_next)) = (pw.get(i_end), pw.get(i_next)) else {
            return true;
        };
        let euclid = p_end.to_euclid();
        let scaled_zero = EFF_ZERO * (1.0 + euclid.max_dimension());
        let dist = crate::nurbs::geom::dist_cpt_cpt(p_end, p_next);
        !(dist.is_finite() && scaled_zero.is_finite())
            || crate::geom::tol::is_zero_to_tol(dist, scaled_zero)
    };
    end_coincident(0, 1) || end_coincident(n, n - 1)
}

/// Not in the fork (tangency-labs/solidcraft#38974): whether checking `c` can read
/// [`EdgeEnds::section_radius`] (the `SmBSplineCurve` radius test only).
fn curve_may_read_section(c: &Curve) -> bool {
    matches!(c.kind(), CurveKind::BSpline(_))
}

/// Not in the fork (tangency-labs/solidcraft#38974): the edge's [`EdgeEnds`] for a curve
/// that cannot read its zero-speed ends ([`curve_may_read_edge_ends`] is `false`), where
/// the edge has a plane-cylinder section's radius ([`section_radius`]); `None` otherwise.
/// Without a zero-speed end `is_zero_speed_tangent_end` returns before it reads the faces'
/// tangency, so that is not evaluated (each end reads `false`, never consulted); the rest
/// is the edge's own, as [`edge_ends`] builds it.
///
/// # Errors
///
/// The arena lookups'.
fn section_ends(b: &Brep, e: EdgeId) -> Result<Option<EdgeEnds>> {
    let Some(radius) = section_radius(b, e)? else {
        return Ok(None);
    };
    Ok(Some(EdgeEnds {
        interval: b.edge(e)?.interval,
        faces_tangent: [Ok(false), Ok(false)],
        bounds_plane: bounds_plane(b, e)?,
        section_radius: Some(radius),
    }))
}

/// Runs the edge's curve check through [`curve`] on the curve held by the edge.
fn edge_curve_check(
    k: &Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    e: EdgeId,
    shared_ends: &mut Option<EdgeEnds>,
) -> Result<bool> {
    let level = cx.rep.level;
    let needs_ends = b
        .edge(e)?
        .curve
        .as_ref()
        .is_some_and(curve_may_read_edge_ends);
    // not in the fork (tangency-labs/solidcraft#38974): a B-spline curve that cannot read
    // the zero-speed ends still reads a plane-cylinder section's radius
    let section = match b.edge(e)?.curve.as_ref() {
        Some(c) if !needs_ends && curve_may_read_section(c) => section_ends(b, e)?,
        _ => None,
    };
    let ends = if needs_ends {
        if shared_ends.is_none() {
            *shared_ends = Some(edge_ends(k, b, e)?);
        }
        shared_ends.as_ref()
    } else {
        section.as_ref()
    };
    give_edge_nurb(k, b, e, level)?;
    let list = cx.rep.array.as_deref_mut();
    let Some(c) = b.edge(e)?.curve.as_ref() else {
        return Ok(true);
    };
    curve_readonly(
        k,
        c,
        list,
        level,
        geometry_key(EDGE_CURVE_SPACE, e.index()),
        geometry_key(20004, e.index()),
        None,
        ends,
    )
}

/// Read-only curve check results for one dirty edge, precomputed directly on `&Brep` by
/// [`precompute_edges_readonly`].
pub(super) struct EdgeCurvesPrecomputed {
    ends: Option<EdgeEnds>,
    edge_curve: Option<(bool, Option<AssertArray>)>,
    trims: BTreeMap<EdgeuseId, (bool, Option<AssertArray>)>,
}

/// `c` as the walk checks it, once [`ensure_curve_nurb`] has run on it: `c` itself where that
/// builds nothing, else an evaluation copy given the NURB, so the B-rep is not written before
/// the walk comes to the curve (the walk builds the same NURB on the curve itself there).
fn as_checked<'c>(k: &Kernel, c: &'c Curve, level: u8) -> Result<std::borrow::Cow<'c, Curve>> {
    if !needs_curve_nurb(c, level) {
        return Ok(std::borrow::Cow::Borrowed(c));
    }
    let mut copy = c.clone_for_evaluation()?;
    ensure_curve_nurb(k, &mut copy, level)?;
    Ok(std::borrow::Cow::Owned(copy))
}

/// Precomputes [`edge_ends`], 3D edge `curve_readonly`, and edgeuse UV trim `curve_readonly`
/// for dirty edges directly on `&Brep` via [`crate::beside::work_beside`] without cloning the
/// body or duplicating the edge validation pass. Nothing is written to `b`: a curve the walk
/// gives a NURB is checked on a copy given the same NURB, and the walk builds it on the curve
/// itself when it comes to it, as a walk on one thread does; each worker polls the cancel token
/// before each edge and each use.
pub(super) fn precompute_edges_readonly(
    k: &mut Kernel,
    b: &Brep,
    edges: &[EdgeId],
    level: u8,
    keep_reports: bool,
) -> Result<BTreeMap<EdgeId, Result<EdgeCurvesPrecomputed>>> {
    if edges.len() < 4 || crate::beside::declines(k) {
        return Ok(BTreeMap::new());
    }
    let dirty: Vec<EdgeId> = edges
        .iter()
        .copied()
        .filter(|&e| !crate::geom::check_memo::edge_clean(k, e))
        .collect();
    super::precompute(k, &dirty, |wk, &e| {
        (e, precompute_edge(wk, b, e, level, keep_reports))
    })
}

fn precompute_edge(
    wk: &Kernel,
    b: &Brep,
    e: EdgeId,
    level: u8,
    keep_reports: bool,
) -> Result<EdgeCurvesPrecomputed> {
    const OP: &str = "topology::brep::validation::assert_valid::edge";
    wk.check_cancelled(OP)?;
    let rec = b.edge(e)?;
    // (only where a check below can read them, as the walk works them out)
    let trim_reads_ends = |&eu: &EdgeuseId| {
        b.edgeuse(eu).is_ok_and(|r| {
            r.edge == Some(e)
                && r.uv_trim_curve
                    .as_ref()
                    .is_some_and(curve_may_read_edge_ends)
        })
    };
    let ends = if rec.curve.as_ref().is_some_and(curve_may_read_edge_ends)
        || rec.edgeuses.iter().any(trim_reads_ends)
    {
        Some(edge_ends(wk, b, e)?)
    } else {
        None
    };
    // not in the fork (tangency-labs/solidcraft#38974): without those ends a B-spline still reads
    // a plane-cylinder section's radius, as in the walk's own checks
    let mine = |&eu: &EdgeuseId| {
        b.edgeuse(eu).is_ok_and(|r| {
            r.edge == Some(e) && r.uv_trim_curve.as_ref().is_some_and(curve_may_read_section)
        })
    };
    let section = if ends.is_none()
        && (rec.curve.as_ref().is_some_and(curve_may_read_section) || rec.edgeuses.iter().any(mine))
    {
        section_ends(b, e)?
    } else {
        None
    };
    let read = ends.as_ref().or(section.as_ref());
    let edge_curve = if let Some(c) = rec.curve.as_ref() {
        let c = as_checked(wk, c, level)?;
        let mut arr = keep_reports.then(AssertArray::new);
        let ok = curve_readonly(
            wk,
            &c,
            arr.as_mut(),
            level,
            geometry_key(EDGE_CURVE_SPACE, e.index()),
            geometry_key(20004, e.index()),
            None,
            read,
        )?;
        Some((ok, arr))
    } else {
        None
    };
    let mut trims = BTreeMap::new();
    for &eu in &rec.edgeuses {
        wk.check_cancelled(OP)?;
        let use_rec = b.edgeuse(eu)?;
        // (a use listed here whose edge is another is checked with that edge's ends, as the
        // walk's edge use check reads them: left to it)
        if use_rec.edge != Some(e) {
            continue;
        }
        if let Some(c) = use_rec.uv_trim_curve.as_ref() {
            let trim_surface = match eu1::face(b, eu)? {
                Some(f) => b.face(f)?.surface.as_ref(),
                None => None,
            };
            let c = as_checked(wk, c, level)?;
            let mut arr = keep_reports.then(AssertArray::new);
            let ok = curve_readonly(
                wk,
                &c,
                arr.as_mut(),
                level,
                super::uv_trim_reporter(eu),
                geometry_key(20005, eu.index()),
                trim_surface,
                read,
            )?;
            trims.insert(eu, (ok, arr));
        }
    }
    Ok(EdgeCurvesPrecomputed {
        ends,
        edge_curve,
        trims,
    })
}

/// `SmEdge::AssertValid(SM_NO_WALK)`.
#[allow(clippy::too_many_lines)]
pub(super) fn edge(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    e: EdgeId,
    pre: Option<Result<EdgeCurvesPrecomputed>>,
) -> Result<bool> {
    const C: i64 = class::EDGE;
    let this = EntityRef::Edge(e);
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::owning(b, cx, this)?;
    }
    let need = cx.rep.need(0);

    // 0: Edge has a curve
    let interval = b.edge(e)?.interval;
    let has_curve = b.edge(e)?.curve.is_some();
    rtn &= cx.rep.this_bool(b, C, this, 0, !need || has_curve)?;
    if let Some(c) = b.edge(e)?.curve.as_ref() {
        // 1: Edge and Curve both have the same context
        let natural = c.natural_interval();
        rtn &= cx.rep.this_bool(b, C, this, 1, true)?;
        // 2: Edge's interval is contained within the curve's Natural interval
        let ok = !need || interval.is_contained_by(&natural, EFF_ZERO);
        rtn &= cx.rep.this_bool(b, C, this, 2, ok)?;
    }

    // not upstream: the geometric tests of an edge whose neighbourhood passed them on a
    // body before are skipped ([`crate::geom::check_memo`]); the structural ones run
    let geo = !crate::geom::check_memo::edge_clean(k, e);

    // Check all connected Edgeuses (`edge_ends` is computed lazily at most once for the edge
    // and its edgeuses, only if a curve or UV trim can actually read it).
    let edgeuses = b.edge(e)?.edgeuses.clone();
    // (a precomputed failure is the walk's to meet: it checks the edge itself, so the failure
    // comes where a walk on one thread meets it, after the reports and NURBs before it)
    let mut pre = match pre {
        Some(Ok(p)) if geo => Some(p),
        _ => None,
    };
    let mut shared_ends = pre.as_mut().and_then(|p| p.ends.take());

    // Check Edge->Curve
    if has_curve && geo {
        if let Some((ok, arr)) = pre.as_mut().and_then(|p| p.edge_curve.take()) {
            // (the NURB the check of the curve builds, built here as the walk builds it)
            give_edge_nurb(k, b, e, cx.rep.level)?;
            if let (Some(dst), Some(src)) = (cx.rep.array.as_deref_mut(), arr) {
                for report in src.reports() {
                    dst.add_unique_delete_duplicate(report.clone());
                }
            }
            rtn &= ok;
        } else {
            rtn &= edge_curve_check(k, b, cx, e, &mut shared_ends)?;
        }
    }

    // 3: Edges must have uses
    rtn &= cx
        .rep
        .this_bool(b, C, this, 3, !need || !edgeuses.is_empty())?;
    // not upstream: the binormals this edge's check evaluates, each kept while the
    // B-rep is unwritten (see [`Binormals`])
    let mut binormals = Binormals::default();
    for &eu in &edgeuses {
        let trim_pre = pre.as_mut().and_then(|p| p.trims.remove(&eu));
        rtn &= edgeuse(
            k,
            b,
            cx,
            eu,
            &mut binormals,
            Some(e),
            &mut shared_ends,
            trim_pre,
        )?;
    }

    let edge_tol = tedge::tolerance(b, e)?;
    if geo {
        let curve_length = {
            let c = super::super::required(b.edge(e)?.curve.as_ref())?;
            c.approximate_length(k, &interval, 5, false)?.0
        };

        // 7: Edge Length must be larger than its tolerance
        let ok = !need || curve_length >= edge_tol - EFF_ZERO;
        rtn &= cx
            .rep
            .this_value(b, C, this, 7, ok, edge_tol, || curve_length - edge_tol)?;

        // 13: Edge->Curve must be within SmTol::GetXSectTol3d(Edge, GenSurface) of all
        // Face->Surfaces (level 2)
        let xsect_tol = edge_tol + edge_tol;
        let mut max_gap = 0.0;
        let ok = !cx.rep.need(2) || {
            if k.memoize_curve_caches && sampled_edge13_passes_on_net(k, b, e, &mut cx.net_gaps)? {
                true
            } else {
                let (passed, gap) = seams::assert_test_edge13(k, b, e)?;
                max_gap = gap;
                passed
            }
        };
        rtn &= cx
            .rep
            .this_value(b, C, this, 13, ok, xsect_tol, || max_gap)?;
    }

    // 14: Edge->Edgeuse orientations must alternate, SAME-OPPO-SAME-OPPO
    let ok = !need || assert_test_edge14(b, e)?;
    rtn &= cx.rep.this_bool(b, C, this, 14, ok)?;

    // Vertex cardinality and endpoint gaps
    let vertices = tedge::vertices(b, e, None)?;
    let num_verts = vertices.len();

    // 15: closed edges can only have one vert, open edges 2
    rtn &= cx
        .rep
        .this_bool(b, C, this, 15, !need || num_verts == 1 || num_verts == 2)?;
    // not upstream: with the edge's other geometric tests, these two are skipped where they
    // passed on a body before. Those tests can raise the tolerances of a body that lacks its
    // trims, so without them a gap that passed the first check of a body failed its second.
    if (num_verts == 1 || num_verts == 2) && has_curve && geo {
        if let Some(start) = tedge::start_vertex(b, e)? {
            let (vtx_pt, vtx_tol) = (b.vertex(start)?.point, b.vertex(start)?.tolerance);
            let edge_pt = edge_point(k, b, e, interval.min())?;
            let dist = vtx_pt.distance(edge_pt);
            // 16: start edge/vertex gap must be less than edge + vertex tolerance
            rtn &= cx
                .rep
                .this_bool(b, C, this, 16, !need || dist <= edge_tol + vtx_tol)?;
            if let Some(other) = tedge::other_vertex(b, e, Some(start))? {
                let (vtx_pt, vtx_tol) = (b.vertex(other)?.point, b.vertex(other)?.tolerance);
                let edge_pt = edge_point(k, b, e, interval.max())?;
                let dist = vtx_pt.distance(edge_pt);
                // 17: end edge/vertex gap must be less than edge + vertex tolerance
                rtn &= cx
                    .rep
                    .this_bool(b, C, this, 17, !need || dist <= edge_tol + vtx_tol)?;
            }
        }
    }

    // radial ordering of the faceuses round a manifold or spine edge
    if tedge::is_manifold(b, e)? || tedge::is_spine(b, e)? {
        let geo = geo
            || !(crate::geom::check_memo::radial_order_apart(k, e) || radial_faces_clean(k, b, e)?);
        rtn &= radial_order(k, b, cx, e, &vertices, &mut binormals, geo)?;
    }

    // all done
    Ok(rtn)
}

/// Not upstream: the binormals of one edge's check, `evaluate_binormal(eu, t, use_3d_only:
/// true, default options)` keyed by edge use and parameter. The edge-use check, the radial
/// walk's tie test and the radial order's sector directions each read the binormal of the
/// same edge use at the same parameter; a kept value is given back only while the B-rep's
/// [`Brep::write_stamps`] equal those it was evaluated under, and only a call that wrote
/// nothing is kept. `evaluate_binormal` reads only the kernel and the B-rep, so a kept
/// value is the one the call would return. Errors are not kept: the call runs again and
/// returns its error again.
#[derive(Default)]
pub(super) struct Binormals {
    /// The stamps the kept values were evaluated under.
    stamps: Option<crate::topology::WriteStamps>,
    /// The kept values: edge use, the parameter's bits, the binormal.
    kept: Vec<(EdgeuseId, u64, crate::topology::edgeuse::p2::BinormalEval)>,
}

impl Binormals {
    /// `evaluate_binormal(k, b, eu, t, true, &BinormalOptions::default())`, reusing the
    /// value kept for `eu` at `t` while the B-rep is unwritten.
    fn eval(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        eu: EdgeuseId,
        t: f64,
    ) -> Result<crate::topology::edgeuse::p2::BinormalEval> {
        let stamps = b.write_stamps();
        if self.stamps.as_ref() != Some(&stamps) {
            self.kept.clear();
            self.stamps = None;
        }
        let bits = t.to_bits();
        if let Some(&(_, _, eval)) = self.kept.iter().find(|x| x.0 == eu && x.1 == bits) {
            return Ok(eval);
        }
        let eval = evaluate_binormal(k, b, eu, t, true, &BinormalOptions::default())?;
        if b.write_stamps() == stamps {
            self.stamps = Some(stamps);
            self.kept.push((eu, bits, eval));
        }
        Ok(eval)
    }
}

/// The edge curve's point at `t` (`m_pCurve->EvaluatePoint`).
fn edge_point(k: &Kernel, b: &Brep, e: EdgeId, t: f64) -> Result<Point3> {
    let c = super::super::required(b.edge(e)?.curve.as_ref())?;
    c.evaluate_point(k, t)
}

/// The direction edge use `eu`'s face leaves the edge in at `t` (with its point,
/// tangent and face normal): its binormal, or with `step_off` (WR-540) the direction to
/// its point `step_off_dist` into the face, square to the edge; with `certified` (#18639)
/// the direction it holds for `eu`. The step's direction is read from the stepped point
/// itself, which sees where the face really is that far out. Where the step can't be
/// taken because it leaves the face's parameter range (a narrow face), it is the binormal
/// turned by the face's exact bend ([`bent_direction`]). It is kept as the binormal when
/// the step otherwise fails, the face gives no bend, or a unitisation fails.
fn sector_direction(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    t: f64,
    binormals: &mut Binormals,
    step_off: bool,
    step_off_dist: f64,
    certified: Option<&[(EdgeuseId, crate::math::Vec3)]>,
) -> Result<crate::topology::edgeuse::p2::BinormalEval> {
    use crate::topology::edgeuse::p2::{evaluate_binormal_step_off_or_left_face, StepOffOptions};
    let mut eval = binormals.eval(k, b, eu, t)?;
    if let Some(&(_, dir)) = certified.and_then(|c| c.iter().find(|(u, _)| *u == eu)) {
        eval.binormal = dir;
        return Ok(eval);
    }
    if !step_off {
        return Ok(eval);
    }
    let stepped = match crate::error::ignored(evaluate_binormal_step_off_or_left_face(
        k,
        b,
        eu,
        t,
        step_off_dist,
        &StepOffOptions::default(),
    ))? {
        Some(Ok(stepped)) => stepped,
        Some(Err(_left_face)) => {
            if let Some(dir) = bent_direction(k, b, eu, &eval, step_off_dist)? {
                eval.binormal = dir;
            }
            return Ok(eval);
        }
        None => return Ok(eval),
    };
    let Ok(unit_tan) = eval.tangent.unitize() else {
        return Ok(eval);
    };
    let mut away = stepped.point - eval.point;
    away = away - away.dot(unit_tan) * unit_tan;
    if let Ok(away) = away.unitize() {
        eval.binormal = away;
    }
    Ok(eval)
}

/// Not upstream: the direction to edge use `eu`'s face a distance `step` into it, square to
/// the edge, from its binormal and its exact bend at the edge point
/// ([`crate::eval::radial::turned`]), for where the point step can't be taken. `None`
/// without a face surface, or where the bend is not finite or is 0: a face whose second
/// derivatives vanish on the edge (a spline face tangent along it) bends at a higher order,
/// which the binormal alone does not show.
///
/// # Errors
///
/// The surface's second-derivative evaluation's.
fn bent_direction(
    k: &Kernel,
    b: &Brep,
    eu: EdgeuseId,
    eval: &crate::topology::edgeuse::p2::BinormalEval,
    step: f64,
) -> Result<Option<crate::math::Vec3>> {
    let Some(f) = eu1::face(b, eu)? else {
        return Ok(None);
    };
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let [_, du, dv, duv, duu, dvv] = surface.evaluate_2nd_derivatives(k, eval.uv, false, false)?;
    let (ray, tangent) = (eval.binormal, eval.tangent);
    Ok(
        crate::eval::radial::bend(du, dv, duu, duv, dvv, ray, tangent)
            .filter(|&bend| bend != 0.0)
            .and_then(|bend| crate::eval::radial::turned(ray, tangent, bend, step)),
    )
}

/// Not upstream: the radial edge-use walk of [`edge`] alone, where [`edge`] runs it (a
/// manifold or spine edge; `true` for any other edge).
pub(super) fn radial_order_alone(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    e: EdgeId,
) -> Result<bool> {
    if !(tedge::is_manifold(b, e)? || tedge::is_spine(b, e)?) {
        return Ok(true);
    }
    let vertices = tedge::vertices(b, e, None)?;
    radial_order(k, b, cx, e, &vertices, &mut Binormals::default(), true)
}

/// Not upstream: whether the face of every use round edge `e` passed its geometric tests on
/// a body before ([`crate::geom::check_memo`]). With `e`'s own neighbourhood clean too, the
/// radial order's geometric tests (9 and 10) read nothing that is not in those digests: the
/// binormals of `e`'s uses read `e`'s curve, the uses' trims and the faces' surfaces (`e`'s
/// digest), and where two of them tie, the step into the faces certified past their contact
/// band ([`super::tangent_sections`]) reads the faces' other boundaries, their edges' curves,
/// intervals and tolerances and their vertices (the faces' digests). Where none tie, `e`'s
/// digest is enough ([`crate::geom::check_memo::radial_order_apart`]). A use without a face
/// counts as not clean.
fn radial_faces_clean(k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
    for &eu in &b.edge(e)?.edgeuses {
        match eu1::face(b, eu)? {
            Some(f) if crate::geom::check_memo::face_clean(k, f) => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// The radial edge-use walk of `SmEdge::AssertValid` (tests 8-11). (not upstream) Without
/// `geo` the walk runs and tests 8 and 11 with it, and the angle tests 9 and 10, which
/// passed on the same neighbourhood before ([`radial_faces_clean`],
/// [`crate::geom::check_memo::radial_order_apart`]), are skipped with the binormals they read.
fn radial_order(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    e: EdgeId,
    vertices: &[Option<crate::topology::VertexId>],
    binormals: &mut Binormals,
    geo: bool,
) -> Result<bool> {
    const C: i64 = class::EDGE;
    let this = EntityRef::Edge(e);
    let mut rtn = true;
    let need = cx.rep.need(0);

    // Check consistency of contained Edgeuses
    let mut target = super::super::required(eu1::primary_edgeuse(b, e)?)?;
    let mut radial = super::super::required(eu1::radial(b, target)?)?;
    let mut angles: Vec<f64> = Vec::new();
    let extent = b.edge(e)?.interval;
    let mut primary: Option<EdgeuseId> = None;
    let mut primary_bivec = Point3::UNDEF;
    let mut primary_tangent = Point3::UNDEF;
    let circle = Extent1d::from_min_max(0.0, 360.0);
    let bound = b.edge(e)?.edgeuses.len() + 1;

    // Must watch out for zero sectors: coincident faces.
    let mut have_nonzero_angle = false;

    // Not upstream (WR-540; the fork's tangency-labs/smlib@5533bbb, #383): a sector
    // between faces tangent along the edge (a cylinder touching a plane it rests on, left
    // by a boolean as a non-manifold edge) has binormals that agree to first order, so the
    // binormal angles tie (or differ by rounding, either way round) and cannot show the
    // order. Where any sector is that narrow, every face is measured by the direction from
    // the edge to its point a short step into the face (20 edge tolerances, as
    // IsConvexRadialSector steps). Not upstream (#18639): round a line edge whose faces
    // are planes and cylinders along it, every face is read instead at the step that
    // `tangent_sections` certifies past the tangent faces' contact band, where one is.
    let seq_param = extent.evaluate(0.456);
    let edge_tol = tedge::tolerance(b, e)?;
    let step_off_dist = 20.0 * edge_tol;
    let tie_dot = det::cos(ANG_TOL_DEG * PI / 180.0);
    let num_eus = b.edge(e)?.edgeuses.len();
    let mut walked: Vec<(EdgeuseId, EdgeuseId, bool)> = Vec::new();
    let mut eu = target;
    let mut sectors = 0usize;
    while let Some(rad) = eu1::radial(b, eu)?.filter(|_| geo) {
        if !eu1::is_loop_edgeuse(b, eu)? || !eu1::is_loop_edgeuse(b, rad)? {
            break;
        }
        let b0 = crate::error::ignored(binormals.eval(k, b, eu, seq_param))?;
        let b1 = crate::error::ignored(binormals.eval(k, b, rad, seq_param))?;
        let mut tie = false;
        if let (Some(b0), Some(b1)) = (b0, b1) {
            if let (Ok(u0), Ok(u1)) = (b0.binormal.unitize(), b1.binormal.unitize()) {
                tie = u0.dot(u1) > tie_dot;
            }
        }
        walked.push((eu, rad, tie));
        sectors += 1;
        match eu1::mate(b, rad)? {
            Some(next) if next != target && sectors < num_eus => eu = next,
            _ => break,
        }
    }
    let step_off = walked.iter().any(|s| s.2);
    let certified = if step_off {
        super::tangent_sections::tangent_directions(k, b, e, seq_param, edge_tol, &walked)?
    } else {
        None
    };

    let mut steps = 0;
    while Some(target) != primary {
        steps += 1;
        if steps > bound {
            return Err(super::super::invalid("radial edge-use walk does not close"));
        }
        // 8: Edgeuses of Manifold and Spine edges must be of Type SmLoopuse_TYPE
        let target_loop = eu1::is_loop_edgeuse(b, target)?;
        let radial_loop = eu1::is_loop_edgeuse(b, radial)?;
        rtn &= cx.rep.this_bool(b, C, this, 8, !need || target_loop)?;
        rtn &= cx.rep.this_bool(b, C, this, 8, !need || radial_loop)?;
        if !(target_loop && radial_loop) {
            // upstream does not advance and loops forever
            return Err(super::super::invalid(
                "manifold edge with a non-loop edge use",
            ));
        }
        if !geo {
            // 11 only, after the first sector, as below
            if primary.is_some() {
                for eu in [target, radial] {
                    let v = match eu1::vertexuse(b, eu)? {
                        Some(vu) => tvu::vertex(b, vu)?,
                        None => None,
                    };
                    let ok = !need || vertices.contains(&v);
                    rtn &= cx.rep.this_bool(b, C, this, 11, ok)?;
                }
            }
            primary.get_or_insert(target);
            target = super::super::required(eu1::mate(b, radial)?)?;
            radial = super::super::required(eu1::radial(b, target)?)?;
            continue;
        }
        let t = extent.evaluate(0.456);
        let certified = certified.as_deref();
        let target_eval = sector_direction(
            k,
            b,
            target,
            t,
            binormals,
            step_off,
            step_off_dist,
            certified,
        )?;
        let radial_eval = sector_direction(
            k,
            b,
            radial,
            t,
            binormals,
            step_off,
            step_off_dist,
            certified,
        )?;

        // 1st iteration save variables
        if primary.is_none() {
            primary = Some(target);
            primary_bivec = target_eval.binormal;
            primary_tangent = target_eval.tangent;
        }

        // Primary BiVec to current Radial BiVec Angle (status ignored)
        let angle_rad = primary_tangent
            .ccw_angle_between(primary_bivec, radial_eval.binormal)
            .unwrap_or(0.0);
        let mut angle_deg = rad_to_deg(angle_rad);
        if angle_deg < -EFF_ZERO {
            angle_deg += 360.0;
        }
        if have_nonzero_angle && angle_deg <= 0.0 + EFF_ZERO {
            angle_deg += 360.0;
        }
        if !have_nonzero_angle && angle_deg > 360.0 + EFF_ZERO {
            angle_deg -= 360.0;
            have_nonzero_angle = angle_deg.abs() > EFF_ZERO;
        }

        // After the first sector
        if let Some(&last) = angles.last() {
            if is_zero(angle_deg) && primary == eu1::mate(b, radial)? {
                angle_deg = 360.0;
            }
            // 9: increasing angles between ordered RadialEUs and PrimaryEdgeuse
            let ok = !need || angle_deg > last - EFF_ZERO;
            rtn &= cx
                .rep
                .this_value(b, C, this, 9, ok, EFF_ZERO, || angle_deg - last)?;
            // 10: angle between every RadialEU and the PrimaryEdgeuse is within [0 360]
            let ok = !need || circle.contains_value(angle_deg, EFF_ZERO);
            rtn &= cx
                .rep
                .this_value(b, C, this, 10, ok, EFF_ZERO, || UNDEF_DOUBLE)?;
            // 11: all Edge->Edgeuse->Vertexuse->Vertices map to the same two vertices
            for eu in [target, radial] {
                let v = match eu1::vertexuse(b, eu)? {
                    Some(vu) => tvu::vertex(b, vu)?,
                    None => None,
                };
                let ok = !need || vertices.contains(&v);
                rtn &= cx.rep.this_bool(b, C, this, 11, ok)?;
            }
        }
        angles.push(angle_deg);

        target = super::super::required(eu1::mate(b, radial)?)?;
        radial = super::super::required(eu1::radial(b, target)?)?;
    }
    // (not upstream) no face was stepped into, so the angles came of the binormals alone
    if geo && !step_off {
        crate::geom::check_memo::note_radial_order_apart(k, e);
    }
    Ok(rtn)
}

/// Checks Edge test 13 (`IsOnFaceEdgeForm`) using already-cached gaps and per-sample net
/// upper bounds for procedural faces (matching the 20-sample gap measurement of
/// `seams::assert_test_edge13`, not a full-span curve enclosure). Returns `Ok(true)` only
/// when every incident face of `e` is bounded within `xsect_tol_3d` at all sample
/// parameters; returns `Ok(false)` otherwise so the caller runs exact `seams::assert_test_edge13`.
fn sampled_edge13_passes_on_net(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    net_gaps: &mut super::NetGapCache,
) -> Result<bool> {
    use crate::geom::tol::{self, SmallTopoType};
    use crate::topology::face::p2 as face2;

    let faces = tedge::faces(b, e, None)?;
    let edge_zone = tol::zone_tol3d(k, tedge::tolerance(b, e)?);
    for f in faces {
        let Some(eu) = tedge::edgeuse_of_face(b, e, Some(f))? else {
            continue;
        };
        if !eu1::has_edge_face_gap(b, eu)? {
            continue;
        }
        let face = eu1::face(b, eu)?;
        let face_zone = match face {
            Some(face) => tol::zone_tol3d(k, face2::tolerance(b, face)?),
            None => tol::zone_tol_3d(k, SmallTopoType::NormalSize),
        };
        let xsect_tol_3d = tol::xsect_tol_3d_from_zones(k, edge_zone, face_zone);
        if let Some(&upper) = net_gaps.sampled_edge_face.get(&eu) {
            if upper <= xsect_tol_3d {
                continue;
            }
        }
        let cached = b.edgeuse(eu)?.max_edge_face_gap;
        if cached.is_init() {
            if cached.gap_3d > xsect_tol_3d {
                return Ok(false);
            }
            continue;
        }
        let mate = eu1::mate(b, eu)?;
        let passed = super::brep::try_bound_sampled_edge_face_gap_on_net(
            k,
            b,
            f,
            e,
            eu,
            mate,
            xsect_tol_3d,
            net_gaps,
        )?
        .is_some();
        if !passed {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `sm_AssertTestEdge14`: the edge-use orientations alternate round the edge.
fn assert_test_edge14(b: &Brep, e: EdgeId) -> Result<bool> {
    let mut rtn = true;
    let Some(first) = eu1::primary_edgeuse(b, e)? else {
        return Ok(true);
    };
    let bound = b.edge(e)?.edgeuses.len() + 1;
    let mut this = Some(first);
    let mut mate = eu1::mate(b, first)?;
    let mut mate_radial = match mate {
        Some(m) => eu1::radial(b, m)?,
        None => None,
    };
    let mut steps = 0;
    while let (Some(t), Some(m), Some(r)) = (this, mate, mate_radial) {
        steps += 1;
        if steps > bound {
            return Err(super::super::invalid("radial edge-use walk does not close"));
        }
        rtn &= eu1::orientation(b, t)? != eu1::orientation(b, m)?;
        rtn &= eu1::orientation(b, m)? != eu1::orientation(b, r)?;

        // Get next set of EUs to compare
        this = Some(r);
        mate = eu1::mate(b, r)?;
        mate_radial = match mate {
            Some(m) => eu1::radial(b, m)?,
            None => None,
        };
        if this == Some(first) || !rtn {
            break;
        }
    }
    Ok(rtn)
}

/// Whether `eu` is in its loop use's edge-use walk (cached per loop use).
fn in_loopuse(b: &Brep, cx: &mut Cx<'_>, lu: LoopuseId, eu: EdgeuseId) -> Result<bool> {
    if let std::collections::btree_map::Entry::Vacant(slot) =
        cx.edge_sets.loopuse_edgeuses.entry(lu)
    {
        let set: BTreeSet<EdgeuseId> = eu1::loopuse_edgeuses(b, lu)?.into_iter().collect();
        slot.insert(set);
    }
    Ok(cx
        .edge_sets
        .loopuse_edgeuses
        .get(&lu)
        .is_some_and(|s| s.contains(&eu)))
}

/// Whether `e` is a wire edge of shell `s` (cached per shell).
fn in_wire_shell(
    k: &mut Kernel,
    b: &Brep,
    cx: &mut Cx<'_>,
    s: ShellId,
    e: Option<EdgeId>,
) -> Result<bool> {
    if let std::collections::btree_map::Entry::Vacant(slot) = cx.edge_sets.wire_edges.entry(s) {
        let set: BTreeSet<EdgeId> = crate::topology::shell::wire_edges(k, b, s)?
            .into_iter()
            .collect();
        slot.insert(set);
    }
    Ok(e.is_some_and(|e| {
        cx.edge_sets
            .wire_edges
            .get(&s)
            .is_some_and(|w| w.contains(&e))
    }))
}

/// 5-segment polyline length of `trim` lifted onto `surface` over `interval`: matches
/// `CrvOnSurf::new(trim.clone_for_evaluation(), s.clone_for_evaluation(), None, 0)` +
/// `approximate_length(k, &on_surface, interval, 5, false)` bit-for-bit without cloning
/// `trim` or `surface` or allocating a `CrvOnSurf`.
fn uv_trim_approx_length_on_surface(
    k: &Kernel,
    trim: &Curve,
    surface: &Surface,
    interval: &Extent1d,
) -> Result<f64> {
    let leaf_trim = matches!(
        trim.kind(),
        CurveKind::BSpline(_)
            | CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Parabola(_)
            | CurveKind::Hyperbola(_)
    );
    if !leaf_trim {
        Surface::check_curve_evaluation_copy_depth(trim, 1)?;
    }
    let leaf_surface = matches!(
        surface.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    );
    if !leaf_surface {
        surface.check_evaluation_copy_depth(1)?;
    }
    let eval_point = |t: f64| -> Result<Option<Point3>> {
        let p = match trim.evaluate_point(k, t) {
            Ok(p) => p,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        match surface.evaluate_point(k, crate::geom::vector2d::Point2::new(p.x, p.y)) {
            Ok(pt) => Ok(Some(pt)),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    let Some(mut last) = eval_point(interval.min())? else {
        return Ok(UNDEF_DOUBLE);
    };
    let mut length = 0.0;
    for ii in 1..=5_usize {
        let param = if ii < 5 {
            interval.evaluate(ii as f64 / 5.0)
        } else {
            interval.max()
        };
        let Some(curr) = eval_point(param)? else {
            return Ok(UNDEF_DOUBLE);
        };
        length += curr.distance(last);
        last = curr;
    }
    Ok(length)
}

/// The UV trim checks of `SmEdgeuse::AssertValid` (tests 11, 6, 7, 25, 26) for an edge
/// use holding a UV trim curve.
fn uv_trim_checks(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    eu: EdgeuseId,
    geo: bool,
) -> Result<bool> {
    const C: i64 = class::EDGEUSE;
    let this = EntityRef::Edgeuse(eu);
    let mut rtn = true;
    let need = cx.rep.need(0);

    // get connected surface and its closed/open state in U and V directions (cached per face)
    let face = eu1::face(b, eu)?;
    let (domain, closed_u, closed_v) = match face {
        Some(f) => cx
            .face_surfaces
            .get_or_compute(k, b, f)?
            .unwrap_or_else(|| (Extent2d::new(), false, false)),
        None => (Extent2d::new(), false, false),
    };
    let e = b.edgeuse(eu)?.edge;
    let trim = super::super::required(b.edgeuse(eu)?.uv_trim_curve.as_ref())?;
    let uv_ivl = trim.natural_interval();
    let edge_ivl = match e {
        Some(e) => b.edge(e)?.interval,
        None => uv_ivl,
    };
    let ec_ivl = match e.and_then(|e| b.edges().get(e).and_then(|x| x.curve.as_ref())) {
        Some(c) => c.natural_interval(),
        None => uv_ivl,
    };
    let surface = match face {
        Some(f) => b.face(f)?.surface.as_ref(),
        None => None,
    };
    let tol_3d = match (e, face) {
        (Some(e), _) => b.edge(e)?.tolerance,
        (None, Some(f)) => b.face(f)?.tolerance,
        (None, None) => match eu1::brep(b, eu)? {
            Some(x) => x.tolerance(),
            None => ZONE_TOL_3D / 10.0,
        },
    };

    // UVTrimCurve->Owner pointer must equal this Edgeuse pointer
    let check = trim.owner() == Some((cx.keys)(this));
    if check && geo {
        let s = super::super::required(surface)?;
        // On a procedural surface with a certified net (|S - N| <= bound), prove the
        // 5-segment polyline length on S is >= tol_3d directly on N without cloning the
        // procedural supports or evaluating S.
        let certified_ok = if k.memoize_curve_caches {
            if let Some(bound) = crate::heal::gap::certified_net_bound(k, s) {
                let dom = domain;
                let mut pts = [Point3::UNDEF; 6];
                let mut valid = true;
                for (ii, slot) in pts.iter_mut().enumerate() {
                    let param = if ii == 0 {
                        edge_ivl.min()
                    } else if ii < 5 {
                        edge_ivl.evaluate(ii as f64 / 5.0)
                    } else {
                        edge_ivl.max()
                    };
                    let Some(p_uv) = crate::error::ignored(trim.evaluate_point(k, param))? else {
                        valid = false;
                        break;
                    };
                    let uv_pt = crate::geom::vector2d::Point2::new(p_uv.x, p_uv.y);
                    if !dom.contains_point(uv_pt, 0.0) {
                        valid = false;
                        break;
                    }
                    let Some(p) = crate::error::ignored(
                        crate::surface::procedural_blend::NetScope::with_net(k, || {
                            s.evaluate_point(k, uv_pt)
                        }),
                    )?
                    else {
                        valid = false;
                        break;
                    };
                    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
                        valid = false;
                        break;
                    }
                    *slot = p;
                }
                if valid {
                    use crate::geom::certified::{
                        distance, gamma, next_down, next_up, UNDERFLOW_ROOT,
                    };
                    let mut lower = 0.0_f64;
                    let mut sound = true;
                    let two_bound = next_up(2.0 * bound);
                    for pair in pts.windows(2) {
                        let &[a, b] = pair else {
                            continue;
                        };
                        let d = distance(a, b);
                        let d_err = next_up(next_up(gamma(6) * d.value) + UNDERFLOW_ROOT);
                        let d_lo = next_down(d.value - d_err);
                        let seg_lo = next_down(d_lo - two_bound);
                        if !seg_lo.is_finite() {
                            sound = false;
                            break;
                        }
                        lower = next_down(lower + seg_lo.max(0.0)).max(0.0);
                    }
                    sound && lower.is_finite() && lower >= tol_3d
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if certified_ok {
            // 11: UVTrimCurve cannot have zero length
            rtn &= cx.rep.this_value(b, C, this, 11, true, tol_3d, || tol_3d)?;
        } else {
            let length = uv_trim_approx_length_on_surface(k, trim, s, &edge_ivl)?;
            // 11: UVTrimCurve cannot have zero length
            let ok = !need || length >= tol_3d;
            rtn &= cx.rep.this_value(b, C, this, 11, ok, tol_3d, || length)?;
        }
    }

    // 6
    rtn &= cx.rep.this_bool(b, C, this, 6, !need || check)?;

    // 7: see if the UVTrimCurve jumps across a periodic boundary inappropriately
    let ok = !need || !geo || {
        let trim = super::super::required(b.edgeuse(eu)?.uv_trim_curve.as_ref())?;
        seams::assert_no_periodic_jump(k, trim, closed_u, closed_v, &domain)?
    };
    rtn &= cx.rep.this_bool(b, C, this, 7, ok)?;

    // Check UVTrimCurve parameterization. Should be equal to Edge interval and
    // contained by Curve interval
    let zero_min = 100.0 * ec_ivl.min().scaled_zero();
    let zero_max = 100.0 * ec_ivl.max().scaled_zero();
    let equality = !((uv_ivl.min() - edge_ivl.min()).abs() > zero_min
        || (uv_ivl.max() - edge_ivl.max()).abs() > zero_max);
    let containment =
        !(uv_ivl.min() < ec_ivl.min() - zero_min || uv_ivl.max() > ec_ivl.max() + zero_max);
    rtn &= cx.rep.this_bool(b, C, this, 25, !need || equality)?;
    rtn &= cx.rep.this_bool(b, C, this, 26, !need || containment)?;
    Ok(rtn)
}

/// Whether edge use `eu`'s geometric tests run: its edge's neighbourhood has not passed
/// them on a body before ([`crate::geom::check_memo`]).
fn edgeuse_geometry_due(k: &Kernel, b: &Brep, eu: EdgeuseId) -> Result<bool> {
    Ok(match b.edgeuse(eu)?.edge {
        Some(e) => !crate::geom::check_memo::edge_clean(k, e),
        None => true,
    })
}

/// `SmEdgeuse::AssertValid(SM_NO_WALK)`.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn edgeuse(
    k: &mut Kernel,
    b: &mut Brep,
    cx: &mut Cx<'_>,
    eu: EdgeuseId,
    binormals: &mut Binormals,
    parent_edge: Option<EdgeId>,
    parent_ends: &mut Option<EdgeEnds>,
    trim_pre: Option<(bool, Option<AssertArray>)>,
) -> Result<bool> {
    const C: i64 = class::EDGEUSE;
    let this = EntityRef::Edgeuse(eu);
    let mut rtn = true;

    // call the base class AssertValid
    if cx.bases() {
        rtn &= base::topology(b, cx, this)?;
    }
    let need = cx.rep.need(0);
    // not upstream: the geometric tests of a use of an edge whose neighbourhood passed
    // them on a body before are skipped ([`crate::geom::check_memo`])
    let geo = edgeuse_geometry_due(k, b, eu)?;

    // Edgeuse and the objects it attaches to need to share common contexts
    let record = b.edgeuse(eu)?;
    let owner = record.owner;
    let has_owner = matches!(
        owner,
        EdgeuseOwner::Loopuse(Some(_)) | EdgeuseOwner::Shell(Some(_))
    );
    let (ccw, cw, vu) = (record.ccw, record.cw, record.vertexuse);
    let has_trim = record.uv_trim_curve.is_some();
    if has_owner {
        rtn &= cx.rep.this_bool(b, C, this, 0, true)?;
    }
    if ccw.is_some() {
        rtn &= cx.rep.this_bool(b, C, this, 1, true)?;
    }
    if cw.is_some() {
        rtn &= cx.rep.this_bool(b, C, this, 2, true)?;
    }
    if vu.is_some() {
        rtn &= cx.rep.this_bool(b, C, this, 3, true)?;
    }
    if has_trim {
        rtn &= cx.rep.this_bool(b, C, this, 4, true)?;
    }

    // m_tEdgeuseType and m_pSorLU have consistent types (intrinsic: one enum)
    if has_owner {
        rtn &= cx.rep.this_bool(b, C, this, 5, true)?;
    }

    // for edgeuses with UVTrimCurves on closed surfaces
    if has_trim {
        rtn &= uv_trim_checks(k, b, cx, eu, geo)?;
    }

    // 17: Edgeuse type is SmLoopuse_TYPE only when m_pSorLU points to a Loopuse
    let is_loop = eu1::is_loop_edgeuse(b, eu)?;
    let owner_loopuse = match owner {
        EdgeuseOwner::Loopuse(lu) => lu,
        _ => None,
    };
    rtn &= cx
        .rep
        .this_bool(b, C, this, 17, !need || !is_loop || owner_loopuse.is_some())?;

    // 14: Edgeuse->GetLoopuse() obj contains this Edgeuse
    if let (true, Some(lu)) = (is_loop, owner_loopuse) {
        let has = in_loopuse(b, cx, lu, eu)?;
        rtn &= cx.rep.this_bool(b, C, this, 14, !need || has)?;
    }

    // 18: Edgeuse type is SmShell_TYPE only when m_pSorLU points to a Shell
    let is_shell = eu1::is_shell_edgeuse(b, eu)?;
    let owner_shell = match owner {
        EdgeuseOwner::Shell(s) => s,
        _ => None,
    };
    rtn &= cx
        .rep
        .this_bool(b, C, this, 18, !need || !is_shell || owner_shell.is_some())?;

    // 13: Edgeuse->GetShell() obj contains this Edgeuse
    if let (true, Some(s)) = (is_shell, owner_shell) {
        let has = if b.shell(s)?.is_wire_shell() {
            let e = b.edgeuse(eu)?.edge;
            in_wire_shell(k, b, cx, s, e)?
        } else {
            // an edgeuse of a wire edge attached to a FaceuseShell has no back pointer
            b.shell(s)?.is_faceuse_shell()
        };
        rtn &= cx.rep.this_bool(b, C, this, 13, !need || has)?;
    }

    // 14: Edgeuse->m_pCCW->m_pCW == Edgeuse
    let ok = !need
        || match ccw {
            None => true,
            Some(x) => b.edgeuse(x)?.cw == Some(eu),
        };
    rtn &= cx.rep.this_bool(b, C, this, 14, ok)?;

    // 15: Edgeuse->m_pCW->m_pCCW == Edgeuse
    let ok = !need
        || match cw {
            None => true,
            Some(x) => b.edgeuse(x)?.ccw == Some(eu),
        };
    rtn &= cx.rep.this_bool(b, C, this, 15, ok)?;

    // 16: Edgeuse->m_pVU is an edge vertexuse of this Edgeuse
    let ok = !need
        || match vu {
            None => true,
            Some(x) => tvu::is_edge_vertexuse(b, x)? && tvu::edgeuse(b, x)? == Some(eu),
        };
    rtn &= cx.rep.this_bool(b, C, this, 16, ok)?;

    // 19: loop neighbour connection made through a single vertex
    let ok = !need || test19(b, eu, vu, cw)?;
    rtn &= cx.rep.this_bool(b, C, this, 19, ok)?;

    // for SmLoopuse_TYPE edgeuses make sure of radial ordering
    if is_loop {
        let e = super::super::required(b.edgeuse(eu)?.edge)?;
        let extent = b.edge(e)?.interval;
        if tedge::is_manifold(b, e)? || tedge::is_spine(b, e)? {
            let radial = eu1::radial(b, eu)?;
            let mate = eu1::mate(b, eu)?;

            // SAME-oriented edgeuses own the mate/radial pair tests
            if eu1::orientation(b, eu)? == OrientType::Same {
                let shell = eu1::shell(b, eu)?;
                let orient = eu1::orientation(b, eu)?;
                // 8: radial pair has consistent shell membership
                let ok = !need
                    || match radial {
                        Some(r) => shell == eu1::shell(b, r)?,
                        None => false,
                    };
                rtn &= cx.rep.this_bool(b, C, this, 8, ok)?;
                // 22: mate pair has consistent face membership
                let ok = !need
                    || match mate {
                        Some(m) => eu1::face(b, eu)? == eu1::face(b, m)?,
                        None => false,
                    };
                rtn &= cx.rep.this_bool(b, C, this, 22, ok)?;
                // 23, 24: Edge->Edgeuse List Orientation order alternates
                let ok = !need
                    || match radial {
                        Some(r) => orient != eu1::orientation(b, r)?,
                        None => false,
                    };
                rtn &= cx.rep.this_bool(b, C, this, 23, ok)?;
                let ok = !need
                    || match mate {
                        Some(m) => orient != eu1::orientation(b, m)?,
                        None => false,
                    };
                rtn &= cx.rep.this_bool(b, C, this, 24, ok)?;

                if let (Some(r), Some(_), true) = (radial, mate, geo) {
                    let t = extent.evaluate(0.456);
                    let target = binormals.eval(k, b, eu, t)?;
                    let radial_eval = binormals.eval(k, b, r, t)?;

                    let dot = target.face_normal.dot(radial_eval.face_normal);
                    let triple = target
                        .binormal
                        .cross(radial_eval.binormal)
                        .dot(target.face_normal.cross(radial_eval.face_normal));

                    // When both test 9 (`dot > -EFF_ZERO`) and test 10 (`triple < EFF_ZERO`)
                    // pass unconditionally, `tangent_sector` cannot change either verdict
                    // (skipping the 2..10 extra `evaluate_binormal` calls in `is_tangent_sector`
                    // under `memoize_curve_caches`, which never creates trims with ok_to_make=false).
                    let both_pass = !need || (dot > -EFF_ZERO && triple < EFF_ZERO);
                    let tangent_sector = if k.memoize_curve_caches && both_pass {
                        false
                    } else {
                        // tangent sector orientation consistency (no new UV trim curves)
                        crate::topology::edgeuse::p2::is_tangent_sector(
                            k, b, eu, 5.0, false, false,
                        )?
                    };

                    // 9: in a TangentSector both Faceuse Normals point the same way
                    let ok = !need || !tangent_sector || dot > -EFF_ZERO;
                    rtn &= cx.rep.this_value(b, C, this, 9, ok, EFF_ZERO, || dot)?;

                    // 10: in a nonTangentSector both Faceuse Normals point into the sector
                    let ok = !need || tangent_sector || triple < EFF_ZERO;
                    rtn &= cx.rep.this_value(b, C, this, 10, ok, EFF_ZERO, || triple)?;

                    // 27: consistent binormal location
                    let ok =
                        !need || target.point.distance(radial_eval.point) < tedge::tolerance(b, e)?;
                    rtn &= cx.rep.this_bool(b, C, this, 27, ok)?;
                }
            }
        }
    }

    // when Edgeuse has a UVTrimCurve - Check that it's valid
    if has_trim && geo {
        if let Some((ok, arr)) = trim_pre {
            // (the NURB the check of the trim builds, built here as the walk builds it)
            give_trim_nurb(k, b, eu, cx.rep.level)?;
            if let (Some(dst), Some(src)) = (cx.rep.array.as_deref_mut(), arr) {
                for report in src.reports() {
                    dst.add_unique_delete_duplicate(report.clone());
                }
            }
            rtn &= ok;
        } else {
            let level = cx.rep.level;
            // Ensure any missing NURB on the trim curve first (only taking a mutable borrow
            // when a NURB must be materialized so read-only checks do not bump write stamps),
            // then borrow both the curve and the face's surface immutably without cloning.
            give_trim_nurb(k, b, eu, level)?;
            // not upstream (WR-668): compute `edge_ends` lazily only when this trim can read it.
            let needs_ends = b
                .edgeuse(eu)?
                .uv_trim_curve
                .as_ref()
                .is_some_and(curve_may_read_edge_ends);
            let eu_edge = if needs_ends { eu1::edge(b, eu)? } else { None };
            let computed_ends = match eu_edge {
                Some(e) if parent_edge == Some(e) => {
                    if parent_ends.is_none() {
                        *parent_ends = Some(edge_ends(k, b, e)?);
                    }
                    None
                }
                Some(e) => Some(edge_ends(k, b, e)?),
                None => None,
            };
            // not in the fork (tangency-labs/solidcraft#38974): a B-spline trim that cannot read
            // the zero-speed ends still reads a plane-cylinder section's radius
            let section = match b.edgeuse(eu)?.uv_trim_curve.as_ref() {
                Some(c) if !needs_ends && curve_may_read_section(c) => match eu1::edge(b, eu)? {
                    Some(e) => section_ends(b, e)?,
                    None => None,
                },
                _ => None,
            };
            let ends = match eu_edge {
                Some(e) if parent_edge == Some(e) => parent_ends.as_ref(),
                Some(_) => computed_ends.as_ref(),
                None => section.as_ref(),
            };
            // not upstream (WR-560): the trim is measured on its face's surface
            // (`GetEdgeuse()->GetFace()->GetSurface()`)
            let trim_surface = match eu1::face(b, eu)? {
                Some(f) => b.face(f)?.surface.as_ref(),
                None => None,
            };
            let list = cx.rep.array.as_deref_mut();
            if let Some(c) = b.edgeuse(eu)?.uv_trim_curve.as_ref() {
                rtn &= curve_readonly(
                    k,
                    c,
                    list,
                    level,
                    super::uv_trim_reporter(eu),
                    geometry_key(20005, eu.index()),
                    trim_surface,
                    ends,
                )?;
            }
        }
    }

    // 20: The Control Polygon turns to follow a singular surface boundary
    let dog_leg = geo && seams::has_dog_leg_near_pole(k, b, eu)?;
    rtn &= cx.rep.this_bool(b, C, this, 20, !need || !dog_leg)?;

    // all done
    Ok(rtn)
}

/// The predicate of Edgeuse test 19: the loop neighbour connection is made through a
/// single vertex (or one of its preconditions does not hold).
fn test19(
    b: &Brep,
    eu: EdgeuseId,
    vu: Option<crate::topology::VertexuseId>,
    cw: Option<EdgeuseId>,
) -> Result<bool> {
    let Some(vu) = vu else { return Ok(true) };
    let Some(v) = tvu::vertex(b, vu)? else {
        return Ok(true);
    };
    let e = super::super::required(b.edgeuse(eu)?.edge)?;
    if eu1::edge_is_lamina(b, e)? {
        return Ok(true);
    }
    let Some(cw) = cw else { return Ok(true) };
    let Some(cw_mate) = eu1::mate(b, cw)? else {
        return Ok(true);
    };
    let Some(cw_mate_edge) = b.edgeuse(cw_mate)?.edge else {
        return Ok(true);
    };
    let Some(cw_mate_vu) = eu1::vertexuse(b, cw_mate)? else {
        return Ok(true);
    };
    let Some(cw_mate_v) = tvu::vertex(b, cw_mate_vu)? else {
        return Ok(true);
    };
    if eu1::edge_is_lamina(b, cw_mate_edge)? {
        return Ok(true);
    }
    Ok(v == cw_mate_v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::api_brep::boolean_difference;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    /// The edges whose faces are tangent at both ends ([`edge_ends`], WR-668).
    fn tangent_edges(k: &Kernel, b: &Brep) -> (usize, usize) {
        let ids: Vec<EdgeId> = b.edges().ids().collect();
        let mut tangent = 0;
        for &e in &ids {
            let ends = edge_ends(k, b, e).unwrap();
            let [s, t] = &ends.faces_tangent;
            if *s.as_ref().unwrap() && *t.as_ref().unwrap() {
                tangent += 1;
            }
        }
        (tangent, ids.len())
    }

    /// WR-668's edge context: a box's faces meet at right angles at every edge end;
    /// a box minus a cylinder resting on its face x = 20 (WR-540's shape) keeps the
    /// tangency as an edge whose faces (the plane's and the cylinder's) are tangent
    /// at both ends.
    #[test]
    fn wr_668_edge_ends_read_the_faces_tangency() {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(20.0, 5.0, 5.0), 15.0, 15.0, 27.5).unwrap();
        assert_eq!(tangent_edges(&k, &block), (0, 12));
        let block = create_box(&mut k, Point3::new(20.0, 5.0, 5.0), 15.0, 15.0, 27.5).unwrap();
        let pin = create_cylinder(&mut k, Point3::new(25.0, 12.5, 22.5), 5.0, 25.0).unwrap();
        let cut = boolean_difference(&mut k, block, pin).unwrap();
        let (tangent, _) = tangent_edges(&k, &cut);
        assert!(tangent >= 1, "{tangent}");
    }

    /// The edges' curve checks worked out beside each other write nothing to the B-rep: a line
    /// the walk gives a NURB is checked on a copy, so a walk stopped (by a failure or a cancel)
    /// before a later edge leaves that edge as a walk on one thread leaves it; and a cancelled
    /// precompute stops with nothing written (F13, F30, F58).
    #[test]
    fn edge_precompute_writes_nothing_to_the_brep() {
        let mut k = Kernel::default();
        if crate::beside::declines(&k) {
            return;
        }
        let b = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        let edges = b.edge_list().to_vec();
        let lacking = |b: &Brep| {
            edges
                .iter()
                .filter(|&&e| {
                    b.edge(e).unwrap().curve.as_ref().is_some_and(
                        |c| matches!(c.kind(), CurveKind::Line(x) if x.base().nurb.is_none()),
                    )
                })
                .count()
        };
        let before = (b.write_stamps(), lacking(&b));
        let made = precompute_edges_readonly(&mut k, &b, &edges, 2, true).unwrap();
        assert_eq!((b.write_stamps(), lacking(&b)), before);
        drop(made);
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.cancel = Some(token);
        // (the kept pool may be busy with another test's call: then nothing is worked out)
        match precompute_edges_readonly(&mut k, &b, &edges, 2, true) {
            Err(err) => assert!(err.is_cancelled(), "{err:?}"),
            Ok(made) => assert!(made.is_empty(), "{} edges worked out", made.len()),
        }
        assert_eq!((b.write_stamps(), lacking(&b)), before);
    }

    /// [`edge`] of edge `e` on a copy of `b` at level 2 with `pre` precomputed: its result and
    /// its reports, as text.
    fn edge_checked(
        k: &mut Kernel,
        b: &Brep,
        e: EdgeId,
        pre: Option<Result<EdgeCurvesPrecomputed>>,
    ) -> (String, Vec<String>) {
        let mut b = b.clone_standing_for_self().unwrap();
        let keys = |x: EntityRef| {
            crate::topology::owner_identity_of(crate::topology::NamingScheme::Notify, None, x)
        };
        let index = base::Index::new(&b);
        let given = BTreeSet::new();
        let mut reports = AssertArray::new();
        let got = {
            let mut cx = Cx {
                rep: super::super::Rep {
                    array: Some(&mut reports),
                    level: 2,
                    stitched: false,
                },
                keys: &keys,
                given: &given,
                index,
                edge_sets: EdgeSets::default(),
                net_gaps: super::super::NetGapCache::default(),
                face_surfaces: super::super::FaceSurfaceCache::default(),
            };
            format!("{:?}", edge(k, &mut b, &mut cx, e, pre))
        };
        let lines = reports.reports().iter().map(|r| format!("{r:?}")).collect();
        (got, lines)
    }

    /// An edge whose precomputed check failed is checked by the walk itself (F14): the same
    /// result and reports as with nothing precomputed, not the failure ahead of the reports a
    /// walk on one thread writes before it.
    #[test]
    fn a_precomputed_edge_failure_is_left_to_the_walk() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        for &e in b.edge_list() {
            let want = edge_checked(&mut k, &b, e, None);
            let failed = Err(crate::SolidError::invalid_input(
                "test",
                "a trim check failed",
            ));
            assert_eq!(edge_checked(&mut k, &b, e, Some(failed)), want, "{e:?}");
        }
    }

    /// A use listed under an edge but linked to another edge is not precomputed with the
    /// listing edge's ends (F31, F95): the walk's edge use check reads the ends of the use's own
    /// edge, so that trim is left to it; the edge's own uses are precomputed.
    #[test]
    fn a_foreign_use_is_left_to_the_walk() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0).unwrap();
        let edges = b.edge_list().to_vec();
        let owned = |b: &Brep, e: EdgeId| -> Vec<EdgeuseId> {
            b.edge(e)
                .unwrap()
                .edgeuses
                .iter()
                .copied()
                .filter(|&eu| b.edgeuse(eu).unwrap().uv_trim_curve.is_some())
                .collect()
        };
        let a = edges[0];
        let foreign = edges[1..]
            .iter()
            .find_map(|&e| owned(&b, e).first().copied())
            .expect("a use holding its trim");
        let own = owned(&b, a);
        assert!(!own.is_empty());
        b.edge_mut(a).unwrap().edgeuses.push(foreign);
        let pre = precompute_edge(&k, &b, a, 2, true).unwrap();
        assert!(!pre.trims.contains_key(&foreign));
        for eu in own {
            assert!(pre.trims.contains_key(&eu), "{eu:?}");
        }
    }

    /// A box less a cylinder that leans 4.2e-5 off its bottom face and reaches past it by 0.00005
    /// (tangency-labs/solidcraft#38974): the section ends in a hairpin of radius 3.2e-4, below the
    /// tolerance, which only the plane and the cylinder together allow. The checks worked out
    /// beside each other read that radius as the walk does: every edge gets the same result and
    /// the same reports, and those of the hairpin are clean.
    #[test]
    fn a_grazing_sections_radius_is_read_beside_the_walk_too() {
        let mut k = Kernel::default();
        let (r, lean) = (7.55, 4.1787e-5);
        let block = create_box(&mut k, Point3::new(-2.4, -10.0, 0.0), 4.8, 20.0, 20.0).unwrap();
        let axis = crate::math::Vec3::new(1.0, 0.0, lean) * (1.0 / (1.0 + lean * lean).sqrt());
        let across = crate::math::Vec3::new(0.0, 1.0, 0.0);
        let base = Point3::new(-16.0, 0.0, r - 5e-5 - 16.0 * lean);
        let frame =
            crate::geom::axis2_placement::Axis2Placement::new(base, across, axis.cross(across));
        let drill = crate::primitive::api_primitives::create_cylinder_on(&mut k, &frame, r, 32.0);
        let cut = boolean_difference(&mut k, block, drill.unwrap()).unwrap();
        let hairpins: Vec<EdgeId> = (cut.edge_list().iter().copied())
            .filter(|&e| section_radius(&cut, e).unwrap().is_some_and(|x| x < 1e-3))
            .collect();
        assert!(!hairpins.is_empty(), "the cylinder does not graze the face");
        for &e in cut.edge_list() {
            let want = edge_checked(&mut k, &cut, e, None);
            let made = precompute_edge(&k, &cut, e, 2, true);
            assert_eq!(edge_checked(&mut k, &cut, e, Some(made)), want, "{e:?}");
            if hairpins.contains(&e) {
                assert_eq!(want, ("Ok(true)".to_string(), Vec::new()), "{e:?}");
            }
        }
    }

    /// The bodies of [`kept_binormals_are_the_evaluated_ones`]: a box, a cylinder, a box
    /// less a cylinder resting on its face (WR-540's tangent edges) and a vendored filleted
    /// boss, the same each call.
    fn binormal_bodies(k: &mut Kernel) -> Vec<Brep> {
        let corner = Point3::new(20.0, 5.0, 5.0);
        let mut out = vec![create_box(k, corner, 15.0, 15.0, 27.5).unwrap()];
        out.push(create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 1.5, 4.0).unwrap());
        let cut = create_box(k, corner, 15.0, 15.0, 27.5).unwrap();
        let pin = create_cylinder(k, Point3::new(25.0, 12.5, 22.5), 5.0, 25.0).unwrap();
        out.push(boolean_difference(k, cut, pin).unwrap());
        out.push(filleted_boss(k));
        out
    }

    /// The vendored `tests/data/issue_2621_solidcraft_m10_filleted_boss.smb`: a boss with
    /// a filleted rim.
    fn filleted_boss(k: &mut Kernel) -> Brep {
        use crate::geom::attribute::AttributeStore;
        use crate::topology::api_files::read_brep_from_file;
        use crate::topology::brep::p10::TopologyEnv;
        use crate::topology::topology::NotifyRecords;
        let bytes = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../solidcore/tests/data/issue_2621_solidcraft_m10_filleted_boss.smb"
        ));
        let fresh = Brep::new();
        let mut store = AttributeStore::new();
        let mut records = NotifyRecords::new();
        let key_of = |e| fresh.owner_identity(e);
        let mut env = TopologyEnv {
            all_attributes: &[],
            attributes: &mut store,
            key_of: &key_of,
            records: &mut records,
            next_key: 1 << 50,
        };
        let mut b = read_brep_from_file(k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
        b.refresh_cached_topology();
        b
    }

    /// The full check of [`binormal_bodies`] reports what it reported before the edge
    /// check kept its binormals: no failure line on any of them.
    #[test]
    fn binormal_bodies_check_as_before() {
        use crate::topology::brep::validation::{check_brep_full, CheckLevel, ValidityScope};
        let mut k = Kernel::default();
        for (i, mut b) in binormal_bodies(&mut k).into_iter().enumerate() {
            let check =
                check_brep_full(&mut k, &mut b, CheckLevel::Level2, ValidityScope::Body).unwrap();
            assert_eq!(check.lines(), Vec::<String>::new(), "body {i}");
        }
    }

    /// Where the walk's step into a face round WR-540's tangent edge can't be taken, its
    /// direction is read from the face's exact bend ([`bent_direction`]). Box
    /// (20, 5, 5)-(35, 20, 32.5) less a z cylinder about (25, 12.5) of radius r = 5: the box
    /// faces are planes, which do not bend, so they give no bent direction (bend 0 goes to the
    /// point step); the cylinder bends 1/r about every line edge on it
    /// (and not about the circles, along its rulings). Stepping s = 0.1 along a ray tangent to
    /// the circle and dropping the point radially onto it lands at angle atan(s/r) round the
    /// axis, so the chord from the edge point turns by atan(s/r)/2 = s/(2r) - (s/r)^3/6 + ...
    /// from the ray, while the second-order reading turns by s/(2r): they differ by
    /// (s/r)^3/6 = 1.3e-6 rad, and the test allows 2e-6. Every use reads one of the two, and
    /// the line edges on the cylinder (the tangency among them) read the turning one, whose
    /// cross product with the ray has length sin(s/(2r)).
    #[test]
    fn wr_540_step_reads_the_exact_bend() {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(20.0, 5.0, 5.0), 15.0, 15.0, 27.5).unwrap();
        let pin = create_cylinder(&mut k, Point3::new(25.0, 12.5, 22.5), 5.0, 25.0).unwrap();
        let mut b = boolean_difference(&mut k, block, pin).unwrap();
        let (r, s) = (5.0, 0.1);
        let axis = |p: Point3| Point3::new(25.0, 12.5, p.z);
        let options = BinormalOptions::default();
        let mut turning = 0;
        for eu in b.edgeuses().ids().collect::<Vec<_>>() {
            if !eu1::is_loop_edgeuse(&b, eu).unwrap() {
                continue;
            }
            let e = b.edgeuse(eu).unwrap().edge.unwrap();
            let t = b.edge(e).unwrap().interval.evaluate(0.456);
            let eval = evaluate_binormal(&k, &mut b, eu, t, true, &options).unwrap();
            let Some(dir) = bent_direction(&k, &b, eu, &eval, s).unwrap() else {
                continue;
            };
            let ray = eval.binormal.unitize().unwrap();
            if (dir - ray).length() <= 1e-15 {
                continue;
            }
            // the cylinder, about a line edge: the stepped point dropped onto it
            let p = eval.point;
            let out = p + s * ray - axis(p);
            let landed = axis(p) + out * (r / out.length());
            let chord = (landed - p).unitize().unwrap();
            let off = dir.cross(chord).length();
            assert!(off <= 2e-6, "use {eu:?}: {off}");
            let turn = dir.cross(ray).length();
            assert!(
                (turn - det::sin(s / (2.0 * r))).abs() <= 1e-12,
                "use {eu:?}: {turn}"
            );
            turning += 1;
        }
        assert!(turning >= 2, "{turning}");
    }

    /// [`Binormals`] gives back, bit for bit, what `evaluate_binormal` returns on the same
    /// body never asked before; the second asking of every loop edge use is a kept value,
    /// and a write to the B-rep drops every kept value.
    #[test]
    fn kept_binormals_are_the_evaluated_ones() {
        let mut k = Kernel::default();
        let mut bodies = binormal_bodies(&mut k);
        let fresh = binormal_bodies(&mut k);
        let options = BinormalOptions::default();
        for (b, mut fresh) in bodies.iter_mut().zip(fresh) {
            let mut memo = Binormals::default();
            let mut uses = Vec::new();
            for eu in b.edgeuses().ids().collect::<Vec<_>>() {
                if !eu1::is_loop_edgeuse(b, eu).unwrap() {
                    continue;
                }
                let e = b.edgeuse(eu).unwrap().edge.unwrap();
                uses.push((eu, b.edge(e).unwrap().interval.evaluate(0.456)));
            }
            assert!(!uses.is_empty());
            for round in 0..2 {
                for &(eu, t) in &uses {
                    let got = memo.eval(&k, b, eu, t);
                    let want = evaluate_binormal(&k, &mut fresh, eu, t, true, &options);
                    assert_eq!(format!("{got:?}"), format!("{want:?}"), "round {round}");
                    let bits = |v: crate::math::Vec3| [v.x, v.y, v.z].map(f64::to_bits);
                    let (got, want) = (got.unwrap(), want.unwrap());
                    assert_eq!(bits(got.binormal), bits(want.binormal));
                    assert_eq!(bits(got.tangent), bits(want.tangent));
                    assert_eq!(bits(got.face_normal), bits(want.face_normal));
                    assert_eq!(bits(got.point), bits(want.point));
                }
            }
            // the first evaluation on a face can build its surface's cache (a write), so
            // only the second round is all kept values
            assert_eq!(memo.kept.len(), uses.len());
            let (eu, t) = uses[0];
            b.edgeuse_mut(eu).unwrap();
            memo.eval(&k, b, eu, t).unwrap();
            assert_eq!(memo.kept.len(), 1, "a write kept the old values");
        }
    }
}
