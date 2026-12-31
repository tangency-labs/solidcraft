//! Pcurves from plain records: each edge use's curve in its face's surface parameters, on the
//! edge's own interval and running in its curve's direction (docs/native-brep.md, "Pcurves"),
//! within a tolerance when lifted onto the surface. One routine for every backend: computed
//! from the 3D edge and our surface record, never taken from a kernel's own parameter space.
//!
//! Exact where the edge lies on its surface in closed form: a line, polyline or spline on a
//! plane (the plane's parameters are affine in space: the curve's knots and weights with its
//! control points mapped); a circle about the axis of a cylinder, cone, sphere or torus (v
//! constant, u the circle's angle plus a constant, or minus it where the circle turns the other
//! way); a line along a ruling of a cylinder or cone (u constant, v linear). Each exact pcurve is
//! checked by lifting it. On a spline face, an edge that is a whole boundary curve of a polynomial
//! patch is taken as the straight (u, v) line along that boundary where a certified bound
//! ([`boundary_iso`]) puts it within the tolerance of the edge; any other straight (u, v) line
//! is taken where it lifts onto the edge within the tolerance. Anything else, and any exact one that misses, is refused
//! (`Failed`, "no exact pcurve"): nothing is fitted.
//!
//! Periodic parameters are unwrapped along each curve, and each loop's uses are moved by whole
//! periods so every use starts where the one before it ends: a seam edge used twice gets two
//! pcurves a period apart. A spline closed on itself in a direction is periodic there, one knot
//! interval per period ([`uv`]). At a pole the parameter along the collapsed direction is
//! undefined; there it is taken from the nearest sample where it is defined, so a pcurve runs
//! straight into the pole, and where two uses meet at a pole the loop runs along the pole's line.
//!
//! Origin: SolidCraft's `crates/geom/src/brep/pcurve.rs` (MIT OR Apache-2.0), moved here with its
//! history (RFC 0003, 1.5 and 1.8). It takes the kernel's evaluation types ([`super::geometry`]);
//! the structural checks of a record (counts, budgets, a use's interval in its curve's natural
//! range) are the caller's, before it converts the record (`solidcore-ops`' `pcurve`). The pieces
//! a face's flux is integrated over along each pcurve ([`flux_pieces`]) come from SolidCraft's
//! `face_flux` (`crates/geom/src/brep/eval.rs`), which calls them through `solidcore-ops`.
//!
//! Deviations: the B-spline cut and the knot span search are kept here ([`segment`],
//! [`find_span`]) as the routine had them.
use super::boundary_mobius::mobius;
use super::boundary_reparam::reparametrised;
use super::spline::{EvalSurface, Nurbs};
use super::uv::{self, Domain};
use super::vec::{v3, VecExt};
use super::{Axes, Curve, Curve2, CurveEval, EvalError, Surface, SurfaceEval};
use crate::geom::certified::{next_down, next_up};
use crate::kernel::CancelToken;
use crate::math::det;
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve as NlCurve;
use crate::nurbs::crv_deviation::{certified_distance, norm_up};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, CPoint, NOW, UNIT};
use crate::nurbs::srf_basic::{Direction, Surface as NlSurface};
use crate::nurbs::srf_tool::p1::extract_iso_crv;
use crate::surface::side::BoxSide;
use crate::SolidError;
use std::collections::HashMap;

/// Whether the oriented pcurves wind clockwise, using a certified signed area. `None`
/// means the bounds on the signed area could not establish its sign.
///
/// # Errors
/// Invalid pcurves or cancellation, as in [`crate::mass::loop_area::loop_area_sign`].
pub fn loop_is_clockwise(
    k: &crate::Kernel,
    pcurves: &[(&Curve2, bool)],
) -> crate::Result<Option<bool>> {
    use crate::blend::fillet_section::certificate::NurbsCurve;
    use crate::mass::loop_area::{loop_area_sign, LoopAreaSign};

    let mut nurbs = Vec::new();
    for &(curve, forward) in pcurves {
        let (u, n, pw) = match curve {
            Curve2::Spline { knots, points } => (
                knots,
                points.len(),
                points.iter().flat_map(|&[x, y]| [x, y, 0.0, 1.0]).collect(),
            ),
            Curve2::RationalSpline { knots, homogeneous } => (
                knots,
                homogeneous.len(),
                homogeneous
                    .iter()
                    .flat_map(|&[xw, yw, w]| [xw, yw, 0.0, w])
                    .collect(),
            ),
        };
        let p = u
            .len()
            .checked_sub(n)
            .and_then(|d| d.checked_sub(1))
            .ok_or_else(|| {
                SolidError::invalid_input("pcurve::loop_is_clockwise", "pcurve degree")
            })?;
        nurbs.push((
            NurbsCurve {
                p,
                n,
                u: u.clone(),
                pw,
            },
            forward,
        ));
    }
    let curves: Vec<_> = nurbs
        .iter()
        .map(|(curve, forward)| (curve, *forward))
        .collect();
    Ok(match loop_area_sign(k, &curves)? {
        LoopAreaSign::Positive(_) => Some(false),
        LoopAreaSign::Negative(_) => Some(true),
        LoopAreaSign::Undecided(_) => None,
    })
}

/// Why no pcurves: the records are malformed or out of bounds (`Invalid`), no pcurve within
/// the tolerance was found or the geometry is not supported (`Failed`), the fit would exceed
/// its caps (`TooLarge`), or the caller's cancel token stopped a proof (`Cancelled`).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Error {
    /// The records are malformed or out of bounds.
    #[error("{0}")]
    Invalid(String),
    /// No pcurve within the tolerance was found, or the geometry is not supported.
    #[error("{0}")]
    Failed(String),
    /// The fit would exceed its caps.
    #[error("{0}")]
    TooLarge(String),
    /// The caller's cancel token stopped a proof part way (cancelled, or out of fuel).
    #[error("cancelled")]
    Cancelled,
}

type Result<T> = std::result::Result<T, Error>;

/// Whether a stored trim's control hull leaves a periodic direction's base range.
/// This is a topology-edit request, not permission to clamp or discard a piece of a trim.
/// A billionth of a period at the ends allows only parameter rounding.
pub fn leaves_base_period(domain: Domain, trim: &Curve2) -> bool {
    points(trim).iter().any(|p| {
        p.iter()
            .zip(domain.range)
            .zip(domain.period)
            .any(|((x, range), period)| match (range, period) {
                (Some((lo, hi)), Some(period)) => {
                    !x.is_finite() || *x < lo - 1e-9 * period || *x > hi + 1e-9 * period
                }
                _ => false,
            })
    })
}

impl From<EvalError> for Error {
    fn from(e: EvalError) -> Self {
        match e {
            EvalError::Invalid(_) => Error::Invalid(e.to_string()),
            EvalError::TooLarge(_) => Error::TooLarge(e.to_string()),
            EvalError::Unsupported(_)
            | EvalError::Unevaluable(_)
            | EvalError::Degenerate(_)
            | EvalError::OffRange(_) => Error::Failed(e.to_string()),
        }
    }
}

/// One oriented edge of a loop, as [`pcurves`] reads it: the edge's index (a seam edge, used
/// twice, is fitted once), its curve record and interval, whether the loop runs along it, the
/// edge record's own tolerance (its pcurve is fitted to that, never closer than the face's), and
/// the use's exact pcurve where the producer holds one (`given`, on the use's interval in its
/// curve's direction: a kernel's own UV trim mapped exactly into the record's parameters). A
/// given pcurve is taken as it is, only moved by whole periods with its loop; it is never
/// checked against the edge or replaced here (`brep::geometry::check` checks it).
#[derive(Clone, Copy, Debug)]
pub struct EdgeUse<'a> {
    /// The edge's index (a seam edge used twice is fitted once).
    pub edge: u32,
    /// The edge's curve.
    pub curve: &'a Curve,
    /// The edge's interval on its curve.
    pub interval: [f64; 2],
    /// Whether the loop runs along the edge.
    pub forward: bool,
    /// The edge's own tolerance.
    pub tolerance: f64,
    /// The use's exact pcurve where the producer holds one.
    pub given: Option<&'a Curve2>,
}

/// One face leaving an edge, with its pcurve on the edge's own parameter interval.
/// The loop direction is relative to the surface's natural normal.
#[derive(Clone, Copy, Debug)]
pub struct RadialFace<'a> {
    /// The face's surface in the pcurve's parameters.
    pub surface: &'a Surface,
    /// The edge's curve in the face's surface parameters.
    pub pcurve: &'a Curve2,
    /// Whether the face's loop follows the edge's positive curve direction.
    pub forward: bool,
}

/// Orders faces counter-clockwise about an edge's positive tangent, starting at the
/// first face. This is the radial-edge construction (Weiler, 1988): at an interior
/// point, each face leaves the edge along `(S_u × S_v) × tangent`, reversed when
/// its loop runs backwards. The pcurve selects that point on the surface; a face's
/// extent beyond the edge has no part in its order.
/// The caller supplies a valid edge with regular, distinct inward directions along
/// its interior: their cyclic order cannot change without a coincidence or a
/// singularity. This computes that order; it does not certify the whole edge.
///
/// With the first inward ray `b` as reference, the polar coordinates are
/// `x = b.dot(ray)` and `y = tangent.dot(b.cross(ray))`. Omitting normalization
/// scales every y coordinate by the same positive factor, preserving cyclic order.
/// The surface derivatives are evaluated directly, with no stepped probes or
/// geometric angular tolerance. Faces sharing a ray (up to [`RAY_ROUNDING`]) are ordered
/// by [`bend`], and refused only where that is equal too.
///
/// # Errors
/// Malformed or unevaluable geometry, a vanishing tangent or inward ray, or faces
/// whose radial directions and bends cannot be distinguished.
pub fn radial_order(
    curve: &Curve,
    interval: [f64; 2],
    faces: &[RadialFace<'_>],
) -> Result<Vec<usize>> {
    let [lo, hi] = interval;
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Err(Error::Invalid("invalid radial edge interval".into()));
    }
    let t = lo.midpoint(hi);
    let (_, tangent) = CurveEval::new(curve)?
        .derivs(t)
        .ok_or_else(|| Error::Failed("cannot evaluate the radial edge tangent".into()))?;
    if !tangent.is_finite() || tangent.len2() == 0.0 {
        return Err(Error::Failed("the radial edge tangent vanishes".into()));
    }
    let mut reference = None;
    let mut angles = Vec::new();
    for (i, face) in faces.iter().enumerate() {
        let [u, v] = face
            .pcurve
            .eval(t)
            .ok_or_else(|| Error::Failed("cannot evaluate a radial face's pcurve".into()))?;
        let surface = SurfaceEval::new(face.surface)?;
        let (_, du, dv) = surface
            .derivs(u, v)
            .ok_or_else(|| Error::Failed("cannot evaluate a radial face's normal".into()))?;
        let ray = du.cross(dv).cross(tangent);
        let ray = if face.forward { ray } else { -ray };
        let b = *reference.get_or_insert(ray);
        let (x, y) = (b.dot(ray), tangent.dot(b.cross(ray)));
        if !(x.is_finite() && y.is_finite() && (x != 0.0 || y != 0.0)) {
            return Err(Error::Failed(
                "a radial face's inward direction is undefined".into(),
            ));
        }
        let angle = det::atan2(y, x);
        let angle = if angle < 0.0 {
            angle + std::f64::consts::TAU
        } else {
            angle
        };
        let angle = if std::f64::consts::TAU - angle <= RAY_ROUNDING {
            0.0
        } else {
            angle
        };
        angles.push((i, angle, 0.0, (surface, [u, v], du, dv, ray)));
    }
    let snapped: Vec<f64> = angles
        .iter()
        .map(|a| {
            angles
                .iter()
                .map(|b| b.1)
                .filter(|b| (a.1 - b).abs() <= RAY_ROUNDING)
                .fold(a.1, f64::min)
        })
        .collect();
    for (entry, angle) in angles.iter_mut().zip(snapped) {
        entry.1 = angle;
    }
    let tangent_faces = || {
        Error::Failed(
            "tangent faces do not determine a radial order from their inward directions or bends"
                .into(),
        )
    };
    let tied: Vec<f64> = angles
        .iter()
        .filter(|a| angles.iter().filter(|b| b.1 == a.1).count() > 1)
        .map(|a| a.1)
        .collect();
    let same_bend = |a: f64, b: f64| (a - b).abs() <= RAY_ROUNDING * a.abs().max(b.abs());
    let mut reference_bend = None;
    for entry in &mut angles {
        if !tied.contains(&entry.1) {
            continue;
        }
        let (surface, [u, v], du, dv, ray) = &entry.3;
        entry.2 = bend(surface, *u, *v, *du, *dv, *ray, tangent).ok_or_else(tangent_faces)?;
        // A face sharing the reference ray that bends back from it lies just short of a full turn.
        if entry.1 == 0.0 {
            let reference = *reference_bend.get_or_insert(entry.2);
            if reference > entry.2 && !same_bend(reference, entry.2) {
                entry.1 = std::f64::consts::TAU;
            }
        }
    }
    angles.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
    for pair in angles.windows(2) {
        if matches!(pair, [a, b] if a.1 == b.1 && same_bend(a.2, b.2)) {
            return Err(tangent_faces());
        }
    }
    Ok(angles.into_iter().map(|(i, ..)| i).collect())
}

/// Rays this close in angle (radians) are one ray, and bends this close (relative) one bend: the
/// rounding of this function's own arithmetic (S0332: 8.7e-17), far below any geometric gap.
const RAY_ROUNDING: f64 = 64.0 * f64::EPSILON;

/// How fast a face turns about the edge tangent as it leaves the edge along `ray`
/// ([`super::radial::bend`], from the surface's derivatives at `(u, v)`).
fn bend(
    surface: &SurfaceEval,
    u: f64,
    v: f64,
    du: Vec3,
    dv: Vec3,
    ray: Vec3,
    tangent: Vec3,
) -> Option<f64> {
    let (uu, uv, vv) = surface.second(u, v)?;
    super::radial::bend(du, dv, uu, uv, vv, ray, tangent)
}

/// Knot spans a fitted pcurve may have (the schema takes 4096 control points).
const MAX_SPANS: usize = 4000;
/// Edge uses of one face.
const MAX_USES: usize = 100_000;
/// Lift checks of an exact pcurve: evenly spaced, plus one inside each of its spans up to this.
const CHECKS: usize = 16;
/// How close, against the geometry's size, a closed-form pcurve must lift onto its edge to be
/// taken as exact (rounding, well inside any tolerance).
const EXACT: f64 = 1e-9;
/// The largest tolerance (mm) a pcurve is asked at, whether it is the face's, an edge record's own
/// ([`each_pcurve`]) or one covered for a proved boundary gap ([`boundary_covered`]).
const MAX_EDGE_TOLERANCE: f64 = 1e3;
/// The most (mm) a recorded edge may lie off a patch's boundary curve and still be read as that
/// boundary: exporter rounding (the reference files are 2e-5 to 7.5e-5 mm off), not a different
/// curve. A straight edge across a patch whose boundary is a quadratic 0.016 mm away is another
/// curve, and gets the kernel's pcurve.
const BOUNDARY_GAP_CAP: f64 = 1e-3;
/// An edge's tolerance over its largest distance from a face's surface: a pcurve is accepted
/// within half its edge's tolerance ([`pcurves_within`]), as SMLib's zone tolerance is half the
/// record's, so a tolerance that covers a gap goes past twice it.
pub const SURFACE_GAP_MARGIN: f64 = 3.0;

