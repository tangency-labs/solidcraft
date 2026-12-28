//! Linear and rotational primitive sweep control.
//!
//! Upstream: `source/SMLib/src/SmPrimitiveCreation.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`PrimitiveCreation::create_repeated_linear_sweep`] | seven-argument `CreateLinearSweep` |
//! | [`PrimitiveCreation::create_rotational_sweep`] | full `CreateRotationalSweep` |
//! | [`PrimitiveCreation::create_partial_rotational_sweep`] | partial `CreateRotationalSweep` |
//! | [`split_curves_on_axis`] | fork-only `sm_SplitCurvesOnAxis` (WR-590) |
//!
//! Deviations: typed services and owned curve slots replace pointers; null curve
//! dereferences become errors. The existing sweep engine bounds repetitions to
//! 4096; the repeated linear sweep checks that bound before its end cap, which moves
//! the profile once per repetition. No additional recursion. Unavailable calls retain
//! their full caller tails.
//! Deviation (owner report 2026-11-28): the profile is split as upstream splits it except at
//! a smooth joint (G1 or better) between two polynomial pieces, neither straight
//! (`joined_free_form`; rational pieces, arcs among them, keep upstream's cuts): a profile of many Hermite pieces sweeps one smooth wall, not a
//! face per piece, and lines and arcs still sweep into planes and cylinders. Curve sweeps
//! along a path (`split_profiles` in `geometry`) keep upstream's split.
//! Not upstream (#22184): the profile's split at its discontinuities also cuts a
//! B-spline piece exactly where it turns too sharply for the result's check
//! (`BSplineCurve::split_sharp_turns`), so each edge passes it with the same geometry.
//! Not upstream (WR-409, tangency-labs/solidcore#1113): a profile that bounds no planar
//! face becomes wires joined where its curves meet (`join_profile_wire_ends`).
//! Not upstream (WR-442, tangency-labs/solidcore#478): after a full turn's
//! stitch, a closed shell inside another becomes that solid's cavity.
//! Not upstream (WR-448, tangency-labs/solidcore#545; SolidCraft change,
//! tangency-labs/smlib 0b143f7): upstream makes analytic faces only for a one-curve
//! profile. Here a whole turn gives each curve its cylinder, cone, sphere or torus
//! ([`analytic_revolution`]) before falling back to the `SmSurfOfRevolution`, and a
//! partial turn's [`RotationalSweepGeometry`] does the same for each edge it sweeps.
//! There is no one-curve special case (`sm_CreateAnalyticRotationalSweep`), as fork
//! 9853e54 deletes it: a one-curve profile goes through the same per-curve rule, so a
//! whole circle's torus has its seam at the profile (#1491).
//! Not upstream (WR-590; SolidCraft change, tangency-labs/smlib e4f1377): a partial
//! turn first splits each
//! curve where it meets the axis inside itself ([`split_curves_on_axis`], the fork's
//! `sm_SplitCurvesOnAxis`), which `CheckCurveSweep` otherwise refuses
//! (`SM_SC_ROT_ON_CURVE`); a closed curve's last piece is joined back onto its first.
//! **Statuses pass on** (WR-662; SolidCraft change, tangency-labs/smlib c8f6a31): the
//! statuses upstream drops here are returned (`SER`).