/// For each loop of a face on `surface`, the pcurve of each of its edge uses, in order, within
/// `tolerance` mm (or the use's own edge tolerance where larger) of the edge when lifted onto
/// the surface. Loops are as the record keeps them (relative to the surface's natural normal: outer counter-clockwise, inner clockwise); each
/// pcurve runs on its use's interval in its curve's direction, whatever `forward` says.
pub fn pcurves(
    surface_record: &Surface,
    loops: &[Vec<EdgeUse<'_>>],
    tolerance: f64,
) -> Result<Vec<Vec<Curve2>>> {
    pcurves_within(surface_record, loops, tolerance, None)
}

/// [`pcurves`] for a face whose parameter box is known (`domain`, u then v, as its kernel
/// gives it): where two uses meet at a pole, the periodic parameter's jump there is free, and
/// the loop takes the jumps whose extent in that parameter is nearest the box's. Two meridians
/// a three-quarter turn apart bound a quarter of a sphere or three quarters of it; the loop alone
/// can't tell which, the box can. A box as wide as the whole period can't either, as a face has
/// after its surface is made a spline: there the loop takes the jumps that turn it
/// counter-clockwise and keep it within one period.
pub fn pcurves_within(
    surface_record: &Surface,
    loops: &[Vec<EdgeUse<'_>>],
    tolerance: f64,
    domain: Option<[[f64; 2]; 2]>,
) -> Result<Vec<Vec<Curve2>>> {
    check_size(loops, tolerance)?;
    let on = On::new(surface_record)?.within(domain);
    let each = each_pcurve(surface_record, &on, loops, tolerance)?;
    let mut out = Vec::new();
    for (l, pcs) in loops.iter().zip(each) {
        let mut fitted = Vec::new();
        for (u, pc) in l.iter().zip(pcs) {
            fitted.push((pc?, u.forward));
        }
        on.close(&mut fitted, tolerance)?;
        out.push(fitted.into_iter().map(|(c, _)| c).collect());
    }
    Ok(out)
}

/// For each loop of a face on `surface`, each use's pcurve where it has a closed form (or is
/// given), else `None`: the uses whose pcurves the face's kernel makes ([`Trims`]). Not closed
/// into loops; [`pcurves_within`] does that once every use has its pcurve.
pub fn exact_pcurves(
    surface_record: &Surface,
    loops: &[Vec<EdgeUse<'_>>],
    tolerance: f64,
    domain: Option<[[f64; 2]; 2]>,
) -> Result<Vec<Vec<Option<Curve2>>>> {
    check_size(loops, tolerance)?;
    let on = On::new(surface_record)?.within(domain);
    Ok(each_pcurve(surface_record, &on, loops, tolerance)?
        .into_iter()
        .map(|l| l.into_iter().map(Result::ok).collect())
        .collect())
}

/// The most control points along a direction of a patch or an edge [`boundary_iso`] proves
/// anything of: the proof refines both nets over their common knots.
const MAX_BOUNDARY_POINTS: usize = 4096;

/// A pcurve running along a whole boundary curve of a spline patch, and the bound that proves it.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundaryIso {
    /// The pcurve along the boundary, on the edge's interval: a straight line in (u, v), at one
    /// pace or, where the edge runs at a pace of its own, at the edge's.
    pub pcurve: Curve2,
    /// A proved bound (mm) on how far the edge is from the surface at the pcurve's lift, at
    /// every parameter: the largest distance between the edge and the boundary curve at the
    /// same parameters.
    pub gap: f64,
    /// Which side of the patch it is: 0 and 1 the u-curves at the least and greatest v, 2 and 3
    /// the v-curves at the least and greatest u.
    pub side: usize,
}

/// The pcurve of an edge that is a whole boundary curve of the spline patch `surface`, with a
/// proved bound on its gap, or `None` where that cannot be proved within `cap` mm (another
/// surface, a periodic patch, an edge that is not a whole line or B-spline curve, one that lies
/// on no boundary). A pair with no closed form here (a rational curve on a side of another
/// degree) gets its line from [`boundary_paced`].
///
/// The four boundary curves of the patch are its end iso-curves, which are copies of control
/// rows. Each is put on the edge's interval by an affine map of its knots (a B-spline's own
/// reparametrisation, exact up to the rounding of the knots, which is added to the bound),
/// in each direction, and the edge is compared with it at the same parameters by
/// [`certified_distance`] (a convex-hull bound over common Bézier pieces, every rounding of it
/// included). The pcurve is then the straight (u, v) line between the boundary's ends on the
/// edge's own parameter, the lift of which is that curve. A bound past `cap` is not a proof.
///
/// # Errors
/// [`Error::Invalid`] for a malformed surface or curve, an interval that is not finite and
/// increasing, or a `cap` that is not positive and finite. Nothing else is an error: a proof that
/// fails is `Ok(None)`, and the caller carries on as it would without one.
pub fn boundary_iso(
    surface: &Surface,
    curve: &Curve,
    interval: [f64; 2],
    cap: f64,
) -> Result<Option<BoundaryIso>> {
    let [t0, t1] = interval;
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if !(t0.is_finite() && t1.is_finite() && t0 < t1 && cap.is_finite() && cap > 0.0) {
        return Err(Error::Invalid(format!(
            "boundary pcurve of [{t0}, {t1}] within {cap}"
        )));
    }
    super::check::surface(surface).map_err(|e| Error::Invalid(e.to_string()))?;
    check_boundary_curve(curve)?;
    Ok(match SurfaceEval::new(surface)? {
        SurfaceEval::Eval(EvalSurface::Nurbs(n), _) => {
            check_boundary_net(&n)?;
            // No face box here: any side of the patch is a candidate.
            boundary_of(&n, curve, interval, cap, None, Along::Closed, None)?
        }
        _ => None,
    })
}

/// The line along a whole boundary curve of the spline patch `surface` at the pace of an edge
/// that has no closed form there ([`boundary_iso`]): a rational edge or boundary but for two of
/// one degree (a circle's quadratic on a loft's quartic row), mapped by the proved
/// piecewise-linear map (`boundary_reparam`), with its proved gap, within the policy's cap of
/// 10⁻³ mm. `None` where there is none. For a caller that has another pcurve of the edge (the
/// kernel's trim) and takes this line only where it is proved closer than that one: the line
/// leaves the edge up to its gap, often more than the trim a kernel fits.
///
/// # Errors
/// As [`boundary_iso`]; [`Error::Cancelled`] where `cancel` stopped the proof, which polls it on
/// each piece.
pub fn boundary_paced(
    surface: &Surface,
    curve: &Curve,
    interval: [f64; 2],
    cancel: Option<&CancelToken>,
) -> Result<Option<BoundaryIso>> {
    let [t0, t1] = interval;
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return Err(Error::Invalid(format!("boundary pcurve of [{t0}, {t1}]")));
    }
    super::check::surface(surface).map_err(|e| Error::Invalid(e.to_string()))?;
    check_boundary_curve(curve)?;
    Ok(match SurfaceEval::new(surface)? {
        SurfaceEval::Eval(EvalSurface::Nurbs(n), _) => {
            check_boundary_net(&n)?;
            let cap = BOUNDARY_GAP_CAP;
            boundary_of(&n, curve, interval, cap, None, Along::Paced, cancel)?
        }
        _ => None,
    })
}

/// How far a pcurve's control points may stray from a side of their patch's box, as a share of
/// 1 + the box's range, for [`near_side`]: a pcurve made for an edge that is itself a fit strays
/// by the fits' accuracy (2 x 10⁻⁸ on a box of [0, 1], on an offset of a lofted sheet).
const SIDE_BAND: f64 = 1e-7;

/// The farthest (mm) the patch at such a pcurve may be from its boundary curve on that side: a
/// hundredth of 0.001 mm, so a cut that close to a side stays a trim.
const SIDE_GAP: f64 = 1e-5;

/// The side of the clamped polynomial patch `surface`'s box that `pcurve` runs along to a fit's
/// accuracy, or `None`.
///
/// All the pcurve's control points are within 10⁻⁷ of the side, as a share of 1 + the box's
/// range across it, so by their convex hull the whole pcurve is, and the patch at the pcurve is
/// within 10⁻⁵ mm of the patch's boundary curve on that side: the farthest control point's
/// distance from the side, times the largest control point of the derivative across the side in
/// the patch's last knot span there, which by the convex hull bounds that derivative.
///
/// `None` for a surface that is not a clamped polynomial spline, a pcurve that is not a
/// polynomial spline, and a pcurve that no side holds so.
#[must_use]
pub fn near_side(surface: &Surface, pcurve: &Curve2) -> Option<BoxSide> {
    let Surface::Spline {
        u_knots,
        v_knots,
        points,
    } = surface
    else {
        return None;
    };
    let Curve2::Spline { points: uv, .. } = pcurve else {
        return None;
    };
    let counts = [points.len(), points.first()?.len()];
    BoxSide::ALL.into_iter().find(|&side| {
        // the parameter held on the side (0 for u, 1 for v), and whether at its range's end
        let (held, high) = match side {
            BoxSide::UMin => (0, false),
            BoxSide::UMax => (0, true),
            BoxSide::VMin => (1, false),
            BoxSide::VMax => (1, true),
        };
        let within = || -> Option<bool> {
            let knots: &[f64] = if held == 0 { u_knots } else { v_knots };
            let (&count, &along) = (counts.get(held)?, counts.get(1 - held)?);
            let degree = knots.len().checked_sub(count.checked_add(1)?)?;
            let (lo, hi) = (*knots.first()?, *knots.last()?);
            let clamped = degree > 0
                && degree < count
                && knots.get(degree) == Some(&lo)
                && knots.get(count) == Some(&hi);
            if !clamped {
                return None;
            }
            let (at, span) = if high {
                (hi, hi - knots.get(count - 1)?)
            } else {
                (lo, knots.get(degree + 1)? - lo)
            };
            let band = SIDE_BAND * (1.0 + (hi - lo));
            let off = uv.iter().try_fold(0.0_f64, |most, x| {
                let off = (x.get(held)? - at).abs();
                (off <= band && off <= span).then(|| most.max(off))
            })?;
            let first = if high { count - 1 - degree } else { 0 };
            let order = f64::from(u32::try_from(degree).ok()?);
            let mut speed = 0.0_f64;
            for j in first..first + degree {
                let width = knots.get(j + degree + 1)? - knots.get(j + 1)?;
                #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
                if !(width > 0.0) {
                    return None;
                }
                for i in 0..along {
                    let point = |across: usize| {
                        let (row, column) = if held == 0 { (across, i) } else { (i, across) };
                        points
                            .get(row)?
                            .get(column)
                            .map(|&[x, y, z]| Vec3::new(x, y, z))
                    };
                    speed = speed.max(order * point(j)?.dist(point(j + 1)?) / width);
                }
            }
            Some(off * speed <= SIDE_GAP)
        };
        within() == Some(true)
    })
}

/// A curve record the boundary proofs take: well formed, every number finite.
fn check_boundary_curve(curve: &Curve) -> Result<()> {
    super::check::curve(curve).map_err(|e| Error::Invalid(e.to_string()))?;
    let finite = match curve {
        Curve::Line { start, end } => start.iter().chain(end).all(|x| x.is_finite()),
        Curve::Spline { knots, points } => {
            knots.iter().all(|x| x.is_finite()) && points.iter().flatten().all(|x| x.is_finite())
        }
        _ => true,
    };
    if !finite {
        return Err(Error::Invalid(
            "boundary pcurve of a curve with a number not finite".into(),
        ));
    }
    Ok(())
}

/// A patch the boundary proofs take: every number of its net and knots finite.
fn check_boundary_net(n: &Nurbs) -> Result<()> {
    let finite = n.ctrl().iter().flatten().all(|x| x.is_finite())
        && n.knots().iter().flatten().all(|x| x.is_finite());
    if !finite {
        return Err(Error::Invalid(
            "boundary pcurve on a patch with a number not finite".into(),
        ));
    }
    Ok(())
}

/// The proved gap (mm) of an edge `curve` on its `interval` that is a whole boundary curve of
/// the polynomial patch `surface`, where the straight line along that boundary is then the
/// pcurve [`exact_pcurves`] takes for it, and `None` where it is not.
///
/// The importer raises an edge's tolerance to cover the gap `margin` times (`covered`, never
/// lowered from `tolerance`, the largest of the face's and the edge's) before it asks for pcurves,
/// and asks within `covered`: this is the one question of both. The bound is [`boundary_iso`]'s
/// within `max_tolerance / margin` (and 10⁻³ mm, [`BOUNDARY_GAP_CAP`]), and the answer is `Some` only where `covered` is within
/// `max_tolerance` (and within the most an edge's tolerance is ever honoured at, 10³ mm, as
/// [`pcurves`] reads it) and the line, taken at `covered` exactly as `exact_pcurves` takes it (the
/// proof again within half of it, then the lift checked against the edge), is accepted: a
/// tolerance raised for a line that is then not taken would hold the edge and its vertices wider
/// than the kernel's pcurves ask. This is the per-edge primitive; [`boundary_covers`] asks it of
/// a whole face.
///
/// # Errors
/// [`Error::Invalid`] for a malformed surface or curve, an interval that is not finite and
/// increasing, or a `tolerance`, `margin` or `max_tolerance` that is not positive and finite.
pub fn boundary_covered(
    surface: &Surface,
    curve: &Curve,
    interval: [f64; 2],
    tolerance: f64,
    margin: f64,
    max_tolerance: f64,
) -> Result<Option<f64>> {
    check_cover_numbers(tolerance, margin, max_tolerance)?;
    super::check::surface(surface).map_err(|e| Error::Invalid(e.to_string()))?;
    let on = On::new(surface)?;
    if let SurfaceEval::Eval(EvalSurface::Nurbs(n), _) = &on.surface {
        check_boundary_net(n)?;
    }
    Ok(covered_on(
        &on,
        curve,
        interval,
        tolerance,
        margin,
        max_tolerance,
        BOUNDARY_GAP_CAP,
    )?
    .map(|(gap, _)| gap))
}

#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
fn check_cover_numbers(tolerance: f64, margin: f64, max_tolerance: f64) -> Result<()> {
    if !([tolerance, margin, max_tolerance]
        .iter()
        .all(|x| x.is_finite() && *x > 0.0))
    {
        return Err(Error::Invalid(format!(
            "boundary cover of tolerance {tolerance}, margin {margin}, at most {max_tolerance}"
        )));
    }
    Ok(())
}

/// [`boundary_covered`] on a prepared surface (whose net is checked by the caller), with the side
/// of the patch the line runs along.
fn covered_on(
    on: &On,
    curve: &Curve,
    interval: [f64; 2],
    tolerance: f64,
    margin: f64,
    max_tolerance: f64,
    gap_cap: f64,
) -> Result<Option<(f64, usize)>> {
    let [t0, t1] = interval;
    let cap = (max_tolerance / margin).min(gap_cap);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if !(t0.is_finite() && t1.is_finite() && t0 < t1 && cap.is_finite() && cap > 0.0) {
        return Err(Error::Invalid(format!(
            "boundary pcurve of [{t0}, {t1}] within {cap}"
        )));
    }
    check_boundary_curve(curve)?;
    let SurfaceEval::Eval(EvalSurface::Nurbs(n), _) = &on.surface else {
        return Ok(None);
    };
    let Some(found) = boundary_of(n, curve, interval, cap, on.face, Along::Closed, None)? else {
        return Ok(None);
    };
    let covered = tolerance.max(margin * found.gap);
    if covered > max_tolerance.min(MAX_EDGE_TOLERANCE) {
        return Ok(None);
    }
    let eval = CurveEval::new(curve)?;
    Ok(on
        .boundary_line(curve, &eval, interval, covered)
        .map(|b| (found.gap, b.side)))
}

/// The proved gaps of a face's uses, where the face is the whole polynomial patch `surface`: its
/// four edges each the whole of one of the patch's four boundary curves, one use of each, every
/// one [covered](boundary_covered) at its own `tolerance` (the one the importer asks at: the
/// largest of the face's and its edge's), in `uses`' order. `None` for anything else: not exactly
/// four uses, an edge used twice, two edges on one side, a side with no edge, a use the per-edge
/// proof does not cover, a surface that is not a polynomial spline patch, or (where `domain`, the
/// face's parameter box, is given) a box that is not the patch's whole natural box within
/// 10⁻⁹ (1 + its range): a trimmed face, whose edges may run along the boundary where the trim
/// does not. A given `domain` also drops, before the sides are ranked, the sides it excludes.
///
/// The surface is checked and prepared once for the face's uses. The honest limit: with no
/// `domain` a face of four uses on the four natural sides is read as the whole patch, and a
/// sliver face whose trim lies within the proof cap (10⁻³ mm) of a natural side cannot be told apart from
/// exporter rounding.
///
/// # Errors
/// [`Error::Invalid`] for a malformed surface or curve, an interval that is not finite and
/// increasing, or a tolerance, `margin` or `max_tolerance` that is not positive and finite.
pub fn boundary_covers(
    surface: &Surface,
    uses: &[EdgeUse<'_>],
    domain: Option<[[f64; 2]; 2]>,
    margin: f64,
    max_tolerance: f64,
) -> Result<Option<Vec<f64>>> {
    for u in uses {
        check_cover_numbers(u.tolerance, margin, max_tolerance)?;
    }
    check_cover_numbers(1.0, margin, max_tolerance)?;
    super::check::surface(surface).map_err(|e| Error::Invalid(e.to_string()))?;
    let on = On::new(surface)?.within(domain);
    let SurfaceEval::Eval(EvalSurface::Nurbs(n), _) = &on.surface else {
        return Ok(None);
    };
    check_boundary_net(n)?;
    // A side collapsed to a point has no edge (a corner patch of a rounded cube is a net with
    // one such side): the face's uses are the other sides, each once.
    let Some(collapsed) = collapsed_sides(n) else {
        return Ok(None);
    };
    let flat = collapsed.iter().filter(|c| **c).count();
    if flat > 1 || uses.len() != 4 - flat {
        return Ok(None);
    }
    if let Some(b) = domain {
        let Some(natural) = n.nl_surface().and_then(patch_box) else {
            return Ok(None);
        };
        let same = b.iter().zip(natural).all(|(x, r)| {
            let pad = box_pad(r);
            (x[0] - r[0]).abs() <= pad && (x[1] - r[1]).abs() <= pad
        });
        if !same {
            return Ok(None);
        }
    }
    let (mut edges, mut sides, mut gaps) = (Vec::new(), collapsed, Vec::new());
    for u in uses {
        if edges.contains(&u.edge) {
            return Ok(None);
        }
        edges.push(u.edge);
        let Some((gap, side)) = covered_on(
            &on,
            u.curve,
            u.interval,
            u.tolerance,
            margin,
            max_tolerance,
            BOUNDARY_GAP_CAP,
        )?
        else {
            return Ok(None);
        };
        match sides.get_mut(side) {
            Some(seen) if !*seen => *seen = true,
            _ => return Ok(None),
        }
        gaps.push(gap);
    }
    Ok(Some(gaps))
}

/// Which of a clamped patch's four natural sides (in [`boundary_of`]'s order: the u-curve at
/// the start of v, at its end, the v-curve at the start of u, at its end) is a single point,
/// via [`NlSurface::clamped_collapsed_side`] at `10⁻⁹ + 4 ε |p|` mm (covering one-point
/// rounding at large coordinates while keeping tiny non-collapsed edges such as 10⁻⁵ mm at
/// 10⁶ mm uncollapsed). `None` for a patch that is not clamped.
fn collapsed_sides(n: &Nurbs) -> Option<[bool; 4]> {
    use crate::nurbs::srf_basic::NetSide;

    let nl = n.nl_surface()?;
    let _ = patch_box(nl)?;
    let (nu, nv) = (nl.n(), nl.m());
    let side_tol = |i: usize, j: usize| -> Option<f64> {
        let p = point_of(&nl.cpt(i, j).ok()?)?;
        let scale = p.x.abs().max(p.y.abs()).max(p.z.abs());
        Some(1e-9 + 4.0 * f64::EPSILON * scale)
    };
    Some([
        nl.clamped_collapsed_side(NetSide::VMin, None, side_tol(0, 0)?)
            .is_some(),
        nl.clamped_collapsed_side(NetSide::VMax, None, side_tol(0, nv)?)
            .is_some(),
        nl.clamped_collapsed_side(NetSide::UMin, None, side_tol(0, 0)?)
            .is_some(),
        nl.clamped_collapsed_side(NetSide::UMax, None, side_tol(nu, 0)?)
            .is_some(),
    ])
}

/// How far outside a parameter range of a box a parameter is still inside it, as
/// [`On::project_in`] pads.
fn box_pad(r: [f64; 2]) -> f64 {
    1e-9 * (1.0 + (r[1] - r[0]).abs())
}

/// A clamped patch's natural parameter box, u then v: its knots' ends, each end knot repeated
/// as often as its degree needs, so that the boundary is a copy of a control row.
fn patch_box(nl: &NlSurface) -> Option<[[f64; 2]; 2]> {
    let (p, q) = nl.degrees();
    let ends = |k: &[f64], d: usize| -> Option<[f64; 2]> {
        let (a, b) = (*k.first()?, *k.last()?);
        let clamped =
            k.get(d) == Some(&a) && k.len().checked_sub(d + 1).and_then(|i| k.get(i)) == Some(&b);
        (clamped && a < b).then_some([a, b])
    };
    Some([ends(nl.u_knots(), p)?, ends(nl.v_knots(), q)?])
}

/// [`boundary_iso`] on a patch already evaluated, the numbers checked, with the sides outside
/// the face's parameter box `face` (where it has one) dropped before they are ranked: the lines
/// `along` names.
///
/// # Errors
/// [`Error::Cancelled`] where `cancel` stopped the proof of a map at the edge's pace.
fn boundary_of(
    n: &Nurbs,
    curve: &Curve,
    [t0, t1]: [f64; 2],
    cap: f64,
    face: Option<[[f64; 2]; 2]>,
    along: Along,
    cancel: Option<&CancelToken>,
) -> Result<Option<BoundaryIso>> {
    // A periodic direction has no boundary to be the edge of (its two ends are one curve, and
    // the loop's pcurves run round it).
    if n.closed().iter().any(|c| *c) {
        return Ok(None);
    }
    if n.count().iter().any(|c| *c > MAX_BOUNDARY_POINTS) {
        return Ok(None);
    }
    let Some(nl) = n.nl_surface() else {
        return Ok(None);
    };
    let Some((edge, moved)) = edge_form(curve, [t0, t1]) else {
        return Ok(None);
    };
    // Clamped, so the boundary is the knots' ends and its extraction a copy.
    let Some([[u0, u1], [v0, v1]]) = patch_box(nl) else {
        return Ok(None);
    };
    let inside = |q: [f64; 2]| {
        face.is_none_or(|b| {
            q.iter()
                .zip(b)
                .all(|(x, r)| *x >= r[0] - box_pad(r) && *x <= r[1] + box_pad(r))
        })
    };
    let sides = [
        (Direction::U, v0, [u0, v0], [u1, v0]),
        (Direction::U, v1, [u0, v1], [u1, v1]),
        (Direction::V, u0, [u0, v0], [u0, v1]),
        (Direction::V, u1, [u1, v0], [u1, v1]),
    ];
    // The edge's ends: its curve's own where the interval reaches them.
    let end = |t: f64, knot: Option<&f64>, own: Option<&CPoint>| {
        if knot == Some(&t) {
            point_of(own?)
        } else {
            edge.derivs(t, Side::Left, 0).ok()?.first().copied()
        }
    };
    let (Some(e0), Some(e1)) = (
        end(t0, edge.knots().first(), edge.cpts().first()),
        end(t1, edge.knots().last(), edge.cpts().last()),
    ) else {
        return Ok(None);
    };
    let mut best: Option<BoundaryIso> = None;
    for (side, (dir, at, a, b)) in sides.into_iter().enumerate() {
        // A side the face's box does not hold is no boundary of the face.
        if !(inside(a) && inside(b)) {
            continue;
        }
        let Ok(iso) = extract_iso_crv(nl, at, dir) else {
            continue;
        };
        let iso = unit_weighted(iso);
        let (Some(i0), Some(i1)) = (
            iso.cpts().first().and_then(point_of),
            iso.cpts().last().and_then(point_of),
        ) else {
            return Ok(None);
        };
        for reversed in [false, true] {
            // Ends first: a boundary whose ends are not the edge's is not proved.
            let (s, e) = if reversed { (i1, i0) } else { (i0, i1) };
            if !(s.dist(e0) <= cap && e.dist(e1) <= cap) {
                continue;
            }
            let rational = edge.is_rational() || iso.is_rational();
            let mobius = edge.is_rational() && iso.is_rational() && edge.degree() == iso.degree();
            let found = match along {
                Along::Closed => {
                    let proved = if rational {
                        rational_gap_of(&edge, &iso, reversed, [t0, t1])
                    } else {
                        boundary_gap_of(&edge, moved, &iso, reversed, [t0, t1])
                    };
                    // The straight line at the edge's own pace where it is proved; failing that
                    // (an edge that lies on the boundary at a pace of its own is far from it at
                    // equal parameter), the line along the boundary with the pace the edge has:
                    // [`mobius`] for two rational curves of one degree, [`reparametrised`] for two
                    // polynomial ones. Any other pair has no closed form: the kernel's trims make
                    // its pcurve, and a caller that finds that too far asks [`Along::Paced`].
                    let line = proved.filter(|g| *g <= cap).map(|gap| {
                        let (from, to) = if reversed { (b, a) } else { (a, b) };
                        (
                            gap,
                            Curve2::Spline {
                                knots: vec![t0, t0, t1, t1],
                                points: vec![from, to],
                            },
                        )
                    });
                    if line.is_some() {
                        line
                    } else if mobius {
                        // The exact Möbius map, alone (where it has none, nothing).
                        let natural = [[u0, u1], [v0, v1]];
                        pace_across(nl, dir, at).and_then(|across| {
                            rational_along(
                                &edge,
                                &iso,
                                reversed,
                                [t0, t1],
                                (dir, at, across),
                                natural,
                            )
                        })
                    } else if rational {
                        None
                    } else {
                        paced(&edge, &iso, reversed, [t0, t1], (dir, at), moved, None)?
                    }
                }
                // The proved piecewise-linear map of every pair with a rational curve that the
                // Möbius map does not take (a circle's quadratic on a loft's quartic row).
                Along::Paced if rational && !mobius => {
                    paced(&edge, &iso, reversed, [t0, t1], (dir, at), moved, cancel)?
                }
                Along::Paced => None,
            };
            let Some((gap, pcurve)) = found else {
                continue;
            };
            if gap <= cap && best.as_ref().is_none_or(|b| gap < b.gap) {
                best = Some(BoundaryIso { pcurve, gap, side });
            }
        }
    }
    Ok(best)
}

/// The line along the boundary curve `iso` (the parameter of the other direction than `dir` held
/// at `at`) with the pace `edge` has ([`reparametrised`]), and its gap with the edge's move onto
/// its interval added. Asked at the policy's own cap whatever the caller's, so one answer serves
/// every ask of the edge; the caller's cap is applied to it after.
///
/// # Errors
/// [`Error::Cancelled`] where `cancel` stopped the proof (its only error).
fn paced(
    edge: &NlCurve,
    iso: &NlCurve,
    reversed: bool,
    [t0, t1]: [f64; 2],
    (dir, at): (Direction, f64),
    moved: f64,
    cancel: Option<&CancelToken>,
) -> Result<Option<(f64, Curve2)>> {
    let found = reparametrised(edge, iso, reversed, [t0, t1], BOUNDARY_GAP_CAP, cancel)
        .map_err(|_| Error::Cancelled)?;
    Ok(found.map(|r| {
        let gap = (r.gap + moved) * (1.0 + gamma(2));
        let points: Vec<[f64; 2]> = r
            .iso
            .iter()
            .map(|g| {
                if dir == Direction::U {
                    [*g, at]
                } else {
                    [at, *g]
                }
            })
            .collect();
        let mut knots = vec![t0];
        knots.extend(&r.params);
        knots.push(t1);
        (gap, Curve2::Spline { knots, points })
    }))
}

/// Which lines along a patch's side [`boundary_of`] looks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Along {
    /// The closed forms: the straight line at the edge's own pace, the exact Möbius map of two
    /// rational curves of one degree, and the proved piecewise-linear map of two polynomial
    /// ones. The pcurves the closed forms and the importer's cover take before any kernel trim.
    Closed,
    /// The proved piecewise-linear map of any other pair with a rational curve: a line for a
    /// caller that has another pcurve of the edge and takes this one only where it is the closer
    /// ([`boundary_paced`]).
    Paced,
}

/// The pcurve of a rational edge along the boundary curve `iso` (the parameter of the other
/// direction than `dir` held at `at`, across which the patch moves at most `across` mm a unit) at
/// the edge's own pace, and its proved gap: a rational spline of degree 1 ([`mobius`]). A rim held
/// as a circle on a face whose net writes the circle as arcs (#33440).
///
/// Claim: the gap bounds the edge's distance from the lift of the pcurve *as stored*, its numbers
/// taken as the real numbers they are.
///
/// Proof. [`mobius`] bounds the edge against the lift of the map through its own breaks `x_k`,
/// `at` held exactly. A stored point is `h / w_k` with `h` a double near `x_k w_k`, off `x_k` by
/// `ε_k = |x_k w_k - h| / w_k`. The numerator is the remainder of a rounded product, a double (but
/// for an underflow, allowed for by four subnormal steps), so one fused multiply-add gives it
/// exactly and the quotient rounds once. The pcurve's weights are positive, so at every parameter
/// each coordinate is a convex combination of its stored values, off the intended one by at most
/// the largest `ε_k` of that coordinate. The boundary moves at most [`Mobius`]' `pace` a unit of
/// its parameter and the patch at most `across` a unit of the other, so the lift moves by at most
/// `ε pace + ε' across`, `ε` and `ε'` the largest of the running and of the held coordinate. The
/// sum is rounded up by `γ₈`. The term is nothing on knots near zero (1e-13 mm) and what counts on
/// knots far from zero against their spacing (1e-6 mm at 1e6 with a span of 0.01 and 0.3 m).
fn rational_along(
    edge: &NlCurve,
    iso: &NlCurve,
    reversed: bool,
    interval: [f64; 2],
    (dir, at, across): (Direction, f64, f64),
    [ru, rv]: [[f64; 2]; 2],
) -> Option<(f64, Curve2)> {
    let m = mobius(edge, iso, reversed, interval)?;
    // `x` times the weight `w`, as the double that divided by `w` is `x` again where there is
    // one, else inside the patch's range: a rounded product may land a unit past the patch.
    let weighted = |x: f64, w: f64, [lo, hi]: [f64; 2]| {
        let h = x * w;
        let near = [h, next_down(h), next_up(h)];
        let found = near.into_iter().find(|h| h / w == x);
        found
            .or_else(|| near.into_iter().find(|h| h / w >= lo && h / w <= hi))
            .unwrap_or(h)
    };
    let off = |x: f64, h: f64, w: f64| {
        if x == 0.0 && h == 0.0 {
            0.0
        } else {
            (x.mul_add(w, -h).abs() + 4.0 * f64::from_bits(1)) / w
        }
    };
    let (mut off_run, mut off_held) = (0.0_f64, 0.0_f64);
    let mut homogeneous = Vec::new();
    for (g, w) in m.iso.iter().zip(&m.weights) {
        let (run_range, held_range) = if dir == Direction::U {
            (ru, rv)
        } else {
            (rv, ru)
        };
        let (run, held) = (weighted(*g, *w, run_range), weighted(at, *w, held_range));
        off_run = off_run.max(off(*g, run, *w));
        off_held = off_held.max(off(at, held, *w));
        homogeneous.push(if dir == Direction::U {
            [run, held, *w]
        } else {
            [held, run, *w]
        });
    }
    let gap = (m.gap + off_run * m.pace + off_held * across) * (1.0 + gamma(8));
    // What the B-rep record takes of a pcurve (`cad_values::brep`): weights of 1e-12 or more, and
    // no number past 1e12. Two curves whose weights run apart by more than that have no pcurve
    // here, as one whose gap is too large.
    let fits = homogeneous
        .iter()
        .all(|q| q[2] >= 1e-12 && q.iter().all(|x| x.abs() <= 1e12));
    if !(gap.is_finite() && fits) {
        return None;
    }
    let mut knots = vec![*m.params.first()?];
    knots.extend(&m.params);
    knots.push(*m.params.last()?);
    Some((gap, Curve2::RationalSpline { knots, homogeneous }))
}

/// The most (mm) the clamped patch `nl` moves per unit of the parameter that is held at its end
/// `at` along the side running in `dir`, in the knot span at that end.
///
/// With the running parameter fixed the patch is a rational B-spline of degree `q` in the held
/// one, `C = Σ N_j w_j P_j / D`: each `P_j` in the hull of the net, each `w_j` within its weights
/// `[w_min, w_max]`. Then `C' = Σ N_j' w_j (P_j - C) / D`, `D ≥ w_min`, and by the derivative
/// formula of B-splines `Σ |N_j'| ≤ 2 q / g`, `g` the width of the span the parameter is in. No
/// two points of the hull are farther apart than twice the farthest of the net from its first, so
/// `|C'| ≤ 2 q (w_max / w_min) 2 R / g`, rounded up.
fn pace_across(nl: &NlSurface, dir: Direction, at: f64) -> Option<f64> {
    let (p, q) = nl.degrees();
    let (degree, knots) = if dir == Direction::U {
        (q, nl.v_knots())
    } else {
        (p, nl.u_knots())
    };
    let width = knots
        .iter()
        .map(|k| (k - at).abs())
        .filter(|g| *g > 0.0)
        .fold(f64::INFINITY, f64::min);
    let first = point_of(&nl.cpt(0, 0).ok()?)?;
    let (mut reach, mut least, mut most) = (0.0_f64, f64::INFINITY, 0.0_f64);
    for i in 0..=nl.n() {
        for j in 0..=nl.m() {
            let c = nl.cpt(i, j).ok()?;
            let (at, w) = (point_of(&c)?, if c.w == NOW { 1.0 } else { c.w });
            reach = reach.max(norm_up(at.x - first.x, at.y - first.y, at.z - first.z)?);
            (least, most) = (least.min(w), most.max(w));
        }
    }
    let pace = 4.0 * degree as f64 * (most / least) * reach / width * (1.0 + gamma(16));
    pace.is_finite().then_some(pace)
}

/// A curve whose weights are all exactly 1 as the polynomial curve it is (the weighted
/// coordinates are the coordinates, so nothing is computed): the boundary of a rational patch
/// along a direction in which it is not rational is such a curve.
fn unit_weighted(c: NlCurve) -> NlCurve {
    if !(c.is_rational() && c.cpts().iter().all(|p| p.w == 1.0)) {
        return c;
    }
    let pw = c
        .cpts()
        .iter()
        .map(|p| CPoint::new(p.x, p.y, p.z, NOW))
        .collect();
    NlCurve::new(pw, c.degree(), c.knots().to_vec()).unwrap_or(c)
}

/// A control point's Cartesian position: its weighted coordinates over its weight where it has
/// one (which must be positive and finite).
fn point_of(p: &CPoint) -> Option<Vec3> {
    if p.w == NOW {
        return Some(Vec3::new(p.x, p.y, p.z));
    }
    if !(p.w.is_finite() && p.w > 0.0) {
        return None;
    }
    Some(Vec3::new(p.x / p.w, p.y / p.w, p.z / p.w))
}

/// The edge's curve as a polynomial NLib curve over exactly `[t0, t1]`, and the most (mm) that
/// forming it moved it. `None` for any record but a line, a B-spline that covers `[t0, t1]` as
/// its whole domain, or a rational one that covers `[t0, t1]`, given whole (its domain may be
/// longer: a part arc on its circle's form).
///
/// Claim: the formed curve is within `moved` of the record at every parameter of `[t0, t1]`.
///
/// Proof. A spline is its own: `moved = 0`. A line is `L(t) = a + t (b − a)`, affine in `t`, so
/// the degree-1 spline through `L(t0)` and `L(t1)` on `[t0, t1]` is `L` exactly, and the formed
/// curve, through the two points as computed, is off `L` by at most the larger of the two points'
/// errors (a convex combination of two points each off by `e` is off by at most `e`). Where `t`
/// is 0 or 1 the point is the line's own end, so a whole line is exact. Otherwise each
/// coordinate is `fl(a + fl(t · fl(b − a)))`: with `S` the largest coordinate of the ends,
/// `|b − a| ≤ 2 S`, and the three roundings leave an error of at most
/// `|t| |b − a| γ₂ + u |a + t (b − a)| (1 + γ₂) ≤ S (1 + 2 |t|) γ₃`
/// (`γ₂ + u (1 + γ₂) ≤ γ₃`, Higham's `γ_n`, docs/definitions-and-certificates.md §4.4). The norm of
/// three such errors is at most `√3` of one, `√3 γ₃ ≤ 2 γ₄`: `moved` is `2 γ₄ S (1 + 2 max |t|)`,
/// plus the absolute error of an underflowed product, `2⁻¹⁰⁷⁴` a coordinate, taken as four
/// subnormal steps.
fn edge_form(curve: &Curve, [t0, t1]: [f64; 2]) -> Option<(NlCurve, f64)> {
    // A rational spline is its own too: its homogeneous coefficients are the NLib curve's.
    if let Curve::RationalSpline { knots, homogeneous } = curve {
        if homogeneous.len() > MAX_BOUNDARY_POINTS {
            return None;
        }
        let degree = knots.len().checked_sub(homogeneous.len() + 1)?;
        // An arc's form may run past the arc (it stands on the quarter grid of its circle).
        let covers =
            knots.first().is_some_and(|a| *a <= t0) && knots.last().is_some_and(|b| *b >= t1);
        if degree == 0 || !covers {
            return None;
        }
        let pw = homogeneous
            .iter()
            .map(|&[x, y, z, w]| CPoint::new(x, y, z, w))
            .collect();
        return Some((NlCurve::new(pw, degree, knots.clone()).ok()?, 0.0));
    }
    let (knots, points, moved) = match curve {
        Curve::Line { start, end } => {
            let at = |t: f64| -> [f64; 3] {
                if t == 0. {
                    *start
                } else if t == 1. {
                    *end
                } else {
                    std::array::from_fn(|k| {
                        let (a, b) = (
                            start.get(k).copied().unwrap_or(0.),
                            end.get(k).copied().unwrap_or(0.),
                        );
                        a + t * (b - a)
                    })
                }
            };
            let size = start.iter().chain(end).fold(0.0_f64, |m, x| m.max(x.abs()));
            let reach = 1.0 + 2.0 * t0.abs().max(t1.abs());
            let moved = if [t0, t1].iter().all(|t| *t == 0. || *t == 1.) {
                0.0
            } else {
                // Per coordinate, and the norm of three of them.
                2.0 * gamma(4) * size * reach + 4.0 * f64::from_bits(1)
            };
            (vec![t0, t0, t1, t1], vec![at(t0), at(t1)], moved)
        }
        Curve::Spline { knots, points } => (knots.clone(), points.clone(), 0.0),
        _ => return None,
    };
    if points.len() > MAX_BOUNDARY_POINTS {
        return None;
    }
    let degree = knots.len().checked_sub(points.len() + 1)?;
    if degree == 0 || knots.first() != Some(&t0) || knots.last() != Some(&t1) {
        return None;
    }
    let pw = points
        .iter()
        .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
        .collect();
    Some((NlCurve::new(pw, degree, knots).ok()?, moved))
}

/// A bound of how far moving every knot of a B-spline curve by at most `delta` moves the curve
/// (the control points kept): `None` where it cannot be formed (a degree of 0, knots that are not
/// finite and non-decreasing or do not fit the points, a `delta` that is not finite and
/// non-negative).
///
/// Claim (knot shift). Let `P₀ … Pₙ` be control points, `K` and `K′` non-decreasing knot vectors
/// of `n + p + 2` knots, both clamped (the end knots `p + 1`-fold) on one domain, with
/// `|K_j − K′_j| ≤ δ` for every `j`, and `C`, `C′` the degree-`p` curves of `P` on them. At every
/// `t` of the domain
///
/// `|C(t) − C′(t)| ≤ Σ_{i ∈ A(t)} |P_{i+1} − P_i| · min(1, p δ / g′_i)`,
///
/// `g′_i = K′_{i+p+1} − K′_{i+1}` and `A(t)` the legs `i` with
/// `K′_{i+1} − δ ≤ t ≤ K′_{i+p+1} + δ`. A leg with `g′_i = 0` counts its whole `|ΔPᵢ|`.
///
/// Proof. Write `N_m`, `N′_m` for the basis functions on `K`, `K′`; both sum to 1 on the domain
/// (clamped), so `Σ_m P_m (N_m − N′_m) = Σ_m (P_m − P₀)(N_m − N′_m)`, and summing by parts
/// `C − C′ = Σ_{i<n} (P_{i+1} − P_i) (R_i − R′_i)`, `R_i = Σ_{m>i} N_m`. By the derivative
/// formula of B-splines (The NURBS Book, 2nd ed., eq. 2.7) the sum telescopes:
/// `R_i′ = p N_{i+1,p−1} / (K_{i+p+1} − K_{i+1})`, which is the Curry–Schoenberg B-spline of the
/// knots `K_{i+1} … K_{i+p+1}`, a probability density; by the Hermite–Genocchi formula it is the
/// density of `X_i = Σ_j λ_j K_{i+1+j}`, `λ` uniform on the `p`-simplex. So `R_i(t) = P(X_i ≤ t)`
/// (checked on `p = 1, 2` with the Bézier knots), and with the same `λ` for `K′`,
/// `R′_i(t) = P(X′_i ≤ t)`, `|X_i − X′_i| ≤ Σ λ_j |K_j − K′_j| ≤ δ`. Hence
/// `R_i(t − δ) ≤ R′_i(t) ≤ R_i(t + δ)` and the same with the two swapped, so
/// `|R_i(t) − R′_i(t)| ≤ R′_i(t + δ) − R′_i(t) ≤ δ · sup (R′_i)′ ≤ p δ / g′_i` (`N ≤ 1`), and of
/// course at most 1. It vanishes unless `t` lies between the smallest of `K_{i+1}, K′_{i+1}` and
/// the largest of `K_{i+p+1}, K′_{i+p+1}`, inside the window of `A(t)`. ∎
///
/// So a knot error of `δ` moves a point by at most `δ |Q_i|`, `|Q_i| = p |ΔP_i| / g_i` the
/// derivative control point's magnitude, for each leg whose window holds `t`: `p` legs where no
/// knot lies within `2 δ` of `t`, and `p + r` with `r` knots there. That is the sense in which a
/// B-spline moves "at most `L` per unit of knot error", `L` the largest `|Q_i|`: per leg, and
/// the number of legs is `p` only away from knots (an estimate "`2 p L δ`", which this bound
/// replaced, was never proved, and is not claimed for knots that cluster: with more than `2 p`
/// windows over a point the proof above gives more terms, and none of the cases tried broke it).
/// Where a knot is `p + 1`-fold inside the domain, or the knots coincide to rounding, `g′` is 0 and
/// `|Q|` infinite: the leg then counts its whole `|ΔP_i|`, which no knot error can exceed, so
/// such a curve gets a (large) bound, not a refusal, and the cap then declines it.
///
/// Computing it. The windows' ends are non-decreasing in `i` (the knots are), so the largest
/// total weight over a point is found at a window's start, where the legs covering it are a
/// contiguous range found by two pointers, and its weight is a difference of prefix sums. Each
/// window is widened by `2 δ + 4 u M` (`M` the largest knot, so the rounding of its ends, at
/// most `u M`, cannot narrow it below `δ`; the windows are taken closed). Roundings: each leg's
/// length is `norm_up` of the coordinate differences, scaled by the largest so that nothing
/// underflows and rounded up (`γ₈`, its three subtractions included), the share is a subtraction
/// of knots, a product and a quotient (`γ₃`) and the weight one more product (`γ₁`), so each
/// weight is within `γ₁₂ ≤ γ₁₆` of its exact value, and the prefix sums add `γ_(n)` each side of a
/// difference: the result is `(best + 2 γ_(n+2) Σ w)(1 + γ₁₆)`, plus one subnormal step a leg for
/// a weight that underflows (a product with a share below one is the one thing `norm_up` does not
/// scale). A leg whose coordinates differ by so little that their squares underflow
/// is read as its true length, not as zero.
fn knot_shift_bound(points: &[CPoint], knots: &[f64], degree: usize, delta: f64) -> Option<f64> {
    let n = points.len();
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if degree == 0
        || n == 0
        || knots.len() != n.checked_add(degree)?.checked_add(1)?
        || !(delta >= 0.0 && delta.is_finite())
        || knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|w| w.first() > w.get(1))
    {
        return None;
    }
    let d = degree as f64;
    let big = knots.iter().fold(0.0_f64, |m, k| m.max(k.abs()));
    let slack = 2.0 * delta + 4.0 * UNIT * big;
    let (mut lo, mut hi, mut weight) = (Vec::new(), Vec::new(), Vec::new());
    for (i, w) in points.windows(2).enumerate() {
        let (c, e) = (w.first()?, w.get(1)?);
        // Scaled and rounded up, so a leg of tiny coordinates is not read as zero.
        let step = norm_up(e.x - c.x, e.y - c.y, e.z - c.z)?;
        let (first, last) = (*knots.get(i + 1)?, *knots.get(i + degree + 1)?);
        let gap = last - first;
        let share = if gap > 0.0 {
            (d * delta / gap).min(1.0)
        } else {
            1.0
        };
        lo.push(first - slack);
        hi.push(last + slack);
        weight.push(step * share);
    }
    let legs = weight.len();
    let mut prefix = Vec::new();
    prefix.push(0.0_f64);
    for (i, w) in weight.iter().enumerate() {
        prefix.push(prefix.get(i)? + w);
    }
    let total = *prefix.last()?;
    let (mut from, mut to, mut best) = (0, 0, 0.0_f64);
    for start in lo.iter().copied() {
        while hi.get(from).is_some_and(|h| *h < start) {
            from += 1;
        }
        while lo.get(to).is_some_and(|l| *l <= start) {
            to += 1;
        }
        best = best.max(prefix.get(to)? - prefix.get(from)?);
    }
    let bound = (best + 2.0 * gamma(legs + 2) * total) * (1.0 + gamma(16))
        + 4.0 * f64::from_bits(1) * legs as f64;
    bound.is_finite().then_some(bound)
}