use super::{construct::target, geometry::bspline_with_nurb, PrimitiveAccess};
use crate::curve::curve::Curve;
use crate::curve::curve::CurveKind;
use crate::curve::ellipse::Ellipse;
use crate::curve::line::Line;
use crate::error::primitive::PrimitiveFailure;
use crate::error::{ignore_status, ignored, EntityRef, Failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::geom_utility::{
    p1::{line_closest_point, line_point_distance},
    p2::ContinuityType,
};
use crate::geom::tol::{scaled_zero2, xsect_tol_3d_from_zones};
use crate::kernel::Kernel;
use crate::math::{det, max4, Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::nurbs::crv_basic::CONIC_ANGLE_TOL_DEG;
use crate::nurbs::math::{NOW, NOZ};
use crate::primitive::primitive_creation::p1::PrimitiveCreation;
use crate::surface::surf_of_revolution::p1::SurfOfRevolution;
use crate::surface::surface::Surface;
use crate::sweep::analytic_revolution::analytic_revolution;
use crate::sweep::rotational_sweep_geometry::{ends_on_axis, RotationalSweepGeometry};
use crate::sweep::topology_sweep::{
    engine::{check_sweep_repetitions, SweepTargets},
    geometry::SweepGeometry,
    SweepEntity, TopologySweep,
};
use crate::sweep::trans_sweep_geometry::TranslationalSweepGeometry;
use crate::topology::{BrepId, FaceId};
use cad_geom::interval::Ivl;
const OP: &str = "primitive::primitive_creation::p3::sweeps";
const OP_SPLIT_ON_AXIS: &str = "primitive::primitive_creation::p3::sweeps::split_curves_on_axis";

/// A profile curve that makes no wire edge ([`PrimitiveFailure::ProfileMakesNoWire`]),
/// keeping the wire's error as its cause; what `ignored` passes on (unported, cancelled,
/// a preparation the caller must do) passes on unchanged.
#[track_caller]
fn no_wire(e: SolidError) -> SolidError {
    if e.is_unported_or_cancelled() || matches!(e, SolidError::PreparationRequired { .. }) {
        e
    } else {
        Failure::new(OP, PrimitiveFailure::ProfileMakesNoWire)
            .caused_by(e)
            .into_error()
    }
}

/// Not upstream (#21672): a partial turn of `angle_deg` degrees whose size is below the
/// circle builder's [`CONIC_ANGLE_TOL_DEG`] is refused with
/// [`PrimitiveFailure::SweepAngleTooSmall`]. The builder makes such an arc a full turn,
/// so the sweep's rails and side faces would close up while its caps stay together. A
/// NaN angle passes on, to be refused where it is used.
fn refuse_vanishing_turn(angle_deg: f64) -> Result<()> {
    if angle_deg.abs() < CONIC_ANGLE_TOL_DEG {
        return Err(SolidError::primitive(
            OP,
            PrimitiveFailure::SweepAngleTooSmall {
                angle: angle_deg,
                minimum: CONIC_ANGLE_TOL_DEG,
            },
        ));
    }
    Ok(())
}

/// Not upstream (#32255): a partial plain revolve of `angle_deg` degrees that brings a straight
/// profile edge back within the intersection tolerance of where it started, along its whole
/// length, is refused with [`PrimitiveFailure::TurnClosesInsideTolerance`]. The edge's side face
/// would have its start and end boundaries within that tolerance from end to end, which the
/// surface check refuses as coincident at the seam (`assert_test_surface6`), whatever its edges
/// do. A point `d` from the axis comes back `2 d |sin(angle / 2)|` away. Along a straight edge in
/// the profile's plane the distance from the axis is largest at an end, so the edge comes back
/// within the tolerance where its farther end does. The tolerance is the check's own: the two
/// boundaries' zone tolerances summed, each the body's `tolerance`. An edge within `tolerance` of
/// the axis at both ends lies on it and makes no side face. Only an edge straight by its
/// definition is judged ([`straight_by_definition`]).
fn refuse_turn_closing_inside_tolerance(
    k: &Kernel,
    curves: &[Option<Curve>],
    axis_base: Point3,
    axis: Vec3,
    angle_deg: f64,
    tolerance: f64,
) -> Result<()> {
    let x_tol = xsect_tol_3d_from_zones(k, tolerance, tolerance);
    let mut nearest = f64::INFINITY;
    for curve in curves.iter().flatten() {
        if !straight_by_definition(k, curve)? {
            continue;
        }
        let ends = curve.ends(k)?;
        let (start, _) = line_point_distance(axis_base, axis, ends.start);
        let (end, _) = line_point_distance(axis_base, axis, ends.end);
        let farther = start.max(end);
        if farther >= tolerance {
            nearest = nearest.min(farther);
        }
    }
    let gap = 2.0 * nearest * det::sin(0.5 * angle_deg.to_radians()).abs();
    if gap.is_nan() || gap > x_tol {
        return Ok(());
    }
    let builds = turn_that_builds(nearest, x_tol, angle_deg).unwrap_or(360.0);
    Err(SolidError::primitive(
        OP,
        PrimitiveFailure::TurnClosesInsideTolerance {
            angle: angle_deg,
            distance: nearest,
            gap,
            tolerance: x_tol,
            builds: builds.copysign(angle_deg),
        },
    ))
}

/// Whether `curve` is a straight segment by its definition: a line, or a B-spline on two control
/// points a length apart, which runs along the segment between them whatever its weights.
///
/// # Errors
/// Those of the control point count and of [`Curve::is_linear`], exact for two control points.
fn straight_by_definition(k: &Kernel, curve: &Curve) -> Result<bool> {
    Ok(match curve.kind() {
        CurveKind::Line(_) => true,
        CurveKind::BSpline(_) => {
            curve.number_control_points()? == 2 && curve.is_linear(k, EFF_ZERO, false)?.linear
        }
        _ => false,
    })
}

/// The partial turn, in degrees on six decimals and on the side of a half turn `angle_deg` is
/// (its sign aside), nearest `angle_deg` at which a point `nearest` from the axis comes back
/// farther than `x_tol` from where it started: `2 nearest |sin(turn / 2)| > x_tol`. The turn's
/// distance from none (or from a whole turn) where it comes back exactly `x_tol` away is
/// `2 asin(x_tol / (2 nearest))`, rounded outward to six decimals; where that rounding lands on
/// the bound itself (the distance already on six decimals), the next six-decimal step outward is
/// taken, so the named turn builds. `None` when no partial turn does: a point at most half the
/// tolerance from the axis comes back at most `2 nearest`, the tolerance, even at a half turn.
fn turn_that_builds(nearest: f64, x_tol: f64, angle_deg: f64) -> Option<f64> {
    if nearest.is_nan() || nearest <= 0.5 * x_tol || !x_tol.is_finite() {
        return None;
    }
    let gap = |deg: f64| 2.0 * nearest * det::sin(0.5 * deg.to_radians()).abs();
    let delta = 2.0 * det::asin((0.5 * x_tol / nearest).min(1.0)).to_degrees();
    let near_whole = angle_deg.abs() % 360.0 > 180.0;
    let (mut micro, step) = if near_whole {
        (((360.0 - delta) * 1e6).floor(), -1.0)
    } else {
        ((delta * 1e6).ceil(), 1.0)
    };
    for _ in 0..4 {
        let deg = micro / 1e6;
        if deg <= 0.0 || deg >= 360.0 {
            return None;
        }
        if gap(deg) > x_tol {
            return Some(deg);
        }
        micro += step;
    }
    None
}

/// Flags shared by the repeated linear and partial rotational sweeps.
#[derive(Debug, Clone, Copy)]
pub struct RepeatedSweepOptions {
    /// Number of incremental sweeps, including zero as accepted upstream.
    pub repetitions: u64,
    /// Create end caps on the first and last profiles; capped sweeps require at least
    /// one repetition.
    pub cap_ends: bool,
    /// Split inputs at their C1 discontinuities, except smooth joints between free-form
    /// pieces (`joined_free_form`; default true).
    pub test_continuity: bool,
}
impl Default for RepeatedSweepOptions {
    fn default() -> Self {
        Self {
            repetitions: 1,
            cap_ends: false,
            test_continuity: true,
        }
    }
}

/// How far a piece of a profile may lie from its chord and still be straight
/// ([`joined_free_form`]): [`STRAIGHT_ULPS`] units in the last place of its largest coordinate
/// (at least 1), the rounding a line held in a spline carries, and never more than a thousandth
/// of `tol`, the body's tolerance.
///
/// # Errors
///
/// Those of reading the piece's control points.
fn straight_bound(piece: &BSplineCurve, tol: f64) -> Result<f64> {
    let size = piece.control_points()?.iter().fold(1.0_f64, |m, c| {
        let w = if c.w == NOW { 1.0 } else { c.w };
        let z = if c.z == NOZ { 0.0 } else { c.z };
        m.max((c.x / w).abs())
            .max((c.y / w).abs())
            .max((z / w).abs())
    });
    Ok((STRAIGHT_ULPS * f64::EPSILON * size).min(tol * 1e-3))
}

/// How far from its chord, in units in the last place of its largest coordinate, a profile
/// piece that is a line held in a spline lies: rounding, the allowance a joint knot's removal
/// has in a loft's section curves (`sweep::loft_sections::runs::REMOVAL`).
const STRAIGHT_ULPS: f64 = 128.0;

/// Not upstream (owner report 2026-11-28): `curve` cut where upstream cuts it
/// (`SubdivideAtDiscontinuity` at `SM_CT_C1`: every joint C1 or worse, also one that is C1 or
/// G1 without matching curvature), except where two free-form pieces meet smoothly: a joint
/// that is G1 or better between two polynomial pieces, neither of them straight (to a
/// thousandth of `tol`, the body's tolerance), is left whole. A rational piece (a circular arc, any conic) and a
/// straight one keep upstream's cuts. A face swept from a tangent-continuous curve is
/// smooth across such a joint, and a profile of hundreds of Hermite pieces (a fillet's rail,
/// read into a sketch) made a wall face per piece: hundreds of faces, a slow join, and rounds
/// refused along the rim. A joint next to a line or an arc is cut as before, so those pieces
/// still sweep into planes and cylinders, and a corner (C0 or worse) is always cut.
///
/// # Errors
///
/// Those of the subdivision, the continuity and line/arc tests and the trims.
fn joined_free_form(k: &Kernel, curve: &BSplineCurve, tol: f64) -> Result<Vec<BSplineCurve>> {
    use crate::geom::extent1d::Extent1d;
    use crate::nurbs::b_spline_curve_n_lib::TrimMode;
    let pieces = curve.subdivide_at_discontinuity(k, ContinuityType::C1, 0.5)?;
    if pieces.len() < 2 {
        return Ok(pieces);
    }
    let (knots, _) = curve.knots(None)?;
    let (_, continuities) = curve.calculate_continuities(k, 0.5)?;
    let analytic = pieces
        .iter()
        .map(|p| {
            // A circular arc (any conic) is a rational piece, cut as before whatever it is: a
            // polynomial piece only comes near a circle, and short Hermite pieces of a
            // free-form curve come within the tolerance of one.
            // Straight to rounding, as a line held in a spline is: a short Hermite piece near
            // an inflection lies within the body's tolerance of its chord without being one,
            // and so does any piece short enough (a piece of chord c bending at radius r lies
            // c^2 / 8r from its chord: 3e-9 at c = 1.5e-4, r = 1), so the bound is the
            // rounding of the piece's own coordinates ([`straight_bound`]).
            Ok(p.is_rational()? || p.is_line(16, straight_bound(p, tol)?)?.is_some())
        })
        .collect::<Result<Vec<bool>>>()?;
    let mut cuts = Vec::new();
    let joints = pieces.len().saturating_sub(1);
    for (i, piece) in pieces.iter().enumerate().take(joints) {
        let at = piece.natural_interval().max();
        let continuity = knots
            .iter()
            .position(|u| *u == at)
            .and_then(|j| continuities.get(j).copied())
            .unwrap_or(ContinuityType::Discontinuous);
        let free_form = !analytic.get(i).copied().unwrap_or(true)
            && !analytic.get(i.saturating_add(1)).copied().unwrap_or(true);
        if !free_form || (continuity as i32) < (ContinuityType::G1 as i32) {
            cuts.push(at);
        }
    }
    if cuts.len() == joints {
        return Ok(pieces);
    }
    let whole = curve.natural_interval();
    let mut out = Vec::new();
    let mut start = whole.min();
    for end in cuts.into_iter().chain(std::iter::once(whole.max())) {
        let mut copy = curve.clone();
        let mut trim = Extent1d::from_min_max(start, end);
        copy.trim(k, &mut trim, TrimMode::Notify)?;
        out.push(copy);
        start = end;
    }
    Ok(out)
}

thread_local! {
    /// [`leave_sharp_turns`]'s setting.
    static LEAVE_TURNS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// [`sharp_turns_left`]'s count.
    static TURNS_LEFT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// [`sharp_turns_cut`]'s count.
    static TURNS_CUT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Sets whether this thread's sweeps from now on leave a profile's curve that turns back on
/// itself as it is: cut only at a turn at its end (#22184), not round one inside it (#42492).
/// Gives the setting before, for the caller to put back. It is for a first try: the curve can pass
/// the check in the place the body gets, and the walls it leaves on a body that is cut or joined
/// with this one can pass where this one does not. It then has one wall along the curve.
pub fn leave_sharp_turns(on: bool) -> bool {
    LEAVE_TURNS.with(|c| c.replace(on))
}

/// How many curves this thread has left as they are for [`leave_sharp_turns`], a count that only
/// grows. A caller whose result failed with the count moved may sweep the profile again with the
/// cuts.
#[must_use]
pub fn sharp_turns_left() -> u64 {
    TURNS_LEFT.with(std::cell::Cell::get)
}

/// How many curves this thread has cut round a turn, or given more knots, a count that only
/// grows. A caller that cuts or joins with the body checks it first where the count moved: a
/// boolean does not notice a tool turned inside out, and gives the tool for the part (#42494).
#[must_use]
pub fn sharp_turns_cut() -> u64 {
    TURNS_CUT.with(std::cell::Cell::get)
}

/// The curves of a profile cut where the swept walls need it. `about` is the axis the profile is
/// turned about, `None` where it moves along a line. `far` is the same profile moved to the
/// sweep's other end, where the caller placed it: it takes the same cuts, so that the walls meet
/// both alike.
fn split(
    a: &impl PrimitiveAccess,
    b: BrepId,
    curves: &mut Vec<Option<Curve>>,
    mut far: Option<&mut Vec<Option<Curve>>>,
    about: Option<(Point3, Vec3)>,
) -> Result<()> {
    let k = a.kernel(b)?;
    let tol = a.brep(b)?.tolerance();
    let mut index = 0;
    let mut far_index = 0;
    while let Some(slot) = curves.get(index) {
        let curve = slot
            .as_ref()
            .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::NoCurveGiven))?;
        // `((SmBSplineCurve *)cr3DCurves[ii])->SubdivideAtDiscontinuity(..)`: the curve with
        // the NURB its own `GetOrCreateGwNurbPointer` makes (a line's lazy NURB), not a copy
        // of its bare base, which has none and refuses (`make_nurb`, 1001).
        let spline = matches!(curve.kind(), CurveKind::BSpline(_));
        let with_nurb = |curve: &Curve| {
            bspline_with_nurb(k, curve)?
                .ok_or_else(|| SolidError::invalid_input(OP, "non B-spline continuity input"))
        };
        // fork c8f6a31 (WR-662): SER(SubdivideAtDiscontinuity(..)).
        let mut pieces = joined_free_form(k, &with_nurb(curve)?, tol)?;
        // Not upstream (#22184): a B-spline piece that turns too sharply for the result's
        // check (test 14) is cut there exactly, so each edge passes it with the profile's own
        // geometry. A piece whose control polygon alone turns back on itself takes knots there,
        // so its wall passes test 5.
        let mut sharp = false;
        if spline && LEAVE_TURNS.with(std::cell::Cell::get) {
            let mut cut = Vec::new();
            let mut left = false;
            for piece in pieces {
                if !piece.turns_sharply(k)? {
                    cut.push(piece);
                    continue;
                }
                left = left || piece.split_sharp_turns(k)?.is_some();
                match piece.split_sharp_ends(k)? {
                    Some(ends) => cut.extend(ends),
                    None => cut.push(piece),
                }
            }
            for piece in &cut {
                left = left || piece.unfolded(about)?.is_some();
            }
            if left {
                TURNS_LEFT.with(|c| c.set(c.get().wrapping_add(1)));
            }
            pieces = cut;
        } else if spline {
            let mut cut = Vec::new();
            for piece in pieces {
                match piece.split_sharp_turns(k)? {
                    Some(more) => {
                        cut.extend(more);
                        sharp = true;
                    }
                    None => cut.push(piece),
                }
            }
            for piece in &mut cut {
                if let Some(refined) = piece.unfolded(about)? {
                    *piece = refined;
                    sharp = true;
                }
            }
            pieces = cut;
        }
        if sharp {
            TURNS_CUT.with(|c| c.set(c.get().wrapping_add(1)));
        }
        if let Some(far) = far.as_deref_mut() {
            let curve = far
                .get(far_index)
                .and_then(Option::as_ref)
                .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::NoCurveGiven))?;
            let whole = with_nurb(curve)?;
            let same = if sharp {
                pieces
                    .iter()
                    .map(|piece| whole.cut_like(k, piece))
                    .collect::<Result<Vec<_>>>()?
            } else {
                joined_free_form(k, &whole, tol)?
            };
            far_index = replace(far, far_index, same, sharp);
        }
        index = replace(curves, index, pieces, sharp);
    }
    Ok(())
}