/// A proved bound of the distance between `edge` and the boundary curve `iso` put on `edge`'s
/// interval (reversed, or as it runs), at every parameter of the interval; `None` where it
/// cannot be formed.
///
/// Claim: for every `t` of `[t₀, t₁]`, `|edge(t) − S(line(t))| ≤ bound`, `S` the patch and `line`
/// the straight (u, v) pcurve of [`boundary_of`]. That line is affine in `t` between the
/// boundary's ends, so `S(line(t)) = iso(s(t))`, `s` the exact affine map of `[t₀, t₁]` onto
/// the iso's knot range (the iso is the patch's end row, a boundary of a clamped patch).
/// By the triangle inequality the bound is the sum of
///
/// 1. `moved` ([`edge_form`]): the edge's record against the curve formed from it;
/// 2. `certified`: [`certified_distance`] of that curve and `placed`, the iso's control row on
///    the knots as computed by the affine map (every rounding of the refinement and the
///    comparison is inside it, `nurbs::crv_deviation`);
/// 3. `shifted`: `placed` against the same row on the exactly mapped knots, which is
///    `iso ∘ s` (a B-spline's affine reparametrisation is its knots' image, exactly);
/// 4. `extraction`: the iso against the patch's row, exactly 0. `extract_iso_crv` at the end of a
///    clamped range returns a copy of the control row and the knots (its boundary branch,
///    `srf_tool::p1`), with no arithmetic, so there is no rounding to allow for; the copy is
///    pinned by `the_extracted_boundary_is_a_copy_of_the_net_s_row`, on all four sides, so a
///    changed extraction fails that test, not a proof.
///
/// The knot map is `fl(t₀ + fl(fl(x − a) / fl(b − a)) · fl(t₁ − t₀))` for the knot `x` of the
/// range `[a, b]` (`fl(b − x)` reversed), the ends mapped to the ends exactly and the result put
/// into `[t₀, t₁]`. With `r ∈ [0, 1]` the exact ratio, the quotient is `r (1 + θ)`, `|θ| ≤ γ₃`
/// (two subtractions and a division), the product with the rounded span `r (t₁ − t₀)(1 + θ′)`,
/// `|θ′| ≤ γ₅`, off by at most `γ₅ (t₁ − t₀)`; the sum with `t₀` rounds once more
/// by `u (|t₀| + (t₁ − t₀))(1 + γ₅)`. Together the mapped knot is off its exact image by at most
/// `δ = γ₇ (max(|t₀|, |t₁|) + (t₁ − t₀))` (`γ₅ + u (1 + γ₅) ≤ γ₆`, one more for the span's own
/// rounding), plus one subnormal step for an underflow, and putting it into `[t₀, t₁]`, where
/// the exact image lies, does not increase that. The map is monotone (each operation is, rounded)
/// and equal knots map to equal knots, so the mapped knots are non-decreasing, the multiplicities
/// of the interior knots stay or grow (two knots closer than the rounding may merge, which the
/// next bound takes into account), and the end knots, mapped exactly, stay `p + 1`-fold on the
/// same domain as the edge. The shift of `placed` against `iso ∘ s` is then [`knot_shift_bound`]
/// with that `δ`.
///
/// The sum is rounded up by `γ₈` (two additions, and each term is itself a rounded product).
fn boundary_gap_of(
    edge: &NlCurve,
    moved: f64,
    iso: &NlCurve,
    reversed: bool,
    [t0, t1]: [f64; 2],
) -> Option<f64> {
    let k = iso.knots();
    let knots = mapped_knots(k, reversed, [t0, t1])?;
    let span = t1 - t0;
    let pw: Vec<CPoint> = if reversed {
        iso.cpts().iter().rev().copied().collect()
    } else {
        iso.cpts().to_vec()
    };
    let p = iso.degree();
    let placed = NlCurve::new(pw, p, knots).ok()?;
    let certified = certified_distance(edge, &placed).ok()?;
    let delta = gamma(7) * (t0.abs().max(t1.abs()) + span) + 4.0 * f64::from_bits(1);
    let shifted = knot_shift_bound(placed.cpts(), placed.knots(), p, delta)?;
    let bound = (certified + shifted + moved) * (1.0 + gamma(8));
    bound.is_finite().then_some(bound)
}