/// `pieces` put in the place of the curve at `index`, which stays where it is the only piece
/// and not `changed`. Returns the index after them.
fn replace(
    curves: &mut Vec<Option<Curve>>,
    index: usize,
    pieces: Vec<BSplineCurve>,
    changed: bool,
) -> usize {
    if pieces.len() < 2 && !changed {
        return index + 1;
    }
    let next = index + pieces.len();
    curves.splice(
        index..=index,
        pieces.into_iter().map(|c| Some(Curve::from(c))),
    );
    next
}

/// `(SmBSplineCurve*)` of a split piece: the B-spline every curve kind the split
/// makes is built on.
fn piece_as_bspline(curve: Curve) -> Result<BSplineCurve> {
    match curve.into_kind() {
        CurveKind::BSpline(b) => Ok(b),
        CurveKind::Line(l) => Ok(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Ok(e.base().clone()),
        CurveKind::Hyperbola(h) => Ok(h.base().clone()),
        CurveKind::Parabola(p) => Ok(p.base().clone()),
        _ => Err(SolidError::invalid_input(
            OP_SPLIT_ON_AXIS,
            "split piece is not a B-spline curve",
        )),
    }
}

/// Not upstream (WR-590, the fork's `sm_SplitCurvesOnAxis`, tangency-labs/smlib
/// e4f1377): the curves of a profile to turn about the axis through `axis_base` along
/// `axis`, each split where it meets the axis inside itself (a circle tangent to the
/// axis: a horn torus). `RotationalSweepGeometry::check_curve_sweep` refuses such a
/// curve (`SM_SC_ROT_ON_CURVE`); this finds the points as that check does, with the
/// same tolerance, and splits there. A curve closed on itself, cut at its points, has
/// its last piece joined back onto its first, so it stays one curve that starts at
/// the first of them. Empty slots are dropped, as the fork's loop skips them.
///
/// # Errors
///
/// Those of [`Curve::intersect_with_line`], [`Curve::create_by_split_curve`] and
/// [`BSplineCurve::create_by_joining`].
pub fn split_curves_on_axis(
    k: &Kernel,
    curves: &mut Vec<Option<Curve>>,
    axis_base: Point3,
    axis: Vec3,
    tol: f64,
) -> Result<()> {
    let mut out = Vec::new();
    let axis_line = Line::infinite(axis_base, axis, 3, false);
    let axis_ivl = axis_line.natural_interval();
    for slot in curves.iter_mut() {
        let Some(mut curve) = slot.take() else {
            continue;
        };
        let ivl = curve.natural_interval();
        let hits = curve.intersect_with_line(k, &ivl, &axis_line, &axis_ivl, tol)?;
        let mut at = Vec::new();
        for sol in &hits.solutions {
            let param = sol.start.param(0)?;
            if !ivl.is_value_on_boundary(param, tol).0 {
                at.push(param);
            }
        }
        at.sort_by(f64::total_cmp);
        let Some((&first, rest)) = at.split_first() else {
            out.push(Some(curve));
            continue;
        };
        let closed = curve.is_closed(k, &ivl, tol)?;
        // the split leaves the first piece in `curve`; `last` runs on from each split
        let mut last = curve.create_by_split_curve(k, first)?;
        let head = curve;
        let mut middle = Vec::new();
        for &param in rest {
            let next = last.create_by_split_curve(k, param)?;
            middle.push(last);
            last = next;
        }
        if closed {
            // the last piece runs on to the curve's start: it and the first are one piece
            let mut join = [piece_as_bspline(last)?, piece_as_bspline(head)?];
            out.push(Some(Curve::from(BSplineCurve::create_by_joining(
                &mut join, None,
            )?)));
            out.extend(middle.into_iter().map(Some));
        } else {
            out.push(Some(head));
            out.extend(middle.into_iter().map(Some));
            out.push(Some(last));
        }
    }
    *curves = out;
    Ok(())
}

/// A lone full tangent circle can move its seam without changing the swept shape.
/// At the contact the pole bounds the torus instead of collapsing an interior row.
fn tangent_circle_at_axis(
    k: &Kernel,
    curve: &Curve,
    axis_base: Point3,
    axis: Vec3,
    tol: f64,
) -> Result<Option<Curve>> {
    let CurveKind::Ellipse(circle) = curve.kind() else {
        return Ok(None);
    };
    let data = circle.canonical();
    if !circle.is_circle_class()
        || data.inside_out
        || (data.domain.length() - 360.0).abs() > EFF_ZERO
    {
        return Ok(None);
    }
    let axis = axis.unitize()?;
    let centre = data.position.origin();
    let normal = data.position.z_axis();
    let radius = data.radius_x;
    let toward_axis = axis_base + axis * line_closest_point(axis_base, axis, centre) - centre;
    let gap = toward_axis.length() - radius;
    let fit = tol.min(crate::sweep::analytic_revolution::FIT_REL * (1.0 + radius));
    // Do not move the circle's centre or radius, or change the crossing-profile path.
    if !(0.0..=fit).contains(&gap)
        || normal.dot(axis).abs() > EFF_ZERO
        || normal.dot(toward_axis).abs() > fit
        || line_point_distance(axis_base, axis, curve.ends(k)?.start).0 <= fit
    {
        return Ok(None);
    }
    let in_plane = toward_axis - normal * normal.dot(toward_axis);
    let x = in_plane.unitize()?;
    let frame = Axis2Placement::new(centre, x, normal.cross(x));
    Ok(Some(Curve::from(Ellipse::create_canonical_circle(
        k, &frame, radius, None, None,
    )?)))
}

/// Axial parameters of line endpoints that already bound the profile on the axis.
/// A circular end near one of these joints represents the same pole. The small
/// radius of a circular end alone does not distinguish a pole from a narrow bore.
fn axis_joints(
    k: &Kernel,
    curves: &[Option<Curve>],
    origin: Point3,
    axis: Vec3,
    tolerance: f64,
) -> Result<Vec<f64>> {
    let mut joints = Vec::new();
    for curve in curves.iter().flatten() {
        k.check_cancelled(OP)?;
        if !matches!(curve.kind(), CurveKind::Line(_)) {
            continue;
        }
        let ends = curve.ends(k)?;
        let start = ends.start - origin;
        let end = ends.end - origin;
        let zero = scaled_zero2(&start, &end).min(tolerance);
        joints.extend([start, end].into_iter().filter_map(|point| {
            let (distance, parameter) = line_point_distance(Point3::ZERO, axis, point);
            (distance <= zero && parameter.is_finite()).then_some(parameter)
        }));
    }
    joints.sort_by(f64::total_cmp);
    Ok(joints)
}

fn entity(b: BrepId, item: EntityRef) -> Result<SweepEntity> {
    match item {
        EntityRef::Region(i) => Ok(SweepEntity::Region(b, i)),
        EntityRef::Face(i) => Ok(SweepEntity::Face(b, i)),
        EntityRef::Edge(i) => Ok(SweepEntity::Edge(b, i)),
        EntityRef::Vertex(i) => Ok(SweepEntity::Vertex(b, i)),
        _ => Err(SolidError::invalid_input(
            OP,
            "non-sweep entity in primitive map",
        )),
    }
}
fn copy_maps(p: &PrimitiveCreation, b: BrepId, sweep: &mut TopologySweep) -> Result<()> {
    for (input, output) in [
        (&p.maps.to_same, &mut sweep.to_same),
        (&p.maps.to_higher, &mut sweep.to_higher),
        (&p.maps.from_same, &mut sweep.from_same),
        (&p.maps.from_lower, &mut sweep.from_lower),
    ] {
        output.clear();
        for (&from, &to) in input {
            output.insert(Some(entity(b, from)?), Some(entity(b, to)?));
        }
    }
    Ok(())
}
fn targets(
    b: BrepId,
    faces: &[FaceId],
    edges: &[crate::topology::EdgeId],
    cap: bool,
) -> SweepTargets {
    if cap {
        SweepTargets {
            faces_higher: Some(faces.iter().map(|&f| Some((b, f))).collect()),
            ..Default::default()
        }
    } else {
        SweepTargets {
            edges_higher: Some(edges.iter().map(|&e| Some((b, e))).collect()),
            ..Default::default()
        }
    }
}
/// Not upstream (WR-409, tangency-labs/solidcore#1113; the SolidCraft fork's
/// `sm_CreateJoinedWireEdges`): the profile's wire edges `edges`, in the curves' order,
/// joined where they meet. An end within the B-rep's tolerance of an earlier wire's end
/// is glued to that earlier vertex (`GlueVertices`), so two curves meeting at a point
/// share one vertex there. Without it the topology sweep's copies of two coincident
/// vertices came out coincident, each with a preimage, and its stitch refused them: a
/// partial revolve or repeated linear sweep of an open profile of more than one curve
/// failed.
///
/// # Errors
///
/// Those of the vertex queries and of [`crate::topology::brep::p5::glue_vertices`].
fn join_profile_wire_ends(
    a: &mut impl PrimitiveAccess,
    brep: BrepId,
    edges: &[crate::topology::EdgeId],
) -> Result<()> {
    use crate::topology::{edge, vertex, VertexId};
    a.with_primitive_brep(brep, |k, b| {
        let tol = b.tolerance();
        // the distinct vertices of the wires so far
        let mut vertices: Vec<VertexId> = Vec::new();
        for &e in edges {
            let start = edge::start_vertex(b, e)?;
            let end = edge::other_vertex(b, e, start)?;
            for (kk, v) in [start, end].into_iter().enumerate() {
                let Some(v) = v else {
                    continue;
                };
                if kk == 1 && Some(v) == start {
                    continue;
                }
                let point = vertex::point(b, v)?;
                let mut found = None;
                for &w in &vertices {
                    if vertex::point(b, w)?.distance(point) <= tol {
                        found = Some(w);
                        break;
                    }
                }
                match found {
                    Some(w) => {
                        crate::topology::brep::p5::glue_vertices(k, b, Some(w), Some(v), None)?;
                    }
                    None => vertices.push(v),
                }
            }
        }
        Ok(())
    })
}

impl PrimitiveCreation {
    /// A capped linear sweep between independently placed translated profiles.
    /// Uses the same continuity preparation as a one-repetition linear sweep.
    ///
    /// # Errors
    /// Those of profile subdivision, surface construction and stitching.
    pub fn create_linear_sweep_between_profiles(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        profiles: (Vec<Curve>, Vec<Curve>),
        direction: Vec3,
        distance: f64,
    ) -> Result<()> {
        self.init_entity_maps();
        let (start, end) = profiles;
        let mut start: Vec<_> = start.into_iter().map(Some).collect();
        let mut end: Vec<_> = end.into_iter().map(Some).collect();
        a.set_editing(brep, true)?;
        let previous = a.kernel(brep)?.context.doing_boolean();
        a.kernel_mut(brep)?.context.set_doing_boolean(true);
        let result = (|| {
            if LEAVE_TURNS.with(std::cell::Cell::get) {
                split(a, brep, &mut start, None, None)?;
                split(a, brep, &mut end, None, None)?;
            } else {
                split(a, brep, &mut start, Some(&mut end), None)?;
            }
            let profiles = (
                start.into_iter().flatten().collect(),
                end.into_iter().flatten().collect(),
            );
            a.with_primitive_brep(brep, |k, b| {
                self.create_linear_sweep_to_cap(k, b, profiles, direction, distance)
            })
        })();
        a.kernel_mut(brep)?.context.set_doing_boolean(previous);
        result
    }

    /// Repeated linear sweep, with the active upstream analytic fast path.
    pub fn create_repeated_linear_sweep(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        curves: &mut Vec<Option<Curve>>,
        direction: Vec3,
        distance: f64,
        options: RepeatedSweepOptions,
    ) -> Result<()> {
        self.init_entity_maps();
        if options.cap_ends && options.repetitions == 0 {
            return Err(SolidError::primitive(
                OP,
                PrimitiveFailure::CappedSweepNoRepetition,
            ));
        }
        let region = target(self, brep)?;
        let tolerance = a.brep(brep)?.tolerance();
        a.set_editing(brep, true)?;
        let previous = a.kernel(brep)?.context.doing_boolean();
        a.kernel_mut(brep)?.context.set_doing_boolean(true);
        let result = (|| {
            if options.test_continuity {
                split(a, brep, curves, None, None)?;
            }
            if options.repetitions == 1 {
                // Active USE_NEW_ANALYTICS branch, including distance==0.
                let owned: Vec<_> = curves.iter_mut().filter_map(Option::take).collect();
                return a.with_primitive_brep(brep, |k, b| {
                    self.create_linear_sweep(k, b, owned, direction, distance, options.cap_ends)
                });
            }
            let mut faces = Vec::new();
            let mut edges = Vec::new();
            // the profile the end cap is copied from (the planar faces consume the curves)
            let profile: Vec<Curve> = if options.cap_ends {
                curves.iter().flatten().cloned().collect()
            } else {
                Vec::new()
            };
            if let Some(()) = ignored(a.planar_faces(region, curves, tolerance, &mut faces))? {
                for &face in &faces {
                    edges.extend(a.face_edges((brep, face))?);
                }
            } else {
                for slot in curves.iter_mut() {
                    if slot.is_none() {
                        return Err(SolidError::primitive(
                            OP,
                            PrimitiveFailure::ProfileSlotEmpty,
                        ));
                    }
                    let edge = match a.wire(brep, slot) {
                        Ok(edge) => edge,
                        Err(e) => return Err(no_wire(e)),
                    };
                    edges.push(edge);
                }
                join_profile_wire_ends(a, brep, &edges)?;
                faces.clear();
            }
            if distance == 0.0 {
                return Ok(());
            }
            // without planar faces there is nothing to cap
            let cap = options.cap_ends && !faces.is_empty();

            // Each step is distance along the unit direction; a zero vector is rejected.
            let sweep_dir = direction.unitize()?;

            let mut translation = TranslationalSweepGeometry::new(distance * sweep_dir);
            translation.base.eps = tolerance;
            let step = translation.sweep_transform();
            let geometry = SweepGeometry::Translation(translation);
            let mut sweep = TopologySweep {
                do_tagging: self.tag_id() > 0,
                tag_id: self.tag_id(),
                repetitions: options.repetitions,
                ..Default::default()
            };

            // Not upstream: the end cap below moves the profile once per repetition, so
            // the sweep's repetition cap is checked before it, not only in do_sweep
            // (u64::MAX repetitions ran without end, #2490 fuzz)
            check_sweep_repetitions(options.repetitions)?;

            // when asked and it's possible - build the end cap: the profile moved by
            // every step
            if cap {
                let mut end_curves = Vec::new();
                for curve in &profile {
                    let mut end_curve = curve.copy(a.kernel(brep)?)?;
                    for _ in 0..options.repetitions {
                        // fork c8f6a31 (WR-662): SER_DELETE(pEndCurve->Transform(sStep)).
                        let k = a.kernel(brep)?;
                        end_curve.transform(k, &step, None)?;
                    }
                    end_curves.push(Some(end_curve));
                }
                let mut end_faces = Vec::new();
                a.planar_faces(region, &mut end_curves, tolerance, &mut end_faces)?;
                sweep.do_stitching = true; // stitch the sides to the caps
            }

            let mut selected = targets(brep, &faces, &edges, false);
            sweep.do_sweep(a, &geometry, Some(brep), Some(region), &mut selected)?;

            if cap {
                // both caps have the profile's orientation
                a.orient(brep, true, false)?;
            } else {
                // unrelated clean up - we didn't use the tmp faces (if any - delete them)
                // fork c8f6a31 (WR-662): SER(pBrep->DeleteFace(..)).
                for face in faces {
                    a.delete_primitive_face((brep, face))?;
                }
            }
            copy_maps(self, brep, &mut sweep)?;
            a.set_editing(brep, false)?;
            Ok(())
        })();
        a.kernel_mut(brep)?.context.set_doing_boolean(previous);
        result
    }

    /// Full rotation: prefer analytic surfaces, then circular planes or revolutions.
    /// Failed planar face construction still consumes that source curve upstream.
    pub fn create_rotational_sweep(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        curves: &mut [Option<Curve>],
        axis_base: Point3,
        axis: Vec3,
    ) -> Result<()> {
        self.init_entity_maps();
        let _ = target(self, brep)?;
        // Not upstream (#30535): a full revolution bypasses the partial-turn cap checks, so
        // a closed profile lying in a plane square to the axis (such as a circle in z = 0
        // turned a full turn about Z) would otherwise sweep a flat self-overlapping surface
        // of revolution that folds back onto itself with no volume and broken topology.
        let tolerance = a.brep(brep)?.tolerance();
        if closed_profile_normal_to_axis(a.kernel(brep)?, curves, axis, tolerance)? {
            return Err(SolidError::primitive(
                OP,
                PrimitiveFailure::AxisNormalToProfile,
            ));
        }
        // Not upstream (#1491): fork 9853e54 deletes the one-curve special case
        // (sm_CreateAnalyticRotationalSweep), whose whole-circle torus puts its seam a
        // quarter turn from the profile; the per-curve rule below covers a one-curve
        // profile too. Keep its seam unless a tangent circle needs it at the pole.
        let single_curve = curves.len() == 1;
        let joints =
            if curves.iter().flatten().any(
                |curve| matches!(curve.kind(), CurveKind::Ellipse(arc) if arc.is_circle_class()),
            ) {
                axis_joints(a.kernel(brep)?, curves, axis_base, axis, tolerance)?
            } else {
                Vec::new()
            };
        a.set_editing(brep, true)?;
        for slot in curves.iter_mut() {
            let curve = slot
                .as_ref()
                .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::NoCurveGiven))?;
            // fork c8f6a31 (WR-662): SER(Length(..)), SER(SetCanonical(..)).
            let k = a.kernel(brep)?;
            let length = curve.length(k, &curve.natural_interval(), 0.001)?;
            if length < EFF_ZERO {
                return Err(SolidError::invalid_input(OP, "degenerate revolved curve"));
            }
            let ends = curve.ends(a.kernel(brep)?)?;
            let (start_dist, _) = line_point_distance(axis_base, axis, ends.start);
            let (end_dist, _) = line_point_distance(axis_base, axis, ends.end);
            // A full circle of radius r has 4-chord polygon length 4 * sqrt(2) * r (and 5-chord
            // 10 * sin(pi/5) * r, circumference 2 * pi * r); once 4 * sqrt(2) * r < tolerance,
            // make_face_with_curves drops the circle edge as shorter than tolerance, so a profile
            // vertex that close to the axis closes onto the axis for a 360-degree revolution
            // (#31024).
            let axis_collapse = tolerance / (4.0 * std::f64::consts::SQRT_2);
            let length_scale = max4(start_dist, end_dist, length, EFF_ZERO_SQRT);
            let angle_tol = a.brep(brep)?.tolerance() / length_scale * (180.0 / PI);
            let mut face = None;
            let is_linear = curve.is_linear(a.kernel(brep)?, EFF_ZERO, false)?.linear;
            if is_linear && start_dist < axis_collapse && end_dist < axis_collapse {
                // Both ends lie within the collapsed axis band: the entire segment lies on the
                // axis for the revolved solid and sweeps no wall.
                *slot = None;
                continue;
            }
            if is_linear {
                let mut tangent = ends.end - ends.start;
                tangent /= tangent.length();
                if tangent.is_perpendicular_to(axis, angle_tol) {
                    let zero = scaled_zero2(&ends.start, &ends.end);
                    let param = line_closest_point(axis_base, axis, ends.start);
                    let origin = axis_base + param * axis;
                    if start_dist > end_dist {
                        tangent *= -1.0;
                    }
                    let mut frame = Axis2Placement::IDENTITY;
                    frame.set_canonical(origin, tangent, axis.cross(tangent))?;
                    let mut circles = Vec::new();
                    if start_dist > zero && start_dist >= axis_collapse {
                        circles.push(Curve::from(Ellipse::create_canonical_circle(
                            a.kernel(brep)?,
                            &frame,
                            start_dist,
                            None,
                            None,
                        )?));
                    }
                    if end_dist > zero && end_dist >= axis_collapse {
                        circles.push(Curve::from(Ellipse::create_canonical_circle(
                            a.kernel(brep)?,
                            &frame,
                            end_dist,
                            None,
                            None,
                        )?));
                    }
                    if !circles.is_empty() {
                        let infinite = a
                            .brep(brep)?
                            .infinite_region()
                            .ok_or_else(|| SolidError::primitive(OP, PrimitiveFailure::NoRegion))?;
                        let tolerance = a.brep(brep)?.tolerance();
                        ignore_status(a.planar_face(
                            (brep, infinite),
                            circles,
                            tolerance,
                            &mut face,
                        ))?;
                    }
                    *slot = None;
                }
            }
            if face.is_none() {
                if let Some(curve) = slot.as_ref() {
                    // Not upstream (WR-448, #545): the curve's cylinder, cone,
                    // sphere or torus, else the surface of revolution
                    let tolerance = a.brep(brep)?.tolerance();
                    // A linear segment with one end inside the circle-collapse radius of the axis
                    // closes to an exact apex on the axis before analytic recognition so its cone
                    // has a true pole rather than a sub-tolerance rim dropped by
                    // `make_face_with_curves` (#31024).
                    let snapped_line = if is_linear
                        && (start_dist < axis_collapse) != (end_dist < axis_collapse)
                    {
                        ends_on_axis(
                            a.kernel(brep)?,
                            curve,
                            axis_base,
                            axis,
                            axis_collapse,
                            &joints,
                        )?
                    } else {
                        None
                    };
                    let curve = snapped_line.as_ref().unwrap_or(curve);
                    let reseamed = if single_curve {
                        tangent_circle_at_axis(a.kernel(brep)?, curve, axis_base, axis, tolerance)?
                    } else {
                        None
                    };
                    let curve = reseamed.as_ref().unwrap_or(curve);
                    let analytic = analytic_revolution(
                        a.kernel(brep)?,
                        curve,
                        axis_base,
                        axis,
                        360.0,
                        tolerance,
                        None,
                    )?;
                    // Not upstream (#17204): the frame comes from a point of the curve
                    // off the axis by more than the B-rep's tolerance (`tolerance`),
                    // within which a profile vertex is on the axis
                    let rev = if let Some(surface) = analytic {
                        Some(surface)
                    } else {
                        // Not upstream (#17204): a spline or arc end within the B-rep's
                        // tolerance of the axis is on it for the body, so the surface
                        // of revolution turns the curve with that end's control point
                        // on the axis. A curve the analytic rule above recognised (a
                        // circular arc's sphere) keeps its own ends: its surface puts
                        // its poles on the axis itself
                        let moved = match curve.kind() {
                            CurveKind::BSpline(_) | CurveKind::Ellipse(_) => ends_on_axis(
                                a.kernel(brep)?,
                                curve,
                                axis_base,
                                axis,
                                tolerance,
                                &joints,
                            )?,
                            _ => None,
                        };
                        let profile = moved.unwrap_or_else(|| curve.clone());
                        ignored(SurfOfRevolution::create_canonical_off_axis(
                            a.kernel(brep)?,
                            profile,
                            axis_base,
                            axis,
                            false,
                            tolerance,
                        ))?
                        .map(Surface::from)
                    };
                    let mut success = false;
                    if let Some(surface) = rev {
                        let domain = surface.natural_uv_domain_with_nurb(a.kernel(brep)?)?;
                        success =
                            ignored(a.surface_face(brep, surface, domain, &mut face))?.is_some();
                    }
                    if face.is_none() || !success {
                        *slot = None;
                    }
                }
            }
        }
        // fork c8f6a31 (WR-662): SER(pBrep->StitchAndOrient()).
        a.stitch_and_orient(brep)?;
        // not upstream (WR-442, #478): a closed shell inside another is its cavity
        a.with_brep_mut(brep, |k, b, _, env| {
            crate::topology::brep::p6::nest_closed_shells_as_cavities(k, b, env)
        })?;
        a.set_editing(brep, false)?;
        Ok(())
    }

    /// Partial rotation and its full-revolution dispatch, axis-interior rejection,
    /// sweep, ordered face deletion and callback stitching.
    ///
    /// # Errors
    ///
    /// [`PrimitiveFailure::SweepAngleTooSmall`] for a turn below `CONIC_ANGLE_TOL_DEG`
    /// in size (not upstream, #21672); those of the profile, the sweep and the stitch.
    pub fn create_partial_rotational_sweep(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        curves: &mut Vec<Option<Curve>>,
        axis_base: Point3,
        axis: Vec3,
        angle_deg: f64,
        options: RepeatedSweepOptions,
    ) -> Result<()> {
        self.partial_rotational_sweep(a, brep, curves, axis_base, axis, angle_deg, options, None)
    }

    /// [`Self::create_partial_rotational_sweep`] with the path arc's radius as the
    /// omitted-corner scale. Only a closed path of lines and arcs calls this.
    pub fn create_partial_rotational_sweep_at_scale(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        curves: &mut Vec<Option<Curve>>,
        axis_base: Point3,
        axis: Vec3,
        angle_deg: f64,
        options: RepeatedSweepOptions,
        feature_scale: f64,
    ) -> Result<()> {
        self.partial_rotational_sweep(
            a,
            brep,
            curves,
            axis_base,
            axis,
            angle_deg,
            options,
            Some(feature_scale),
        )
    }

    fn partial_rotational_sweep(
        &mut self,
        a: &mut impl PrimitiveAccess,
        brep: BrepId,
        curves: &mut Vec<Option<Curve>>,
        axis_base: Point3,
        axis: Vec3,
        angle_deg: f64,
        options: RepeatedSweepOptions,
        corner_scale: Option<f64>,
    ) -> Result<()> {
        self.init_entity_maps();
        let region = target(self, brep)?;
        let previous = a.kernel(brep)?.context.doing_boolean();
        a.kernel_mut(brep)?.context.set_doing_boolean(true);
        let result = (|| {
            // Not upstream (#21672): a turn the circle builder cannot draw is refused. Below
            // `CONIC_ANGLE_TOL_DEG` every rail and side surface comes out a full turn
            // (`conic_data`) while the end cap is the start cap moved by the exact, near-zero
            // rotation: a full-turn ring with both caps on its seam, for a request of no volume
            refuse_vanishing_turn(angle_deg)?;
            if options.test_continuity {
                split(a, brep, curves, None, Some((axis_base, axis)))?;
            }
            if angle_deg.is_finite() && angle_deg.abs() >= 359.99999 {
                let axis = if angle_deg < 0.0 { -axis } else { axis };
                return self.create_rotational_sweep(a, brep, curves, axis_base, axis);
            }
            // Not upstream (#32255): a turn that brings a straight profile edge back within the
            // tolerance along its whole length has no valid solid. Path-sweep corner arcs
            // (`corner_scale`) are not judged here.
            if corner_scale.is_none() {
                let tolerance = a.brep(brep)?.tolerance();
                refuse_turn_closing_inside_tolerance(
                    a.kernel(brep)?,
                    curves,
                    axis_base,
                    axis,
                    angle_deg,
                    tolerance,
                )?;
            }
            if options.cap_ends && options.repetitions != 1 {
                return Err(SolidError::primitive(
                    OP,
                    PrimitiveFailure::CappedRevolutionRepeats {
                        repetitions: options.repetitions,
                    },
                ));
            }
            let tolerance = a.brep(brep)?.tolerance();
            // Not upstream (WR-590): no curve meets the axis inside itself
            // (CheckCurveSweep's SM_SC_ROT_ON_CURVE)
            split_curves_on_axis(a.kernel(brep)?, curves, axis_base, axis, tolerance)?;
            a.set_editing(brep, true)?;
            let mut faces = Vec::new();
            let mut edges = Vec::new();
            if ignored(a.planar_faces(region, curves, tolerance, &mut faces))?.is_none() {
                for slot in curves.iter_mut() {
                    let edge = match a.wire(brep, slot) {
                        Ok(edge) => edge,
                        Err(e) => return Err(no_wire(e)),
                    };
                    edges.push(edge);
                }
                join_profile_wire_ends(a, brep, &edges)?;
                faces.clear();
            }
            for &face in &faces {
                edges.extend(a.face_edges((brep, face))?);
            }
            let mut cap = options.cap_ends;
            if faces.is_empty() {
                cap = false;
            }
            // Not upstream (#22035 review): every cap face is checked, not only the first;
            // a profile of several loops in one plane gives several faces, each capped
            for &face in &faces {
                let bound = a.primitive_face_box((brep, face))?.sphere_bound();
                let direction = axis.unitize()?;
                let param = line_closest_point(axis_base, direction, bound.center);
                let point = axis_base + param * direction;
                let start = point - 2.0 * bound.radius * direction;
                let end = point + 2.0 * bound.radius * direction;
                let axis_curve = Curve::from(BSplineCurve::create_line_segment(3, start, end)?);
                if a.axis_inside_face((brep, face), &axis_curve)? {
                    a.delete_primitive_faces(brep, &faces)?;
                    return Err(SolidError::primitive(OP, PrimitiveFailure::AxisInsideFace));
                }
                // Not upstream (#21671): the check above sees only an axis lying in the
                // face. An axis crossing the face's plane at a point inside the face leaves
                // that point fixed, so both caps contain it, and two caps through a common
                // inside point cross (or overlap, when the axis is the plane's normal)
                if cap && axis_crosses_face_inside(a, (brep, face), axis_base, axis)? {
                    a.delete_primitive_faces(brep, &faces)?;
                    return Err(SolidError::primitive(OP, PrimitiveFailure::AxisInsideFace));
                }
                // Not upstream (#22036): an axis square to the face's plane that meets the
                // plane outside the face passes both checks above, but the turn keeps the
                // face in its own plane: both caps lie in that plane and the body built
                // between them encloses no volume
                if cap && turn_keeps_face_in_plane(a, (brep, face), axis_base, axis)? {
                    a.delete_primitive_faces(brep, &faces)?;
                    return Err(SolidError::primitive(
                        OP,
                        PrimitiveFailure::AxisNormalToProfile,
                    ));
                }
            }
            // Not upstream (WR-448, #545): analytic side faces (with `make_analytics`, the default)
            let mut rotation = RotationalSweepGeometry::new(axis_base, axis, angle_deg, tolerance);
            // A closed line-and-arc path: the band is the arc's own zone. Unset, on-axis
            // tests stay on `tolerance`.
            if let Some(scale) = corner_scale {
                rotation.set_omitted_corner_scale(scale);
            }
            let geometry = SweepGeometry::Rotation(rotation);
            let mut sweep = TopologySweep {
                repetitions: options.repetitions,
                ..Default::default()
            };
            if self.tag_id() > 0 {
                sweep.do_tagging = true;
                sweep.tag_id = self.tag_id();
            }
            let mut selected = targets(brep, &faces, &edges, cap);
            if cap {
                sweep.do_sweep(a, &geometry, Some(brep), Some(region), &mut selected)?;
            } else {
                sweep.do_stitching = false;
                sweep.do_sweep(a, &geometry, Some(brep), Some(region), &mut selected)?;
                // fork c8f6a31 (WR-662): SER(sTI.DeleteFaces(aFaces)).
                a.delete_primitive_faces(brep, &faces)?;
                a.stitch(brep, &mut sweep, tolerance, false)?;
            }
            copy_maps(self, brep, &mut sweep)?;
            a.set_editing(brep, false)?;
            Ok(())
        })();
        a.kernel_mut(brep)?.context.set_doing_boolean(previous);
        result
    }
}

/// Not upstream (#21671): whether the axis through `axis_base` along `axis` crosses the
/// plane of the planar profile `face` at a point strictly inside the face, off its
/// boundary by more than the face's tolerance.
///
/// The rotation fixes every point of its axis, so that point lies on the start cap and on
/// the end cap of a capped partial revolution. The two caps' planes both pass through it:
/// they cross along a line through it (or coincide, when the axis is the plane's normal),
/// and since the point is inside both caps they cross there along a segment that is no
/// edge of the body, or overlap. The point is where the axis line meets the face's plane,
/// classified against the face's own loops (`point_3d_classify_at`); an axis parallel to
/// the plane meets it nowhere, or lies in it, which `axis_inside_face` decides. A face
/// that is not planar within its tolerance is not decided here (`false`).
///
/// # Errors
///
/// Those of the face's surface and of the point classification.
fn axis_crosses_face_inside(
    a: &mut impl PrimitiveAccess,
    face: crate::sweep::topology_sweep::access::FaceRef,
    axis_base: Point3,
    axis: Vec3,
) -> Result<bool> {
    use crate::intersect::point_class::{PointClassType, PointClassification};
    use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};

    a.with_brep_mut(face.0, |k, b, _, _| {
        let tolerance = b.face(face.1)?.tolerance;
        let Some(surface) = crate::topology::face::p2::surface(b, face.1)? else {
            return Ok(false);
        };
        let plane = surface.is_planar(k, tolerance)?;
        if !plane.is_planar {
            return Ok(false);
        }
        let along = plane.normal.dot(axis);
        if along == 0.0 || !along.is_finite() {
            return Ok(false);
        }
        let t = plane.normal.dot(plane.point - axis_base) / along;
        let point = axis_base + t * axis;
        if ![point.x, point.y, point.z].iter().all(|c| c.is_finite()) {
            return Ok(false);
        }
        let mut pc = PointClassification::new(crate::geom::tol::zone_tol3d(k, tolerance));
        point_3d_classify_at(
            k,
            b,
            face.1,
            point,
            tolerance,
            true,
            &mut pc,
            Point3dClassifyOptions::default(),
        )?;
        Ok(pc.point_class() == PointClassType::Face)
    })
}