/// The knots `k` of an iso-curve mapped affinely onto `[t0, t1]` (reversed where the edge runs
/// the other way), as [`boundary_gap_of`] describes: the ends exactly, every other knot
/// `fl(t₀ + fl(r) · fl(t₁ − t₀))` put inside `[t₀, t₁]`.
fn mapped_knots(k: &[f64], reversed: bool, [t0, t1]: [f64; 2]) -> Option<Vec<f64>> {
    let (a, b) = (*k.first()?, *k.last()?);
    let span = t1 - t0;
    let map = |x: f64| {
        if x == a {
            if reversed {
                t1
            } else {
                t0
            }
        } else if x == b {
            if reversed {
                t0
            } else {
                t1
            }
        } else {
            let r = if reversed {
                (b - x) / (b - a)
            } else {
                (x - a) / (b - a)
            };
            // The exact image is inside the interval, and so is the closest float to it.
            (t0 + r * span).max(t0).min(t1)
        }
    };
    Some(if reversed {
        k.iter().rev().map(|x| map(*x)).collect()
    } else {
        k.iter().map(|x| map(*x)).collect()
    })
}

/// The proved gap of a rational edge from a rational boundary curve of the patch, for the one
/// case in which it is simple: the same degree, the same knots as the iso-curve's mapped onto the
/// edge's interval (bit for bit, so no knot moves), and the same weights, bit for bit. `None`
/// for anything else, which the caller leaves to the kernel.
///
/// Claim: the edge is within the returned bound of the boundary curve at every parameter, as
/// the real curves of the records.
///
/// Proof. On one knot vector with one set of weights `w_i > 0` both curves are `Σ R_i(t) X_i`
/// with `R_i = N_i w_i / Σ_j N_j w_j`, the same functions for both. They are non-negative and sum
/// to 1 on the domain (`N_i` are, and `w_i > 0`), so the difference `Σ R_i (E_i − B_i)` is a
/// convex combination of the differences of the Cartesian control points and its length is at
/// most the largest `|E_i − B_i|`. The computed points are quotients `fl(x / w)` (relative error
/// at most `u` a coordinate), their differences each round once more, and the norm is
/// [`norm_up`]: the coordinates of a difference are off by at most `4 u S` with `S` the largest
/// coordinate of either set, and the norm of three such by at most `4 √3 u S ≤ 8 u S ≤ 4 γ₂ S`.
/// The bound adds `8 γ₂ S` (twice that, with room) to the largest computed norm and rounds the
/// sum up by `γ₈`.
fn rational_gap_of(
    edge: &NlCurve,
    iso: &NlCurve,
    reversed: bool,
    interval: [f64; 2],
) -> Option<f64> {
    if !(edge.is_rational() && iso.is_rational())
        || edge.degree() != iso.degree()
        || edge.cpts().len() != iso.cpts().len()
    {
        return None;
    }
    let knots = mapped_knots(iso.knots(), reversed, interval)?;
    if knots.len() != edge.knots().len() || knots.iter().zip(edge.knots()).any(|(a, b)| a != b) {
        return None;
    }
    let theirs: Vec<&CPoint> = if reversed {
        iso.cpts().iter().rev().collect()
    } else {
        iso.cpts().iter().collect()
    };
    let (mut largest, mut size) = (0.0_f64, 0.0_f64);
    for (e, b) in edge.cpts().iter().zip(theirs) {
        if e.w != b.w {
            return None;
        }
        let (pe, pb) = (point_of(e)?, point_of(b)?);
        let d = norm_up(pe.x - pb.x, pe.y - pb.y, pe.z - pb.z)?;
        largest = largest.max(d);
        for x in [pe.x, pe.y, pe.z, pb.x, pb.y, pb.z] {
            size = size.max(x.abs());
        }
    }
    let bound = (largest + 8.0 * gamma(2) * size) * (1.0 + gamma(8));
    bound.is_finite().then_some(bound)
}

fn check_size(loops: &[Vec<EdgeUse<'_>>], tolerance: f64) -> Result<()> {
    if !(tolerance.is_finite() && tolerance > 0.0 && tolerance <= MAX_EDGE_TOLERANCE) {
        return Err(Error::Invalid(format!("pcurve tolerance {tolerance}")));
    }
    let uses = loops
        .iter()
        .map(Vec::len)
        .fold(0usize, usize::saturating_add);
    if uses > MAX_USES {
        return Err(Error::TooLarge(format!("a face with {uses} edge uses")));
    }
    Ok(())
}

/// Each use's pcurve: the given one, or its closed form; a use with neither is its `Failed`
/// error, any other error fails the face.
fn each_pcurve(
    surface_record: &Surface,
    on: &On,
    loops: &[Vec<EdgeUse<'_>>],
    tolerance: f64,
) -> Result<Vec<Vec<Result<Curve2>>>> {
    super::check::surface(surface_record).map_err(|e| Error::Invalid(e.to_string()))?;
    // A seam edge used twice is worked out once: each edge's use worked out so far, by edge (a
    // perforated plate's face has an edge or more for every hole).
    let mut done: HashMap<u32, Result<Curve2>> = HashMap::new();
    let mut out = Vec::new();
    for (w, l) in loops.iter().enumerate() {
        let mut pcs = Vec::new();
        for (i, u) in l.iter().enumerate() {
            // A use's interval is finite and not empty, whether its pcurve is given or made: a
            // given pcurve is checked against it, which a NaN end would pass.
            let [t0, t1] = u.interval;
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
            if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
                return Err(Error::Invalid(format!(
                    "loop {w} use {i}: interval [{t0}, {t1}]"
                )));
            }
            if let Some(given) = u.given {
                pcs.push(Ok(own_pcurve(given, u.interval)
                    .map_err(|e| Error::Invalid(format!("loop {w} use {i}: {e}")))?));
                continue;
            }
            if let Some(pc) = done.get(&u.edge) {
                pcs.push(pc.clone());
                continue;
            }
            super::check::curve(u.curve)
                .map_err(|e| Error::Invalid(format!("loop {w} use {i}: {e}")))?;
            let c = CurveEval::new(u.curve)?;
            // An edge record that holds a looser tolerance than the face's (another kernel's
            // approximated edge) is checked against its own, up to the same cap.
            let own = if u.tolerance.is_finite() && u.tolerance <= MAX_EDGE_TOLERANCE {
                tolerance.max(u.tolerance)
            } else {
                tolerance
            };
            let pc = on.pcurve(u.curve, &c, u.interval, own).map_err(|e| {
                let at = |t: f64| c.point(t).map(|p| [p.x, p.y, p.z]);
                let message = format!(
                    "pcurve of loop {w} use {i} ({:?} to {:?}): {e}",
                    at(u.interval[0]),
                    at(u.interval[1])
                );
                match e {
                    Error::Invalid(_) => Error::Invalid(message),
                    Error::Failed(_) => Error::Failed(message),
                    Error::TooLarge(_) => Error::TooLarge(message),
                    Error::Cancelled => Error::Cancelled,
                }
            });
            if let Err(e @ (Error::Invalid(_) | Error::TooLarge(_))) = pc {
                return Err(e);
            }
            done.insert(u.edge, pc.clone());
            pcs.push(pc);
        }
        out.push(pcs);
    }
    Ok(out)
}

/// Whether a pcurve on `[a, b]` is on its edge's interval `[t0, t1]`: within 10⁻⁹ of its
/// magnitude, the schema's slack for a linear remap's rounding.
#[must_use]
pub fn on_edge_interval([a, b]: [f64; 2], [t0, t1]: [f64; 2]) -> bool {
    let slack = 1e-9 * t0.abs().max(t1.abs()).max(1.0);
    (a - t0).abs() <= slack && (b - t1).abs() <= slack
}

/// How many times `tolerance` the pcurve `made` on `surface` runs from `edge` at the same
/// parameter, at the most, from samples in every knot span: a pcurve can lie on its edge and still
/// run ahead of it in one short span. Infinite where neither can be evaluated.
#[must_use]
pub fn widest_gap(surface: &SurfaceEval, edge: &CurveEval, made: &Curve2, tolerance: f64) -> f64 {
    const STEPS: i32 = 8;
    let (Curve2::Spline { knots, .. } | Curve2::RationalSpline { knots, .. }) = made;
    let gap = |t: f64| {
        let on = surface.point(eval(made, t)?)?;
        Some((edge.point(t)? - on).length())
    };
    let widest = knots
        .iter()
        .zip(knots.iter().skip(1))
        .filter(|(a, b)| a < b)
        .flat_map(|(&a, &b)| {
            (0..=STEPS).map(move |i| a + (b - a) * (f64::from(i) / f64::from(STEPS)))
        })
        .filter_map(gap)
        .reduce(f64::max);
    widest.map_or(f64::INFINITY, |gap| gap / tolerance.max(f64::MIN_POSITIVE))
}

/// A producer's own pcurve on the use's interval ([`on_edge_interval`]). Its structure is checked by
/// the caller, as a record.
fn own_pcurve(c: &Curve2, [t0, t1]: [f64; 2]) -> Result<Curve2> {
    let [a, b] = c
        .interval()
        .ok_or_else(|| Error::Invalid("given pcurve: no interval".into()))?;
    if !on_edge_interval([a, b], [t0, t1]) {
        return Err(Error::Invalid(format!(
            "given pcurve on [{a}, {b}], its edge on [{t0}, {t1}]"
        )));
    }
    Ok(c.clone())
}

/// `c` cut exactly to `[t0, t1]` where that is less than its knot interval.
fn cut(c: Curve2, [t0, t1]: [f64; 2]) -> Result<Curve2> {
    let Some([a, b]) = c.interval() else {
        return Err(Error::Invalid("pcurve: no interval".into()));
    };
    if a == t0 && b == t1 {
        return Ok(c);
    }
    let (knots, h): (&[f64], Vec<[f64; 4]>) = match &c {
        Curve2::Spline { knots, points } => (
            knots,
            points.iter().map(|p| [p[0], p[1], 0.0, 1.0]).collect(),
        ),
        Curve2::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous
                .iter()
                .map(|p| [p[0], p[1], 0.0, p[2]])
                .collect(),
        ),
    };
    let degree = knots
        .len()
        .checked_sub(h.len() + 1)
        .ok_or_else(|| Error::Invalid("pcurve degree".into()))?;
    let (knots, h) = segment(degree, knots, &h, t0, t1)
        .map_err(|e| Error::Invalid(format!("pcurve cut to [{t0}, {t1}]: {e}")))?;
    Ok(match c {
        Curve2::Spline { .. } => Curve2::Spline {
            knots,
            points: h.iter().map(|p| [p[0], p[1]]).collect(),
        },
        Curve2::RationalSpline { .. } => Curve2::RationalSpline {
            knots,
            homogeneous: h.iter().map(|p| [p[0], p[1], p[3]]).collect(),
        },
    })
}

/// A degree-1 patch of four control points on a parallelogram (a plane as a file's B-spline
/// writes it) as that plane: the patch is affine in (u, v), so it is the plane at every
/// parameter, and its pcurves have the plane's closed forms.
fn flat_patch(s: &Surface) -> Option<Surface> {
    let Surface::Spline {
        u_knots,
        v_knots,
        points,
    } = s
    else {
        return None;
    };
    let (&[a, a1, b, b1], &[c, c1, d, d1]) = (u_knots.as_slice(), v_knots.as_slice()) else {
        return None;
    };
    let [row0, row1] = points.as_slice() else {
        return None;
    };
    let (&[p00, p01], &[p10, p11]) = (row0.as_slice(), row1.as_slice()) else {
        return None;
    };
    let [p00, p01, p10, p11] = [p00, p01, p10, p11].map(v3);
    if a != a1 || b != b1 || c != c1 || d != d1 || !(a < b && c < d) {
        return None;
    }
    let size = [p00, p01, p10, p11]
        .iter()
        .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
        .fold(1.0, f64::max);
    if (p00 + p11 - p10 - p01).len() > EXACT * size {
        return None;
    }
    let (du, dv) = ((p10 - p00) * (1.0 / (b - a)), (p01 - p00) * (1.0 / (d - c)));
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing
    if !(du.cross(dv).len() > EXACT * size * size) {
        return None;
    }
    let origin = p00 - du * a - dv * c;
    Some(Surface::Plane {
        origin: [origin.x, origin.y, origin.z],
        u_axis: [du.x, du.y, du.z],
        v_axis: [dv.x, dv.y, dv.z],
    })
}

/// What a curve record is, for a message.
fn curve_kind(c: &Curve) -> &'static str {
    match c {
        Curve::Line { .. } => "a line",
        Curve::Circle { .. } => "a circle",
        Curve::Ellipse { .. } => "an ellipse",
        Curve::Polyline { .. } => "a polyline",
        Curve::Spline { .. } => "a B-spline",
        Curve::RationalSpline { .. } => "a NURBS",
        Curve::SurfaceIntersection { .. } => "a derived curve",
    }
}

/// A face's surface: its evaluator and parameter box, and the grid a point's parameters on it
/// are searched from, made once for all the face's points.
struct On {
    surface: SurfaceEval,
    starts: uv::Starts,
    dom: Domain,
    /// The face's own parameter box, where its kernel gives one.
    face: Option<[[f64; 2]; 2]>,
}

/// One way to place a loop's trims by whole periods ([`On::close`]): how badly it fits the face's
/// box, whether it turns the right way, its moves beside the pole and at it, and the offsets.
type Placed = (u64, bool, [usize; 2], Vec<f64>);

/// Why the offset of a loop's junction is free ([`On::close`]).
#[derive(Clone, Copy, PartialEq)]
enum Free {
    /// The use after the junction starts at a pole.
    AtPole,
    /// Only the use before it ends at the pole; the next starts beside it.
    Beside,
    /// Neither end is at a pole, and they lie half a period apart, to rounding: either offset
    /// is as near.
    Halfway,
}

impl On {
    fn new(s: &Surface) -> Result<Self> {
        let flat = flat_patch(s);
        let surface = SurfaceEval::new(flat.as_ref().unwrap_or(s))?;
        let dom = surface.domain();
        Ok(On {
            surface,
            starts: uv::Starts::default(),
            dom,
            face: None,
        })
    }