/// Not upstream (#22036): whether every turn about the axis through `axis_base` along
/// `axis` keeps every point of the planar profile `face` within the face's tolerance of
/// the face's plane, so that a capped partial revolution of it is flat: both caps lie in
/// that plane and the body between them encloses no volume.
///
/// Take `n` the plane's unit normal, `a` the unit axis and `P` the point where the axis
/// meets the plane. By Rodrigues' formula a turn by `phi` about the axis moves `P + v`,
/// for `v` in the plane, by `(cos phi - 1) v + sin phi (a x v) + (1 - cos phi) a (a . v)`,
/// whose component along `n` is `sin phi v . (n x a) + (1 - cos phi)(a . n)(a . v)`. As
/// `v` is square to `n`, `a . v = a_t . v` with `a_t = a - (a . n) n`; `n x a` and `a_t`
/// both lie in the plane, are square to each other and have length `s = |n x a|`, so
/// `(v . (n x a))^2 + (a_t . v)^2 = s^2 |v|^2`. With `|a . n| <= 1` the lift is at most
/// `sqrt(sin^2 phi + (1 - cos phi)^2) s |v| = 2 |sin(phi / 2)| s |v| <= 2 s |v|`. The
/// check uses `(1 + sqrt 2) s R`, with `R` bounding `|v|` over the face (the distance
/// from `P` to the face's bounding sphere, plus its radius): the bound of the two terms
/// taken one at a time. It exceeds the exact `2 s R` by the factor `(1 + sqrt 2) / 2`,
/// about 1.21, and that 21 % margin holds the floating-point rounding of `P`, `R` and the
/// product, a few units in the last place of numbers no larger than the coordinates.
/// A point of the face off the plane by up to the planarity deviation `d` moves rigidly
/// with its foot in the plane, so it stays within `d` of where the foot goes. The face is
/// flat for the whole turn when `d + (1 + sqrt 2) s R` is within the tolerance. The bound
/// is an upper one: an axis tilted from the normal far enough to sweep a solid thicker
/// than the tolerance, however thin, is never decided flat. An axis close
/// to parallel to the plane meets it far away or nowhere, and is not flat (`false`); a face
/// that is not planar within its tolerance is not decided here (`false`).
///
/// # Errors
///
/// Those of the face's box and surface.
fn turn_keeps_face_in_plane(
    a: &mut impl PrimitiveAccess,
    face: crate::sweep::topology_sweep::access::FaceRef,
    axis_base: Point3,
    axis: Vec3,
) -> Result<bool> {
    let bound = a.primitive_face_box(face)?.sphere_bound();
    let Ok(direction) = axis.unitize() else {
        return Ok(false);
    };
    a.with_brep_mut(face.0, |k, b, _, _| {
        let tolerance = b.face(face.1)?.tolerance;
        let Some(surface) = crate::topology::face::p2::surface(b, face.1)? else {
            return Ok(false);
        };
        let plane = surface.is_planar(k, tolerance)?;
        if !plane.is_planar {
            return Ok(false);
        }
        let Ok(normal) = plane.normal.unitize() else {
            return Ok(false);
        };
        let along = normal.dot(direction);
        if along == 0.0 || !along.is_finite() {
            return Ok(false);
        }
        let t = normal.dot(plane.point - axis_base) / along;
        let pierce = axis_base + t * direction;
        let reach = pierce.distance(bound.center) + bound.radius;
        let lift = plane.deviation.abs()
            + (1.0 + std::f64::consts::SQRT_2) * normal.cross(direction).length() * reach;
        Ok(lift.is_finite() && lift <= tolerance)
    })
}