    /// What the surface is, for a message.
    fn surface_kind(&self) -> &'static str {
        match &self.surface {
            SurfaceEval::Eval(EvalSurface::Plane { .. }, _) => "a plane",
            SurfaceEval::Cylinder { .. } => "a cylinder",
            SurfaceEval::Cone { .. } => "a cone",
            SurfaceEval::Sphere { .. } => "a sphere",
            SurfaceEval::Torus { .. } => "a torus",
            SurfaceEval::Eval(..) => "a spline surface",
        }
    }

    fn within(self, face: Option<[[f64; 2]; 2]>) -> Self {
        let face = face.filter(|f| f.iter().flatten().all(|x| x.is_finite()));
        On { face, ..self }
    }

    fn pcurve(
        &self,
        record: &Curve,
        curve: &CurveEval,
        range: [f64; 2],
        tol: f64,
    ) -> Result<Curve2> {
        if let Some(pc) = self.exact(record, curve, range, tol)? {
            if self.lifts(&pc, curve, range, 0.5 * tol) {
                return Ok(pc);
            }
        }
        Err(Error::Failed(format!(
            "not supported yet: no exact pcurve of {} on {}",
            curve_kind(record),
            self.surface_kind()
        )))
    }

    /// The straight line along a whole boundary curve of a polynomial patch that the proved bound
    /// ([`boundary_of`]) puts within half of `tol` of the edge, and that lifts onto the edge
    /// within it ([`Self::lifts`]): the pcurve [`Self::exact`] takes first on a spline face, and
    /// what [`boundary_covered`] asks of the importer's edge before it raises its tolerance.
    fn boundary_line(
        &self,
        record: &Curve,
        curve: &CurveEval,
        range: [f64; 2],
        tol: f64,
    ) -> Option<BoundaryIso> {
        let SurfaceEval::Eval(EvalSurface::Nurbs(n), _) = &self.surface else {
            return None;
        };
        // (the closed forms, asked with no token: they have no error)
        boundary_of(n, record, range, 0.5 * tol, self.face, Along::Closed, None)
            .ok()
            .flatten()
            .filter(|b| self.lifts(&b.pcurve, curve, range, 0.5 * tol))
    }

    /// The closed-form pcurve where there is one (unchecked).
    fn exact(
        &self,
        record: &Curve,
        curve: &CurveEval,
        [t0, t1]: [f64; 2],
        tol: f64,
    ) -> Result<Option<Curve2>> {
        let segment = |a: [f64; 2], b: [f64; 2]| Curve2::Spline {
            knots: vec![t0, t0, t1, t1],
            points: vec![a, b],
        };
        let at = |t: f64| {
            curve
                .point(t)
                .ok_or_else(|| Error::Failed(format!("the curve has no point at {t}")))
        };
        Ok(match (&self.surface, record) {
            (SurfaceEval::Eval(plane @ EvalSurface::Plane { .. }, dom), _) => {
                let map = |p: Vec3| {
                    uv::project(plane, dom, p, None, 0.0)
                        .ok_or_else(|| Error::Invalid("degenerate plane".into()))
                };
                match record {
                    // The line's own ends where the interval reaches them.
                    Curve::Line { start, end } => {
                        let end_at = |t: f64| {
                            if t == 0.0 {
                                Ok(v3(*start))
                            } else if t == 1.0 {
                                Ok(v3(*end))
                            } else {
                                at(t)
                            }
                        };
                        Some(segment(map(end_at(t0)?)?, map(end_at(t1)?)?))
                    }
                    Curve::Polyline { .. } => {
                        let mut ts = vec![t0];
                        ts.extend(
                            (t0.floor() as i64 + 1..)
                                .map(|k| k as f64)
                                .take_while(|k| *k < t1)
                                .take(MAX_SPANS),
                        );
                        ts.push(t1);
                        if ts.len() > 4096 {
                            return Ok(None);
                        }
                        let mut knots = vec![t0];
                        knots.extend(ts.iter().copied());
                        knots.push(t1);
                        Some(Curve2::Spline {
                            knots,
                            points: ts.iter().map(|t| map(at(*t)?)).collect::<Result<_>>()?,
                        })
                    }
                    // The control points through the plane's affine parameters (exact), cut to the
                    // edge's interval where it covers part of its curve (a form).
                    Curve::Spline { knots, points } => {
                        let points = points.iter().map(|p| map(v3(*p))).collect::<Result<_>>()?;
                        Some(cut(
                            Curve2::Spline {
                                knots: knots.clone(),
                                points,
                            },
                            [t0, t1],
                        )?)
                    }
                    Curve::RationalSpline { knots, homogeneous } => {
                        let homogeneous = homogeneous
                            .iter()
                            .map(|h| {
                                let [u, v] = map(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]))?;
                                Ok([u * h[3], v * h[3], h[3]])
                            })
                            .collect::<Result<_>>()?;
                        Some(cut(
                            Curve2::RationalSpline {
                                knots: knots.clone(),
                                homogeneous,
                            },
                            [t0, t1],
                        )?)
                    }
                    _ => None,
                }
            }
            (
                SurfaceEval::Cylinder { axes, .. }
                | SurfaceEval::Cone { axes, .. }
                | SurfaceEval::Sphere { axes, .. }
                | SurfaceEval::Torus { axes, .. },
                Curve::Circle { frame, radius },
            ) => {
                // About the axis: u the circle's angle from where its x axis points, v fixed.
                let c = Axes::new(frame);
                let turn = c.z.dot(axes.z);
                if (turn.abs() - 1.0).abs() > 1e-9 {
                    return Ok(self.meridian(axes, &c, *radius, curve, [t0, t1]));
                }
                let sign = turn.signum();
                let u0 = det::atan2(c.x.dot(axes.y), c.x.dot(axes.x));
                let h = axes.local(c.o)[2];
                let v = match &self.surface {
                    SurfaceEval::Sphere { .. } => det::atan2(h, *radius),
                    SurfaceEval::Torus { major, tube, .. } => {
                        (det::atan2(h, radius - major) - tube).rem_euclid(std::f64::consts::TAU)
                    }
                    _ => h,
                };
                Some(segment([u0 + sign * t0, v], [u0 + sign * t1, v]))
            }
            (
                SurfaceEval::Cylinder { axes, .. } | SurfaceEval::Cone { axes, .. },
                Curve::Line { .. },
            ) => {
                // Along a ruling: u where the line is, v its height.
                let [a, b, _] = axes.local(at(0.5 * (t0 + t1))?);
                let height = |t: f64| at(t).map(|p| axes.local(p)[2]);
                let u = det::atan2(b, a);
                Some(segment([u, height(t0)?], [u, height(t1)?]))
            }
            (SurfaceEval::Eval(..), _) => {
                // The straight line the tolerance already accepts, as always (so a face the
                // file's own tolerance reads is read exactly as before, to the bit); failing
                // that, a whole boundary curve of a polynomial patch by its proved bound (the
                // importer raises an edge's tolerance to cover the proved bound before it asks).
                match self.along(curve, [t0, t1], tol) {
                    Some(pc) => Some(pc),
                    None => self
                        .boundary_line(record, curve, [t0, t1], tol)
                        .map(|b| b.pcurve),
                }
            }
            _ => None,
        })
    }

    /// A meridian of a sphere or a tube circle of a torus (a circle in a plane through the axis,
    /// centred on the sphere's centre or on the torus's ring): u fixed at the arc's azimuth, v its
    /// angle from the outward radial toward the axis, `α + s·t` (`s` ±1 as the circle runs).
    /// `None` for any other circle.
    fn meridian(
        &self,
        axes: &Axes,
        c: &Axes,
        radius: f64,
        curve: &CurveEval,
        [t0, t1]: [f64; 2],
    ) -> Option<Curve2> {
        // The ring's radius, the circle's, and the tube angle at v = 0.
        let (ring, tube) = match &self.surface {
            SurfaceEval::Sphere { radius: r, .. } => ((0.0, *r), 0.0),
            SurfaceEval::Torus {
                major, minor, tube, ..
            } => ((*major, *minor), *tube),
            _ => return None,
        };
        let size = 1.0 + ring.0 + ring.1;
        if c.z.dot(axes.z).abs() > 1e-9 || (radius - ring.1).abs() > 1e-9 * size {
            return None;
        }
        let tm = 0.5 * (t0 + t1);
        let m = curve.point(tm)?;
        let [mx, my, _] = axes.local(m);
        let u0 = det::atan2(my, mx);
        let radial = (axes.x * mx + axes.y * my).normalized()?;
        // The circle's centre: the sphere's, or the torus's ring at that azimuth.
        let centre = axes.o + radial * ring.0;
        if c.o.dist(centre) > 1e-9 * size {
            return None;
        }
        let s = c.z.dot(radial.cross(axes.z)).signum();
        let d = m - centre;
        let vm = det::atan2(d.dot(axes.z), d.dot(radial)) - tube;
        let alpha = vm - s * tm;
        Some(Curve2::Spline {
            knots: vec![t0, t0, t1, t1],
            points: vec![[u0, alpha + s * t0], [u0, alpha + s * t1]],
        })
    }

    /// On a spline face (a NURBS form, or another spline), the edge's pcurve where it runs along
    /// the face's parameters at its own parameter's pace: a straight line in (u, v), between the
    /// ends' parameters, or with u (or v) the edge's parameter itself (a rim of a revolved form on
    /// the same quarter grid, whose two ends are one point on the seam). A candidate is taken only
    /// where it lifts onto the edge within the record's tolerance, as the closed forms on analytic
    /// surfaces must: the closed form the geometry has, never a fit.
    fn along(&self, curve: &CurveEval, [t0, t1]: [f64; 2], tol: f64) -> Option<Curve2> {
        let (p0, p1, pm) = (
            curve.point(t0)?,
            curve.point(t1)?,
            curve.point(0.5 * (t0 + t1))?,
        );
        let size = [p0, p1, pm]
            .iter()
            .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
            .fold(1.0, f64::max);
        // Within the record's tolerance, as the closed forms on analytic surfaces are, and never
        // looser than rounding.
        let exact = (0.5 * tol).max(EXACT * size);
        let line = |a: [f64; 2], b: [f64; 2]| Curve2::Spline {
            knots: vec![t0, t0, t1, t1],
            points: vec![a, b],
        };
        let mut candidates = Vec::new();
        let middle = self.project_in(pm, exact);
        // Each end on the sheet of the edge's middle: an end on the seam of a closed form projects
        // to either side of it, and on the far side the segment between the ends runs the wrong
        // way round. A segment that missed for that left the ones below, whose ends are placed
        // from the middle, to fit the edge within the tolerance with ends off its vertices.
        let sheet = |mut q: [f64; 2]| {
            if let Some(m) = middle {
                for ((x, near), period) in q.iter_mut().zip(m).zip(self.dom.period) {
                    *x = uv::unwrap(*x, near, period);
                }
            }
            q
        };
        let ends = (
            self.project_in(p0, exact).map(sheet),
            self.project_in(p1, exact).map(sheet),
        );
        if let (Some(a), Some(b)) = ends {
            candidates.push(line(a, b));
        }
        // One parameter fixed where the edge's middle is (an end on a seam or at an apex may
        // project anywhere along it), the other from the ends.
        if let (Some(a), Some(b), Some(m)) = (ends.0, ends.1, middle) {
            candidates.push(line([m[0], a[1]], [m[0], b[1]]));
            candidates.push(line([a[0], m[1]], [b[0], m[1]]));
        }
        // u or v moving at a steady pace in the edge's own parameter, the other fixed (or both
        // moving): a rim on the face's quarter grid, its knots scaled or turned over (a closed
        // rim's two ends are one point on the seam, so its pace is read inside it, from a quarter
        // to three quarters along, unwrapped from the middle).
        if let Some(m) = self.project_in(pm, exact) {
            let tm = 0.5 * (t0 + t1);
            let (ta, tb) = (t0 + 0.25 * (t1 - t0), t0 + 0.75 * (t1 - t0));
            let near = |t: f64| curve.point(t).and_then(|p| self.project(p, Some(m), exact));
            if let (Some(a), Some(b)) = (near(ta), near(tb)) {
                let pace = [(b[0] - a[0]) / (tb - ta), (b[1] - a[1]) / (tb - ta)];
                let at = |t: f64, moving: [bool; 2]| {
                    let d = t - tm;
                    [
                        m[0] + if moving[0] { pace[0] * d } else { 0.0 },
                        m[1] + if moving[1] { pace[1] * d } else { 0.0 },
                    ]
                };
                for moving in [[true, false], [false, true], [true, true]] {
                    candidates.push(line(at(t0, moving), at(t1, moving)));
                }
            }
        }
        candidates
            .into_iter()
            .find(|pc| self.lifts(pc, curve, [t0, t1], exact))
    }

    /// Whether `pc` lifts onto `curve` within `target` along `range` (evenly, and inside its
    /// spans).
    fn lifts(&self, pc: &Curve2, curve: &CurveEval, [t0, t1]: [f64; 2], target: f64) -> bool {
        let knots = match pc {
            Curve2::Spline { knots, .. } | Curve2::RationalSpline { knots, .. } => knots,
        };
        // The ends exactly: `t0 + (t1 − t0)·1` may round past `t1`, where the pcurve has no point.
        let even = (0..=CHECKS).map(|k| {
            if k == CHECKS {
                t1
            } else {
                t0 + (t1 - t0) * k as f64 / CHECKS as f64
            }
        });
        let spans = knots
            .windows(2)
            .filter_map(|k| Some((*k.first()?, *k.get(1)?)))
            .filter(|(a, b)| a < b)
            .take(1 << 12)
            .map(|(a, b)| 0.5 * (a + b));
        even.chain(spans).all(|t| {
            let lifted = eval(pc, t).and_then(|q| self.surface.point(q));
            matches!((lifted, curve.point(t)), (Some(a), Some(b)) if a.dist(b) <= target)
        })
    }

    /// The parameters of `p` within `accept` inside the face's parameter box when it has one: a
    /// spline extended past its knots, or a profile turned past where the face lies, has other
    /// preimages outside it. The global search first, then from the box's centre.
    fn project_in(&self, p: Vec3, accept: f64) -> Option<[f64; 2]> {
        let Some(b) = self.face else {
            return self.project(p, None, accept);
        };
        let pad = |r: [f64; 2]| 1e-9 * (1.0 + (r[1] - r[0]).abs());
        let inside = |q: [f64; 2]| {
            q.iter()
                .zip(b)
                .all(|(x, r)| *x >= r[0] - pad(r) && *x <= r[1] + pad(r))
        };
        let centre = [0.5 * (b[0][0] + b[0][1]), 0.5 * (b[1][0] + b[1][1])];
        [None, Some(centre)]
            .into_iter()
            .filter_map(|near| self.project(p, near, accept))
            .find(|q| inside(*q))
    }

    /// The parameters of `p` within `accept`, from `near` (and unwrapped to it) when given.
    fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        let mut q = self.surface.project_with(&self.starts, p, near, accept)?;
        if let Some(n) = near {
            for ((x, nd), period) in q.iter_mut().zip(n).zip(self.dom.period) {
                *x = uv::unwrap(*x, nd, period);
            }
        }
        Some(q)
    }

    /// Whether `uv` is at a pole along each direction, or within `reach` mm of one
    /// ([`SurfaceEval::pole_within`]): there the parameter is as free as at the pole itself.
    /// A point a little past its patch whose pole certificate falls short of the reach is no
    /// pole here ([`SurfaceEval::pole_if_certified`]): the offsets then follow from continuity
    /// and a wrong loop is caught by the checks after. Nor is a point farther past its patch,
    /// where the query has no answer within the reach ([`EvalError::OffRange`]): a use's pcurve
    /// may run on the patch continued past its knot range (a face a little longer than the
    /// patch its file wrote), and how far past it a pcurve may run is for whoever holds the
    /// face to say, as it is on a patch that does not close, whose loops are never asked here.
    fn pole(&self, uv: [f64; 2], reach: f64) -> Result<[bool; 2]> {
        match self.surface.pole_if_certified(uv, reach) {
            Err(EvalError::OffRange(_)) => Ok([false; 2]),
            flags => Ok(flags?),
        }
    }

    /// The loop's uses moved by whole periods so each starts where the one before it ends (in
    /// loop order and direction), then all together into the surface's base period. Which
    /// translate depends on whether the loop's control hull fits in the surface's range, to
    /// within how far its uses miss each other at its vertices away from a pole and a billionth
    /// of the period at each end. A loop that fits goes where its lowest point allows; one that
    /// lies outside the range there but within it a period lower, to that rounding, goes there
    /// (and may start below the range by that). A loop wider than that, which no translate puts
    /// in the range, goes where its hull's midpoint allows: a small overrun at either seam must
    /// not move the rest of a full-period loop one whole period outside the patch.
    /// Where uses meet at a pole (within `tol`) the periodic parameter is free: there the offsets
    /// that turn the loop counter-clockwise in (u, v) (a face boundary seen from the natural
    /// normal) by more than rounding are taken, else the nearest. A seam used twice from pole to
    /// pole thus encloses its face, never nothing. Where only the use before a junction ends at
    /// the pole and the next starts beside it, the parameter of the next is known, so a move
    /// there is taken only where the loop turns clockwise without one, to turn it round. So it is
    /// where the two ends lie half a period apart, just past `tol` from the pole: either offset is
    /// as near. That one is moved only where the loop then spans the face's box, as the face's
    /// outer loop does: a hole is to turn clockwise.
    fn close(&self, uses: &mut [(Curve2, bool)], tol: f64) -> Result<()> {
        let n = uses.len();
        let mut ends = Vec::new();
        for (c, fwd) in uses.iter() {
            let [a, b] = c
                .interval()
                .ok_or_else(|| Error::Failed("pcurve interval".into()))?;
            let (Some(s), Some(e)) = (eval(c, a), eval(c, b)) else {
                return Err(Error::Failed("pcurve ends".into()));
            };
            ends.push(if *fwd { (s, e) } else { (e, s) });
        }
        for d in 0..2 {
            let Some(period) = self
                .dom
                .period
                .get(d)
                .copied()
                .flatten()
                .filter(|p| *p > 0.0)
            else {
                continue;
            };
            // Start after a pole junction if there is one, a use that starts at the pole first:
            // from there continuity fixes the offsets up to the next pole.
            // A junction is at a pole where either of the two ends that meet there is: the
            // parameter of that end is free, whatever the other's is (#29854: an edge ending on
            // a sphere's pole, the next one starting 2e-5 beside it, half a turn round).
            let pole = |uv: [f64; 2]| -> Result<bool> {
                Ok(self.pole(uv, tol)?.get(d).copied().unwrap_or(false))
            };
            let starts: Vec<bool> = ends.iter().map(|&(s, _)| pole(s)).collect::<Result<_>>()?;
            let stops: Vec<bool> = ends.iter().map(|&(_, e)| pole(e)).collect::<Result<_>>()?;
            let at_pole: Vec<bool> = (stops.last().into_iter().chain(&stops))
                .zip(&starts)
                .map(|(&before, &start)| before || start)
                .collect();
            let first = (starts.iter().position(|&p| p))
                .or_else(|| at_pole.iter().position(|&p| p))
                .unwrap_or(0);
            let order: Vec<usize> = (first..n).chain(0..first).collect();
            let mut shift = vec![0.0; n];
            // The junctions whose offset is free, each with why.
            let mut free: Vec<(usize, Free)> = Vec::new();
            let mut prev: Option<f64> = None;
            for (k, &i) in order.iter().enumerate() {
                let (Some(&(s, e)), Some(slot)) = (ends.get(i), shift.get_mut(i)) else {
                    continue;
                };
                let turns = prev.map_or(0.0, |p| (p - at(s, d)) / period);
                // (to a millionth of a period, as the box's fit below)
                let halfway = ((turns - turns.round()).abs() - 0.5).abs() < 1e-6;
                let why = if starts.get(i).copied().unwrap_or(false) {
                    Some(Free::AtPole)
                } else if at_pole.get(i).copied().unwrap_or(false) {
                    Some(Free::Beside)
                } else {
                    halfway.then_some(Free::Halfway)
                };
                if let Some(why) = why.filter(|_| k > 0) {
                    free.push((k, why));
                }
                *slot = turns.round() * period;
                prev = Some(at(e, d) + *slot);
            }
            if free.len() > 6 {
                free.retain(|&(_, why)| why == Free::AtPole);
            }
            // After each later pole one period less, none or more: the right turn, then the
            // fewest moves. A use that starts beside the pole has its own parameter: its offset
            // stays where continuity puts it, unless the loop then has the wrong turn and a move
            // there gives the right one with no worse fit. The fit alone doesn't decide it: it
            // measures a trim by its control points, and a rational trim's can lie far outside
            // the face's box though the trim is in it.
            if !free.is_empty() && free.len() <= 6 {
                // Less than this is rounding: a loop that encloses nothing (a seam's two uses
                // on one line) has no turn, whatever the sign of its area.
                let other = uses
                    .iter()
                    .flat_map(|(c, _)| points(c).into_iter().filter_map(|q| q.get(1 - d).copied()));
                let (lo, hi) = other.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
                    (a.min(x), b.max(x))
                });
                let flat = if hi >= lo {
                    1e-9 * period * (hi - lo)
                } else {
                    0.0
                };
                // With the face's box: how far the loop's extent along `d` is from the box's
                // (in steps of a millionth of a period, so rounding doesn't decide).
                let width = self
                    .face
                    .and_then(|f| f.get(d).copied())
                    .map(|[a, b]| (b - a).abs());
                let steps = |x: f64| (x / period * 1e6).round() as u64;
                let from_box = |extra: &[f64]| -> u64 {
                    let Some(width) = width else { return 0 };
                    let (mut a, mut b) = (f64::INFINITY, f64::NEG_INFINITY);
                    for ((c, _), s) in uses.iter().zip(extra) {
                        for q in points(c) {
                            if let Some(x) = q.get(d) {
                                a = a.min(x + s);
                                b = b.max(x + s);
                            }
                        }
                    }
                    if b < a {
                        0
                    } else {
                        steps((b - a - width).abs())
                    }
                };
                // A box as wide as the whole period holds every loop on the surface: it is the
                // surface's own (a scale that makes a ball's face a spline leaves it that box),
                // and says nothing of how wide the face is. There a loop misfits only by what
                // it runs past one period. Measured against the box's width, a face of less
                // than half a turn between two poles came out one period too wide (#42759).
                // By the curves, not their control points, which can lie past the period though
                // the curve does not.
                let whole = width.is_some_and(|w| steps(period - w) == 0);
                let extents: Vec<[f64; 2]> = if whole {
                    (uses.iter())
                        .map(|(c, _)| curve_extent(c, d, 1e-7 * period))
                        .collect()
                } else {
                    Vec::new()
                };
                let misfit = |extra: &[f64]| -> u64 {
                    if !whole {
                        return from_box(extra);
                    }
                    let [a, b] = (extents.iter().zip(extra))
                        .fold(EMPTY, |[a, b], ([x, y], s)| [a.min(x + s), b.max(y + s)]);
                    steps((b - a - period).max(0.0))
                };
                // the best with no move beside the pole, and the best with one
                let mut best: [Option<Placed>; 2] = [None, None];
                for combo in 0..3usize.pow(free.len() as u32) {
                    let (mut code, mut moved, mut add) = (combo, [0, 0], 0.0);
                    let mut halfway = false;
                    let mut extra = shift.clone();
                    for (k, &i) in order.iter().enumerate() {
                        if let Some(&(_, why)) = free.iter().find(|f| f.0 == k) {
                            let step = (code % 3) as f64 - 1.0;
                            code /= 3;
                            let [beside, at] = &mut moved;
                            let count = if why == Free::AtPole { at } else { beside };
                            *count += usize::from(step != 0.0);
                            halfway |= why == Free::Halfway && step != 0.0;
                            add += step * period;
                        }
                        if let Some(slot) = extra.get_mut(i) {
                            *slot += add;
                        }
                    }
                    let right = area(uses, &extra, d) > flat;
                    let fit = misfit(&extra);
                    if halfway && (width.is_none() || from_box(&extra) > 0) {
                        continue;
                    }
                    let [kept, turned] = &mut best;
                    let slot = if moved[0] == 0 {
                        kept
                    } else if right {
                        turned
                    } else {
                        continue;
                    };
                    if slot.as_ref().is_none_or(|(f, r, m, _)| {
                        fit < *f || (fit == *f && ((right && !r) || (right == *r && moved < *m)))
                    }) {
                        *slot = Some((fit, right, moved, extra));
                    }
                }
                let [kept, turned] = best;
                let turned = turned.filter(|(fit, ..)| {
                    kept.as_ref()
                        .is_none_or(|(kept_fit, right, ..)| !right && fit <= kept_fit)
                });
                if let Some((_, _, _, extra)) = turned.or(kept) {
                    shift = extra;
                }
            }
            let lo = self
                .dom
                .range
                .get(d)
                .copied()
                .flatten()
                .map_or(0.0, |(a, b)| a.min(b));
            let (low, high) = uses
                .iter()
                .zip(&shift)
                .flat_map(|((c, _), s)| points(c).into_iter().map(move |q| at(q, d) + s))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| {
                    (a.min(x), b.max(x))
                });
            // Its uses meet at its vertices only to within their rounding: how far apart they
            // are there, short of whole periods, but at a pole, where the parameter is free.
            let slack = (0..n)
                .filter(|&k| !at_pole.get(k).copied().unwrap_or(true))
                .filter_map(|k| {
                    let before = k.checked_sub(1).or_else(|| n.checked_sub(1))?;
                    let (start, _) = ends.get(k)?;
                    let (_, end) = ends.get(before)?;
                    let gap = at(*start, d) + shift.get(k)? - at(*end, d) - shift.get(before)?;
                    Some((gap - (gap / period).round() * period).abs())
                })
                .fold(0.0, f64::max);
            let hi = self
                .dom
                .range
                .get(d)
                .copied()
                .flatten()
                .map_or(lo + period, |(a, b)| a.max(b));
            let room = slack + 1e-9 * period;
            // A loop that fits in the range to that rounding is placed by its lowest point; one
            // wider, which no translate puts in the range, by its midpoint, so an overrun at
            // either seam leaves the rest of it in the range (#19560).
            let anchor = if high - low <= hi - lo + 2.0 * room {
                low
            } else {
                0.5 * low + 0.5 * high
            };
            let mut base = if anchor.is_finite() {
                ((anchor - lo) / period + 1e-9).floor() * period
            } else {
                0.0
            };
            // A loop that lies outside the range where its lowest point puts it, but within it a
            // period lower to that rounding and the base's own (above), lies there: its lowest
            // point is a rounding short of a period's start (#19315).
            let inside = |by: f64| low - by >= lo - room && high - by <= hi + room;
            if low.is_finite() && !inside(base) && inside(base + period) {
                base += period;
            } else if low.is_finite() && high.is_finite() && !inside(base) {
                // Within neither: a period lower, where the loop runs past the range by less than
                // where its lowest point puts it, and by a step that moves the surface within
                // `tol`: each point past an end moves along `d` by at most that end's overrun,
                // within the strip from the end to the overrun and across the loop's span, which
                // a certified bound on the surface's speed there encloses
                // (`SurfaceEval::strip_shift_bound`); where no bound is decided it stays. A loop
                // that starts on the range's start, its lowest point a writer's rounding below
                // it, stays on the range rather than moving a whole period on; one farther below
                // stays where its lowest point puts it.
                // The overrun is that of the curves (`curve_extent`), not of their control
                // points: those of a fitted trim that starts on the range's start can lie a
                // hundred times farther below it than the trim does.
                let spill = |by: f64| (lo - (low - by)).max(0.0) + ((high - by) - hi).max(0.0);
                let lower = base + period;
                if spill(lower) < spill(base) {
                    let extent = |e: usize, moves: &[f64], fine: f64| -> [f64; 2] {
                        uses.iter()
                            .zip(moves)
                            .map(|((c, _), by)| curve_extent(c, e, fine).map(|x| x + by))
                            .fold(EMPTY, |[a, b], [x, y]| [a.min(x), b.max(y)])
                    };
                    let [low, high] = extent(d, &shift, 1e-9 * period);
                    let (below, above) = (
                        (lo - (low - lower)).max(0.0),
                        ((high - lower) - hi).max(0.0),
                    );
                    // Across, the bound takes only the surface's range. A direction the surface
                    // closes in repeats, so what a loop past the range there meets is within the
                    // whole of it.
                    let range = self.dom.range.get(1 - d).copied().flatten();
                    let [from, to] = range.map_or(EMPTY, |(a, b)| [a.min(b), a.max(b)]);
                    let mut across = extent(1 - d, &vec![0.0; n], 1e-9 * (to - from).abs());
                    let closes = self.dom.period.get(1 - d).copied().flatten().is_some();
                    if closes && from < to && (across[0] < from || across[1] > to) {
                        across = [from, to];
                    }
                    let shift = |along: [f64; 2], o: f64| -> Option<f64> {
                        if o > 0.0 {
                            self.surface.strip_shift_bound(d, along, across, o).ok()
                        } else {
                            Some(0.0)
                        }
                    };
                    let moved = shift([lo - below, lo], below).zip(shift([hi, hi + above], above));
                    if moved.is_some_and(|(x, y)| x.max(y) <= tol) {
                        base = lower;
                    }
                }
            }
            for (((c, _), s), (st, en)) in uses.iter_mut().zip(&shift).zip(ends.iter_mut()) {
                let by = s - base;
                if by != 0.0 {
                    move_by(c, d, by);
                    for x in [st.get_mut(d), en.get_mut(d)].into_iter().flatten() {
                        *x += by;
                    }
                }
            }
        }
        Ok(())
    }
}

/// The `d`th coordinate of `q` (`d` is 0 or 1).
fn at(q: [f64; 2], d: usize) -> f64 {
    q.get(d).copied().unwrap_or(0.0)
}

/// Signed area in (u, v) of the loop with its uses moved by `shift` along `d`.
fn area(uses: &[(Curve2, bool)], shift: &[f64], d: usize) -> f64 {
    let mut ring: Vec<[f64; 2]> = Vec::new();
    for ((c, fwd), s) in uses.iter().zip(shift) {
        let Some([a, b]) = c.interval() else { continue };
        for k in 0..16 {
            let f = f64::from(k) / 16.0;
            let t = if *fwd {
                a + (b - a) * f
            } else {
                b - (b - a) * f
            };
            if let Some(mut q) = eval(c, t) {
                if let Some(x) = q.get_mut(d) {
                    *x += s;
                }
                ring.push(q);
            }
        }
    }
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
        .sum::<f64>()
        * 0.5
}

/// The control points of `c` in (u, v).
fn points(c: &Curve2) -> Vec<[f64; 2]> {
    match c {
        Curve2::Spline { points, .. } => points.clone(),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .map(|h| [h[0] / h[2], h[1] / h[2]])
            .collect(),
    }
}

/// `c` moved by `by` along parameter `d`.
fn move_by(c: &mut Curve2, d: usize, by: f64) {
    match c {
        Curve2::Spline { points, .. } => points
            .iter_mut()
            .filter_map(|p| p.get_mut(d))
            .for_each(|x| *x += by),
        Curve2::RationalSpline { homogeneous, .. } => {
            for h in homogeneous {
                let w = h[2];
                if let Some(x) = h.get_mut(d) {
                    *x += by * w;
                }
            }
        }
    }
}

/// Prove that the entire lifted span from the trim's end to `at` stays within
/// `reach` of its lift at `at`. Undecidable enclosures are refused.
#[must_use]
pub fn trim_overhang_within(
    trim: &Curve2,
    surface: &Surface,
    first: bool,
    at: f64,
    reach: f64,
) -> bool {
    overhang_bound(trim, surface, first, at).is_some_and(|b| b.is_finite() && b <= reach)
}

/// `trim` as a space curve in the plane z = 0, for the enclosures; `None` for one whose knots
/// do not fit its control points or with a weight that is not positive.
fn trim_curve(trim: &Curve2) -> Option<crate::nurbs::curve_enclosure::NurbsCurve> {
    let (u, pw): (_, Vec<f64>) = match trim {
        Curve2::Spline { knots, points } => (
            knots,
            points.iter().flat_map(|&[x, y]| [x, y, 0.0, 1.0]).collect(),
        ),
        Curve2::RationalSpline { knots, homogeneous } => {
            if homogeneous
                .iter()
                .any(|&[_, _, w]| !w.is_finite() || w <= 0.0)
            {
                return None;
            }
            (
                knots,
                homogeneous
                    .iter()
                    .flat_map(|&[x, y, w]| [x, y, 0.0, w])
                    .collect(),
            )
        }
    };
    let n = pw.len() / 4;
    let p = u.len().checked_sub(n.checked_add(1)?)?;
    (p < n).then(|| crate::nurbs::curve_enclosure::NurbsCurve {
        p,
        n,
        u: u.clone(),
        pw,
    })
}

/// The interval that holds no point yet.
const EMPTY: [f64; 2] = [f64::INFINITY, f64::NEG_INFINITY];

/// An interval that holds coordinate `d` of every point of `trim`, never wider than its control
/// points', which can lie much farther out than the curve does.
fn curve_extent(trim: &Curve2, d: usize, fine: f64) -> [f64; 2] {
    let [lo, hi] = points(trim)
        .into_iter()
        .map(|q| at(q, d))
        .fold(EMPTY, |[a, b], x| [a.min(x), b.max(x)]);
    // (the enclosures round outwards, so they can pass the control points by a rounding)
    enclosed_extent(trim, d, fine).map_or([lo, hi], |[a, b]| [a.max(lo), b.min(hi)])
}

/// [`curve_extent`] by enclosures of the curve's pieces: at each end within `fine` of a point the
/// curve reaches, unless the halvings run out first (then it is wider, but still holds the
/// curve). `None` where no enclosure is decided.
fn enclosed_extent(trim: &Curve2, d: usize, fine: f64) -> Option<[f64; 2]> {
    use crate::blend::fillet_section::interval::Ivl;

    let curve = trim_curve(trim)?;
    let (&a, &b) = (curve.u.get(curve.p)?, curve.u.get(curve.n)?);
    let widen = |[lo, hi]: [f64; 2], x: [f64; 2]| [lo.min(x[0]), hi.max(x[1])];
    let mut reached = widen([at(eval(trim, a)?, d); 2], [at(eval(trim, b)?, d); 2]);
    let mut extent = reached;
    // The curve's pieces still to enclose. One that may leave what the curve is known to reach
    // is halved, up to this many times in all: the enclosures close in on the curve with the
    // square of a piece's length, so few are needed.
    let mut halvings = 256_u32;
    let mut pieces = vec![[a, b]];
    while let Some([a, b]) = pieces.pop() {
        let within = crate::nurbs::curve_enclosure::curve_control_box(&curve, Ivl::new(a, b))?;
        let x = if d == 0 { within.x } else { within.y };
        let middle = 0.5 * a + 0.5 * b;
        let settled = x.lo >= reached[0] - fine && x.hi <= reached[1] + fine;
        if settled || halvings == 0 || middle <= a || middle >= b {
            extent = widen(extent, [x.lo, x.hi]);
            continue;
        }
        halvings -= 1;
        reached = widen(reached, [at(eval(trim, middle)?, d); 2]);
        pieces.extend([[a, middle], [middle, b]]);
    }
    (extent[0].is_finite() && extent[1].is_finite()).then_some(extent)
}

fn overhang_bound(trim: &Curve2, surface: &Surface, first: bool, at: f64) -> Option<f64> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::blend::fillet_section::station::Nurbs as Net;
    use crate::geom::nurbs_enclosure::nurbs_partials_over_box;
    use crate::nurbs::curve_enclosure::{curve_control_box, curve_derivs_over_centred};

    let curve = trim_curve(trim)?;
    let (&lo, &hi) = (curve.u.get(curve.p)?, curve.u.get(curve.n)?);
    if !at.is_finite() || at < lo || at > hi {
        return None;
    }
    let end = if first { lo } else { hi };
    // Restricted positive-weight controls enclose excursions between coincident ends.
    let span = curve_control_box(&curve, Ivl::new(end.min(at), end.max(at)))?;
    let anchor = curve_derivs_over_centred(&curve, Ivl::from(at), 0, None).ok()?;
    let (b, a) = (&span, anchor.first()?);
    let magnitude = |x: Ivl| Ivl::from(x.lo.abs().max(x.hi.abs()));
    let du = magnitude(b.x - a.x);
    let dv = magnitude(b.y - a.y);
    let norm = |v: Vec3| {
        let x = Ivl::from(v.x);
        let y = Ivl::from(v.y);
        let z = Ivl::from(v.z);
        Ivl::new(0.0, (x.square() + y.square() + z.square()).hi).sqrt()
    };
    let evaluator = SurfaceEval::new(surface).ok()?;
    let (bu, bv) = match &evaluator {
        SurfaceEval::Eval(EvalSurface::Plane { du, dv, .. }, _) => (norm(*du), norm(*dv)),
        SurfaceEval::Cylinder { axes, radius } => (
            Ivl::from(radius.abs()) * (norm(axes.x) + norm(axes.y)),
            norm(axes.z),
        ),
        SurfaceEval::Cone {
            axes,
            radius_at_origin,
            slope,
        } => {
            let r = magnitude(Ivl::from(*radius_at_origin) + Ivl::from(*slope) * b.y);
            let radial = norm(axes.x) + norm(axes.y);
            (r * radial, norm(axes.z) + Ivl::from(slope.abs()) * radial)
        }
        SurfaceEval::Sphere { axes, radius } => {
            let r = Ivl::from(radius.abs());
            let radial = norm(axes.x) + norm(axes.y);
            (r * radial, r * (radial + norm(axes.z)))
        }
        SurfaceEval::Torus {
            axes, major, minor, ..
        } => {
            let radial = norm(axes.x) + norm(axes.y);
            (
                (Ivl::from(major.abs()) + Ivl::from(minor.abs())) * radial,
                Ivl::from(minor.abs()) * (radial + norm(axes.z)),
            )
        }
        SurfaceEval::Eval(EvalSurface::Nurbs(n), _) => {
            let [p, q] = n.degree();
            let [nu, nv] = n.count();
            let [u, v] = n.knots();
            let mut pw = Vec::new();
            for i in 0..nu {
                for j in 0..nv {
                    pw.extend(*n.ctrl().get(j.checked_mul(nu)?.checked_add(i)?)?);
                }
            }
            let net = Net {
                p,
                q,
                nu,
                nv,
                u: u.clone(),
                v: v.clone(),
                pw,
            };
            // A trim along the patch's boundary has its box past the boundary knot by the
            // interval arithmetic's own outward rounding. `du` and `dv` keep the whole box.
            let [u0, u1] = within_knots(b.x, &net.u, p, nu)?;
            let [v0, v1] = within_knots(b.y, &net.v, q, nv)?;
            let d = nurbs_partials_over_box(&net, u0, u1, v0, v1, 1, 0).ok()?;
            let bound = |v: crate::blend::fillet_section::series::V3<Ivl>| {
                let x = magnitude(v.x);
                let y = magnitude(v.y);
                let z = magnitude(v.z);
                Ivl::new(0.0, (x.square() + y.square() + z.square()).hi).sqrt()
            };
            (bound(d.at(1, 0)), bound(d.at(0, 1)))
        }
        SurfaceEval::Eval(..) => return None,
    };
    // Integrate the two partial bounds along the straight segment in the UV box.
    Some((du * bu + dv * bv).hi)
}