/// Not upstream (#30535): whether `curves` contains any connected closed profile component
/// whose entire axial extent along `axis` fits within `tolerance`.
///
/// Rotation about `axis` leaves every point's axial coordinate `(p - ref_pt) · unit_axis`
/// invariant. A closed loop contained in a slab perpendicular to `axis` of thickness at most
/// `tolerance` therefore sweeps a flat self-overlapping sheet in its own plane enclosing no
/// volume. Open profiles in that plane (such as a radial line segment sweeping a flat annular
/// disk) have unmatched endpoints and are not refused. Profiles containing a missing (`None`)
/// slot, a curve whose certified convex hull ([`Curve::piece_hull_points`]) is unavailable, or
/// a degenerate zero-length curve return `Ok(false)` so valid curves are never falsely refused
/// and the sweep's own input errors keep precedence.
fn closed_profile_normal_to_axis(
    k: &Kernel,
    curves: &[Option<Curve>],
    axis: Vec3,
    tolerance: f64,
) -> Result<bool> {
    if curves.is_empty() || !tolerance.is_finite() || tolerance < 0.0 {
        return Ok(false);
    }
    let Ok(unit_axis) = axis.unitize() else {
        return Ok(false);
    };
    let mut endpoints: Vec<(Point3, Point3)> = Vec::new();
    for slot in curves {
        let Some(curve) = slot.as_ref() else {
            return Ok(false);
        };
        let ends = curve.ends(k)?;
        endpoints.push((ends.start, ends.end));
    }

    let n = endpoints.len();
    let mut visited = vec![false; n];
    let mut queue: Vec<usize> = Vec::new();
    let mut component: Vec<usize> = Vec::new();

    for start_idx in 0..n {
        if visited.get(start_idx).copied().unwrap_or(true) {
            continue;
        }
        queue.clear();
        component.clear();
        if let Some(flag) = visited.get_mut(start_idx) {
            *flag = true;
        }
        queue.push(start_idx);

        while let Some(cur) = queue.pop() {
            k.check_cancelled(OP)?;
            component.push(cur);
            let Some(&(ca, cb)) = endpoints.get(cur) else {
                continue;
            };
            for (other, &(oa, ob)) in endpoints.iter().enumerate() {
                if visited.get(other).copied().unwrap_or(true) {
                    continue;
                }
                if ca.distance(oa) <= tolerance
                    || ca.distance(ob) <= tolerance
                    || cb.distance(oa) <= tolerance
                    || cb.distance(ob) <= tolerance
                {
                    if let Some(flag) = visited.get_mut(other) {
                        *flag = true;
                    }
                    queue.push(other);
                }
            }
        }

        // First check whether the component's certified axial span fits within `tolerance`.
        let Some(&(ref_pt, _)) = component.first().and_then(|&i| endpoints.get(i)) else {
            continue;
        };
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let mut range_known = true;
        for &idx in &component {
            let Some(curve) = curves.get(idx).and_then(Option::as_ref) else {
                range_known = false;
                break;
            };
            let Some(hull) = curve.piece_hull_points(&curve.natural_interval()) else {
                range_known = false;
                break;
            };
            if hull.is_empty() {
                range_known = false;
                break;
            }
            for (p, err) in hull {
                if !(p.x.is_finite()
                    && p.y.is_finite()
                    && p.z.is_finite()
                    && err.is_finite()
                    && err >= 0.0)
                {
                    range_known = false;
                    break;
                }
                let slack = Ivl::new(-err, err);
                let proj = (Ivl::from(p.x) + slack - Ivl::from(ref_pt.x)) * Ivl::from(unit_axis.x)
                    + (Ivl::from(p.y) + slack - Ivl::from(ref_pt.y)) * Ivl::from(unit_axis.y)
                    + (Ivl::from(p.z) + slack - Ivl::from(ref_pt.z)) * Ivl::from(unit_axis.z);
                if !(proj.lo.is_finite() && proj.hi.is_finite()) {
                    range_known = false;
                    break;
                }
                if proj.lo < lo {
                    lo = proj.lo;
                }
                if proj.hi > hi {
                    hi = proj.hi;
                }
            }
            if !range_known {
                break;
            }
        }
        if !(range_known && lo.is_finite() && hi.is_finite() && hi - lo <= tolerance) {
            continue;
        }

        // Check whether every endpoint in this flat component meets another endpoint in the
        // component within `tolerance` (a single closed curve matches its own start and end).
        let mut pts: Vec<Point3> = Vec::new();
        for &idx in &component {
            if let Some(&(a, b)) = endpoints.get(idx) {
                pts.push(a);
                pts.push(b);
            }
        }
        let mut is_closed = !pts.is_empty();
        for (ai, &pa) in pts.iter().enumerate() {
            k.check_cancelled(OP)?;
            let matched = pts
                .iter()
                .enumerate()
                .any(|(bi, &pb)| bi != ai && pa.distance(pb) <= tolerance);
            if !matched {
                is_closed = false;
                break;
            }
        }
        if !is_closed {
            continue;
        }

        // Preserve `"degenerate revolved curve"` error precedence when any input curve has
        // vanishing length.
        for slot in curves {
            if let Some(curve) = slot.as_ref() {
                if curve.length(k, &curve.natural_interval(), 0.001)? < EFF_ZERO {
                    return Ok(false);
                }
            }
        }
        return Ok(true);
    }

    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::turn_that_builds;
    use crate::curve::curve::Curve;
    use crate::kernel::Kernel;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_curves;

    fn segment(a: [f64; 3], b: [f64; 3]) -> Curve {
        let [ax, ay, az] = a;
        let [bx, by, bz] = b;
        Curve::from(
            api_curves::create_line_segment(Point3::new(ax, ay, az), Point3::new(bx, by, bz))
                .expect("segment"),
        )
    }

    /// The on-axis tolerance of a surface of revolution is a finite, non-negative
    /// distance: NaN, infinity and a negative one are refused, not read as the default
    /// or as putting every point on the axis (#17204).
    #[test]
    fn issue_17204_on_axis_tolerance_must_be_finite() {
        use crate::surface::surf_of_revolution::p1::SurfOfRevolution;

        for tol in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let k = Kernel::default();
            let line = segment([5.0, 0.0, 0.0], [5.0, 0.0, 5.0]);
            let r = SurfOfRevolution::create_canonical_off_axis(
                &k,
                line,
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
                false,
                tol,
            );
            assert!(r.is_err(), "tolerance {tol} accepted");
        }
    }

    /// The turn `turn_that_builds` names comes back past the tolerance: an end `r` from the
    /// axis comes back `2 r |sin(turn / 2)|` away, against 2e-5. The radii are those at which
    /// the turn reaching exactly 2e-5 lies on six decimals, k millionths of a degree from none or
    /// from a whole turn (k from 1 to 2000), so rounding it outward lands on the bound itself;
    /// the named turn is then the next step out, within 2e-6 degrees of that distance. An end at
    /// most half the tolerance from the axis, 1e-5 here, comes back at most 2e-5 even at a half
    /// turn: no partial turn is named.
    #[test]
    fn the_turn_named_for_a_revolve_closing_inside_the_tolerance_builds() {
        let x_tol = 2e-5;
        let gap = |r: f64, deg: f64| 2.0 * r * crate::math::det::sin(0.5 * deg.to_radians()).abs();
        let mut wrong = Vec::new();
        for k in 1..=2000 {
            let delta = f64::from(k) * 1e-6;
            let r = 0.5 * x_tol / crate::math::det::sin(0.5 * delta.to_radians());
            for (angle, from) in [(0.5 * delta, 0.0), (360.0 - 0.5 * delta, 360.0)] {
                match turn_that_builds(r, x_tol, angle) {
                    Some(t)
                        if gap(r, t) > x_tol
                            && ((t - from).abs() - delta).abs() <= 2.0e-6 + 1e-12 => {}
                    other => wrong.push(format!("k {k} r {r} angle {angle}: {other:?}")),
                }
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of 4000: {:?}",
            wrong.len(),
            &wrong[..wrong.len().min(5)]
        );
        for r in [1e-5, 0.6e-5] {
            for angle in [90.0, 180.0, 270.0] {
                assert_eq!(
                    turn_that_builds(r, x_tol, angle),
                    None,
                    "r {r} angle {angle}"
                );
            }
        }
    }
}