/// `x` cut to the parameter range of `knots` (degree `p`, `n` control points), where it
/// runs past an end by no more than the rounding of that end; `None` where it runs farther.
fn within_knots(
    x: crate::blend::fillet_section::interval::Ivl,
    knots: &[f64],
    p: usize,
    n: usize,
) -> Option<[f64; 2]> {
    let (&lo, &hi) = (knots.get(p)?, knots.get(n)?);
    let rounding = |knot: f64| 1e-12 * (1.0 + knot.abs());
    if !(lo <= hi && x.lo >= lo - rounding(lo) && x.hi <= hi + rounding(hi)) {
        return None;
    }
    Some([x.lo.max(lo).min(hi), x.hi.max(lo).min(hi)])
}

/// The point of pcurve `c` at `t` (`None` outside its interval or for a malformed record).
pub fn eval(c: &Curve2, t: f64) -> Option<[f64; 2]> {
    let (knots, h): (&[f64], Vec<[f64; 3]>) = match c {
        Curve2::Spline { knots, points } => {
            (knots, points.iter().map(|&[u, v]| [u, v, 1.0]).collect())
        }
        Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.clone()),
    };
    let p = knots.len().checked_sub(h.len() + 1)?;
    let span = find_span(knots, p, h.len(), t)?;
    let n = basis(knots, p, span, t)?;
    let mut s = [0.0; 3];
    for (j, nj) in n.iter().enumerate() {
        let q = h.get(span + j - p)?;
        for (a, x) in s.iter_mut().zip(q) {
            *a += nj * x;
        }
    }
    (s[2].abs() > 0.0).then(|| [s[0] / s[2], s[1] / s[2]])
}

/// The point of pcurve `c` at `t` and its first derivative (`None` outside its interval, for a
/// malformed record, or where either is not finite).
pub fn eval_d1(c: &Curve2, t: f64) -> Option<([f64; 2], [f64; 2])> {
    let (knots, count) = match c {
        Curve2::Spline { knots, points } => (knots, points.len()),
        Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
    };
    let p = knots.len().checked_sub(count + 1)?;
    // Outside its interval, past the rounding `eval` allows at its ends, it has no point.
    find_span(knots, p, count, t)?;
    let (first, [values, slopes]) =
        super::plan::basis::basis_derivatives_array::<2>(knots, p, count, t, 1)?;
    // The homogeneous point and its derivative, then the quotient rule: C' = (A' − w′C) / w.
    let (mut a, mut d) = ([0.0; 3], [0.0; 3]);
    for (j, (&n0, &n1)) in values.iter().zip(&slopes).take(p + 1).enumerate() {
        let q = match c {
            Curve2::Spline { points, .. } => points.get(first + j).map(|&[u, v]| [u, v, 1.0])?,
            Curve2::RationalSpline { homogeneous, .. } => *homogeneous.get(first + j)?,
        };
        for ((ak, dk), qk) in a.iter_mut().zip(d.iter_mut()).zip(q) {
            *ak += n0 * qk;
            *dk += n1 * qk;
        }
    }
    let ([x, y, w], [dx, dy, dw]) = (a, d);
    let (u, v) = (x / w, y / w);
    let (du, dv) = ((dx - dw * u) / w, (dy - dw * v) / w);
    // A weight of 0, or a point or a derivative that is not finite, has no answer.
    [u, v, du, dv]
        .into_iter()
        .all(f64::is_finite)
        .then_some(([u, v], [du, dv]))
}

/// Gauss pieces to each knot span of a pcurve in [`flux_pieces`]: one for a straight one (on a
/// plane, with a field linear in space as a volume's `p / 3`, the integrand is then a polynomial
/// the Gauss rule takes exactly), two for a curved one.
const FLUX_SPAN_PIECES: [usize; 2] = [1, 2];
/// The most pieces [`flux_pieces`] cuts one pcurve into, past which they are spread evenly over
/// it.
const FLUX_MAX_PIECES: usize = 64;

/// The pieces of pcurve `c`'s interval that the flux of a field through its face is integrated
/// over, a Gauss rule on each. By Green's theorem the flux `∫∫ F(S)·(S_u × S_v) du dv` over the
/// (u, v) region a face's loops bound is `∮ −G du` round them, `G(u, v)` the integral of
/// `F(S)·(S_u × S_v)` across v; these pieces cut one use's share of that loop integral. Each
/// knot span inside the interval is cut evenly, into one piece for a straight pcurve (degree 1,
/// not rational) and two for a curved one; where that makes more than 64 pieces, or no span
/// lies inside, the whole interval is cut into 64 even pieces instead. In order along `c`.
/// `None` for a malformed record.
pub fn flux_pieces(c: &Curve2) -> Option<Vec<[f64; 2]>> {
    let [t0, t1] = c.interval()?;
    let (knots, count, rational) = match c {
        Curve2::Spline { knots, points } => (knots, points.len(), false),
        Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len(), true),
    };
    let straight = !rational && knots.len().checked_sub(count + 1)? == 1;
    let [line, curved] = FLUX_SPAN_PIECES;
    let each = if straight { line } else { curved };
    let spans: Vec<[f64; 2]> = knots
        .windows(2)
        .filter_map(|w| match *w {
            [a, b] if b > a && a >= t0 && b <= t1 => Some([a, b]),
            _ => None,
        })
        .collect();
    if spans.is_empty() || spans.len().saturating_mul(each) > FLUX_MAX_PIECES {
        return Some(even_pieces(FLUX_MAX_PIECES, [t0, t1]).collect());
    }
    let pieces = spans.into_iter().flat_map(|s| even_pieces(each, s));
    Some(pieces.collect())
}

/// `[a, b]` cut into `n` even pieces, in order.
fn even_pieces(n: usize, [a, b]: [f64; 2]) -> impl Iterator<Item = [f64; 2]> {
    let at = move |k: usize| a + (b - a) * k as f64 / n as f64;
    (0..n).map(move |k| [at(k), at(k + 1)])
}

/// The `p + 1` basis functions non-zero on knot span `span` at `t`, of any degree (NURBS Book
/// A2.2).
fn basis(knots: &[f64], p: usize, span: usize, t: f64) -> Option<Vec<f64>> {
    if span < p || span + p >= knots.len() {
        return None;
    }
    let k = |i: usize| knots.get(i).copied().unwrap_or(0.0);
    let mut n = vec![0.0; p + 1];
    let (mut left, mut right) = (vec![0.0; p + 1], vec![0.0; p + 1]);
    *n.first_mut()? = 1.0;
    for j in 1..=p {
        *left.get_mut(j)? = t - k(span + 1 - j);
        *right.get_mut(j)? = k(span + j) - t;
        let mut saved = 0.0;
        for r in 0..j {
            let (rr, lj) = (*right.get(r + 1)?, *left.get(j - r)?);
            let den = rr + lj;
            let tmp = if den == 0.0 { 0.0 } else { n.get(r)? / den };
            *n.get_mut(r)? = saved + rr * tmp;
            saved = lj * tmp;
        }
        *n.get_mut(j)? = saved;
    }
    Some(n)
}

/// Most knots a cut takes (the neutral `solidcore-nurbs`' bound, which its cut checks).
use solidcore_nurbs::knot_cut::MAX_KNOTS;

/// The knot span of a parameter (moved to the neutral `solidcore-nurbs`, re-exported here).
pub(crate) use solidcore_nurbs::find_span;

/// Boehm insertion and the exact cut (moved to the neutral `solidcore-nurbs`, re-exported here).
pub(crate) use solidcore_nurbs::knot_cut::insert_guide_knot;
#[cfg(test)]
use solidcore_nurbs::knot_cut::insert_knot;
pub use solidcore_nurbs::knot_cut::{drop_unsupported_knots, segment};
use solidcore_nurbs::knot_cut::{segment_data, SegmentError};

/// The kernel's error for a cut refusal of `operation`.
fn into_solid(error: SegmentError, operation: &'static str) -> SolidError {
    use solidcore_nurbs::knot_cut::Kind;
    match error.kernel_reason() {
        (Kind::InvalidInput, reason) => SolidError::invalid_input(operation, reason),
        (Kind::PortInvariant, reason) => SolidError::port_invariant(operation, reason),
        (Kind::Unsupported, reason) => SolidError::Unsupported { operation, reason },
    }
}

/// Exact authored tensor-row restriction using separate knot-difference factors.
/// Shares the existing cut and insertion algorithms without changing native pcurves.
pub(crate) fn segment_guide(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    a: f64,
    b: f64,
) -> crate::Result<(Vec<f64>, Vec<[f64; 4]>)> {
    solidcore_nurbs::knot_cut::segment_guide_data(p, knots, ctrl, a, b)
        .map_err(|error| into_solid(error, "eval::pcurve::segment_guide"))
}

/// Start a closed spline or polyline at `start` inside its natural domain `[a, b]`.
/// The result has domain `[start, start + b - a]`. Parameters before `start` move
/// forward by `b - a`; all other parameters keep their points.
///
/// Uses [`segment`]'s exact homogeneous knot insertion, then a knot-vector shift.
/// The old seam has multiplicity degree. A common homogeneous scale on the
/// second piece matches unequal seam weights without changing its geometry.
/// The seam endpoints must coincide within the outward rounding enclosure of
/// forming and dividing their homogeneous coordinates. Gaps outside that
/// enclosure are refused; no model tolerance is used.
///
/// # Errors
/// An unsupported curve, invalid spline, start outside the open domain, or size
/// beyond the evaluator's limits.
pub fn restart_curve(curve: &Curve, start: f64) -> crate::Result<Curve> {
    const OP: &str = "eval::pcurve::restart_curve";
    let invalid = |reason| SolidError::invalid_input(OP, reason);
    let (knots, ctrl, rational) = match curve {
        Curve::Spline { knots, points } => (
            knots.clone(),
            points
                .iter()
                .map(|&[x, y, z]| [x, y, z, 1.0])
                .collect::<Vec<_>>(),
            false,
        ),
        Curve::RationalSpline { knots, homogeneous } => (knots.clone(), homogeneous.clone(), true),
        Curve::Polyline { points } => {
            let end = points.len().saturating_sub(1) as f64;
            let knots = std::iter::once(0.0)
                .chain((0..points.len()).map(|i| i as f64))
                .chain(std::iter::once(end))
                .collect();
            (
                knots,
                points.iter().map(|&[x, y, z]| [x, y, z, 1.0]).collect(),
                false,
            )
        }
        _ => {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "only splines and polylines can be restarted",
            })
        }
    };
    let p = knots
        .len()
        .checked_sub(ctrl.len() + 1)
        .ok_or_else(|| invalid("spline degree"))?;
    if !(1..=super::spline::MAX_SPLINE_DEGREE).contains(&p)
        || knots.len() > MAX_KNOTS
        || knots.iter().any(|t| !t.is_finite())
        || knots.windows(2).any(|w| w.first() > w.get(1))
        || ctrl
            .iter()
            .any(|h| h.iter().any(|x| !x.is_finite()) || h.get(3).is_none_or(|w| *w <= 0.0))
    {
        return Err(invalid("invalid spline to restart"));
    }
    let (a, b) = (
        *knots.get(p).ok_or_else(|| invalid("spline start"))?,
        *knots.get(ctrl.len()).ok_or_else(|| invalid("spline end"))?,
    );
    if !(a < start && start < b) {
        return Err(invalid("spline restart outside the open domain"));
    }
    let (mut tail_knots, mut tail) =
        segment_data(p, &knots, &ctrl, start, b).map_err(|e| into_solid(e, OP))?;
    let (head_knots, head) =
        segment_data(p, &knots, &ctrl, a, start).map_err(|e| into_solid(e, OP))?;
    let &[tx, ty, tz, tw] = tail
        .last()
        .ok_or_else(|| SolidError::port_invariant(OP, "spline seam end"))?;
    let &[hx, hy, hz, hw] = head
        .first()
        .ok_or_else(|| SolidError::port_invariant(OP, "spline seam start"))?;
    let tail_end = [tx / tw, ty / tw, tz / tw];
    let head_start = [hx / hw, hy / hw, hz / hw];
    if tail_end.iter().chain(&head_start).any(|x| !x.is_finite()) {
        return Err(invalid("spline seam endpoints do not coincide"));
    }
    // Each homogeneous coordinate may carry one rounded multiplication x*w.
    // If h = fl(p*w), the exact p*w is between down(h) and up(h). Division by
    // positive w preserves that enclosure; outward rounding of the two divisions
    // therefore encloses p. Compare each coordinate
    // separately: neither model tolerances nor another axis can widen this bound.
    let up = next_up;
    let down = |x: f64| -up(-x);
    let enclosure = |x: f64, w: f64| [down(down(x) / w), up(up(x) / w)];
    for (t, h) in [tx, ty, tz].into_iter().zip([hx, hy, hz]) {
        let [tlo, thi] = enclosure(t, tw);
        let [hlo, hhi] = enclosure(h, hw);
        if [tlo, thi, hlo, hhi].iter().any(|x| !x.is_finite()) || tlo > hhi || hlo > thi {
            return Err(invalid("spline seam endpoints do not coincide"));
        }
    }
    // Sharing the endpoint needs p seam knots. Scale the entire head, not only
    // its endpoint: a common projective scale preserves every rational span.
    tail_knots.pop();
    tail_knots.extend(head_knots.iter().skip(p + 1).map(|t| t + (b - a)));
    tail.extend(head.into_iter().skip(1).map(|h| h.map(|x| x * (tw / hw))));
    if tail_knots.len() > MAX_KNOTS
        || tail_knots.iter().any(|t| !t.is_finite())
        || tail_knots.windows(2).any(|w| w.first() > w.get(1))
        || tail
            .iter()
            .any(|h| h.iter().any(|x| !x.is_finite()) || h.get(3).is_none_or(|w| *w <= 0.0))
    {
        return Err(invalid("restarted spline exceeds evaluation limits"));
    }
    let restarted = if rational {
        Curve::RationalSpline {
            knots: tail_knots,
            homogeneous: tail,
        }
    } else {
        Curve::Spline {
            knots: tail_knots,
            points: tail.into_iter().map(|[x, y, z, _]| [x, y, z]).collect(),
        }
    };
    Ok(restarted)
}

#[cfg(test)]
#[path = "pcurve_tests.rs"]
mod tests;

/// Moves the end knots of a clamped knot vector onto `interval`'s ends when both lie within
/// `rounding` of them and are not already there: a trim built over an edge whose parameter
/// range starts a rounding error off the record's (`5.6e-17` where the record says `0`) then
/// covers the interval exactly. Every knot equal to the first (last) moves with it, and so does
/// one the move would leave outside the interval. Where that joins an end's run to an interior
/// knot already on the interval's end, the run passes `degree + 1`: the basis functions left
/// without support go with their control points ([`drop_unsupported_knots`]). Returns whether a
/// knot moved; a vector or interval that is not ascending is left alone.
pub fn snap_end_knots<T>(
    knots: &mut Vec<f64>,
    points: &mut Vec<T>,
    interval: [f64; 2],
    rounding: f64,
) -> bool {
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return false;
    };
    let [lo, hi] = interval;
    if !(first < last && lo < hi) {
        return false;
    }
    let near = |a: f64, b: f64| (a - b).abs() <= rounding;
    if !(near(first, lo) && near(last, hi)) || (first == lo && last == hi) {
        return false;
    }
    let Some(degree) = knots.len().checked_sub(points.len() + 1) else {
        return false;
    };
    for knot in knots.iter_mut() {
        if *knot == first || *knot < lo {
            *knot = lo;
        } else if *knot == last || *knot > hi {
            *knot = hi;
        }
    }
    drop_unsupported_knots(degree, knots, points);
    true
}
