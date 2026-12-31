//! Proved cap-enclosure classification for the `#2412` boolean seam rule.
//!
//! When two surfaces intersect in a small crossing curve bounding a shallow cap whose
//! separation stays everywhere within `approx_tol_3d`, the B-rep boolean seam collapses the
//! cap to a single `Touching` point. Evaluating only boundary samples and a single center
//! drop (`cap_centre_within_tolerance`) can collapse genuine crossing caps that dip past
//! tolerance away from the center (e.g. a volcano patch), drop a crossing circle surrounding
//! a trim hole, or miss an internal sphere-sphere cap whose circle center lies further than
//! `tol` from the inner sphere even though both caps stay within `tol` of each other.
//!
//! This module proves cap collapse or rejection using outward-rounded interval arithmetic
//! ([`Ivl`]) and trim-boundary clearance checks for:
//! - Plane vs. Sphere / [`BallPatch`](crate::surface::ball_patch::BallPatch)
//! - Sphere / `BallPatch` vs. Sphere / `BallPatch`
//! - Plane vs. B-spline / [`ProceduralBlend`](crate::surface::procedural_blend::ProceduralBlend),
//!   via division-free Bernstein residual enclosure over an outward-rounded de Casteljau
//!   quadtree and a certified 2D rational Bézier ray-caster (exact integer ray-direction
//!   rotation through the same query point, never jittering the query point).
//!
//! Unsupported pair kinds (for example B-spline vs. B-spline), caps across the seam of a
//! closed B-spline, and blends without a certified bound return
//! [`CapVerdict::Unsupported`] so callers can explicitly retain the legacy sampled fallback
//! until general-pair enclosures land. Supported pair kinds distinguish proved crossings
//! ([`CapVerdict::KeepCrossing`]) from cases the enclosure could not decide
//! ([`CapVerdict::Undecided`]: budget exhausted, tolerance band straddled, or failed query);
//! both leave the curve uncollapsed so the rule never falsely collapses a crossing.

use std::collections::VecDeque;

use crate::blend::fillet_section::interval::{round_down, round_up, Ivl};
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::eval::sphere::ON_SPHERE_REL_TOL;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::bezier::MAX_SHORT_DEGREE;
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::math::{gamma, NOW};
use crate::nurbs::srf_basic::{Direction, Surface as NurbSurface};
use crate::nurbs::srf_tool::p1::decompose_to_bez;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_cache::p3::definition_bound;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::face::p3::point_3d_classify;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, loopuse, vertex, Brep, EdgeId, FaceId, LoopuseStart};

/// Operation name reported when cancellation fires inside the cap enclosure.
const OP: &str = "topology::face::cap_enclosure::enclose_cap";
/// Maximum quadtree cells inspected per plane/B-spline cap enclosure before failing closed.
const MAX_QUADTREE_CELLS: usize = 256;
/// Maximum quadtree subdivision depth for plane/B-spline cap enclosure.
const MAX_QUADTREE_DEPTH: usize = 16;
/// Maximum subdivision segments per UV Bézier span in the certified 2D ray-caster.
const MAX_RAY_SUBSEGS: usize = 128;
/// Maximum subdivision depth per UV Bézier span in the certified 2D ray-caster.
const MAX_RAY_DEPTH: usize = 24;
/// Maximum subdivision segments per 3D edge Bézier span in the certified global ball clearance test.
const MAX_EDGE_SUBSEGS: usize = 64;
/// Maximum subdivision depth per 3D edge Bézier span in the certified global ball clearance test.
const MAX_EDGE_DEPTH: usize = 12;

/// Exact integer ray directions rotated through the same query point `(u0, v0)` when a ray
/// hits a span endpoint or fails to resolve monotonicity.
const RAY_DIRS: [(f64, f64); 6] = [
    (1.0, 0.0),
    (0.0, 1.0),
    (3.0, 4.0),
    (-5.0, 12.0),
    (8.0, -15.0),
    (7.0, 24.0),
];

/// Outcome of the proved `#2412` cap-enclosure check.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum CapVerdict {
    /// Proved the entire trimmed cap stays within `approx_tol_3d` of the opposing surface
    /// and `Point3` is a certified contact witness within `min(approx_tol_3d, face_tol_i)` of
    /// both trimmed faces.
    Collapse(Point3),
    /// Proved the cap exceeds `approx_tol_3d` or is not a single local cap. Must NOT be collapsed.
    KeepCrossing,
    /// Proved the entire cap stays within `approx_tol_3d` as for [`CapVerdict::Collapse`], the
    /// point its middle and proved to be on both trimmed faces, but a real trim boundary or hole
    /// of one of them cuts it, so it is a crossing. A boolean that is refused may take it as a
    /// touch at that point ([`crate::kernel::ContactReadings::closing_kept_caps`]).
    CutByTrim(Point3),
    /// As [`CapVerdict::CutByTrim`], but whether a trim boundary cuts the cap could not be
    /// decided. Callers keep the crossing and count the decline, as for
    /// [`CapVerdict::Undecided`], and a boolean that is refused may take it as a touch: that it
    /// is within the tolerance is proved.
    TrimUndecided(Point3),
    /// Supported pair kind where neither collapse nor crossing could be proved (search budget
    /// exhausted, cap height straddles `[tau_upper, tau_lower]`, or failed geometric query).
    /// Callers keep the crossing and count the decline.
    Undecided,
    /// Pair kind has no enclosure yet, or the cap of a plane/B-spline pair lies across the
    /// B-spline's seam (or its curve is open), or its blend has no certified bound: the
    /// enclosure proves nothing there.
    Unsupported,
}

/// Three-way outcome of [`edge_curve_strictly_outside_ball`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EdgeBallVerdict {
    /// Proved every point of the edge curve lies strictly outside `B(witness, clearance)`.
    StrictlyOutside,
    /// Proved a point of the edge curve lies inside or on `B(witness, clearance)`.
    EntersBall,
    /// Could not decide (unsupported curve kind, non-finite arithmetic, or budget exhausted).
    Undecided,
}

/// Outcome of [`cap_footprint_inside_trimmed_face`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FootprintVerdict {
    /// Proved `witness` lies on the trimmed face and the entire 3D ball clears all real trims.
    Inside,
    /// `witness` lies on the trimmed face or its boundary, and a real trim/pinhole enters the ball.
    CutByTrim,
    /// `witness` lies on the trimmed face, but whether a trim enters the ball could not be decided
    /// (unsupported edge curve, or budget exhausted).
    TrimUndecided,
    /// `witness` is not on the trimmed face: the middle of a cap round a hole of it. The cap's
    /// rim may cross the face even so.
    WitnessOutside,
    /// Could not decide where `witness` lies (failed classification).
    Undecided,
}

/// The verdict on a cap proved within the tolerance whose middle is `p_mid`, from its footprints
/// on the two trimmed faces. A cap with its middle off a face is no touch: the middle would be
/// dropped there, and with it the part of the crossing that is on both faces.
fn trimmed_cap_verdict(footprints: [FootprintVerdict; 2], p_mid: Point3) -> CapVerdict {
    use FootprintVerdict::{CutByTrim, Inside, TrimUndecided, Undecided, WitnessOutside};
    match footprints {
        [Inside, Inside] => CapVerdict::Collapse(p_mid),
        [WitnessOutside, _]
        | [_, WitnessOutside]
        | [CutByTrim, Undecided]
        | [Undecided, CutByTrim] => CapVerdict::KeepCrossing,
        [Undecided, _] | [_, Undecided] => CapVerdict::Undecided,
        [CutByTrim, _] | [_, CutByTrim] => CapVerdict::CutByTrim(p_mid),
        [TrimUndecided, _] | [_, TrimUndecided] => CapVerdict::TrimUndecided(p_mid),
    }
}

/// Three-way outcome of analytic cap geometry enclosure (`plane_sphere` / `sphere_sphere`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum AnalyticCapOutcome {
    /// Proved unique shallow cap within `tau_upper` with certified `p_mid` and 3D footprints.
    WithinTol {
        p0: Point3,
        p1: Point3,
        p_mid: Point3,
        r0: f64,
        r1: f64,
    },
    /// Proved the intersection is NOT a collapsible single sub-tolerance cap.
    ProvedCrossing,
    /// Interval straddled tolerance / model error exhausted budget / non-finite arithmetic.
    Undecided,
}

/// Mutable handle to one or two B-reps holding the two intersecting faces.
pub(crate) enum CapBreps<'a> {
    /// Both faces live in the same B-rep.
    One(&'a mut Brep),
    /// The two faces live in distinct B-reps.
    Two(&'a mut Brep, &'a mut Brep),
}

impl CapBreps<'_> {
    fn brep_mut(&mut self, side: usize) -> &mut Brep {
        match self {
            Self::One(b) => b,
            Self::Two(b0, b1) => {
                if side == 0 {
                    b0
                } else {
                    b1
                }
            }
        }
    }
}

/// Interval 3-vector.
#[derive(Debug, Clone, Copy)]
struct Ivl3 {
    x: Ivl,
    y: Ivl,
    z: Ivl,
}

impl Ivl3 {
    fn point(v: Vec3) -> Self {
        Self {
            x: Ivl::from(v.x),
            y: Ivl::from(v.y),
            z: Ivl::from(v.z),
        }
    }

    fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    fn add(self, o: Self) -> Self {
        Self {
            x: self.x + o.x,
            y: self.y + o.y,
            z: self.z + o.z,
        }
    }

    fn sub(self, o: Self) -> Self {
        Self {
            x: self.x - o.x,
            y: self.y - o.y,
            z: self.z - o.z,
        }
    }

    fn scale(self, s: Ivl) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
            z: self.z * s,
        }
    }

    fn dot(self, o: Self) -> Ivl {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    fn cross(self, o: Self) -> Self {
        Self {
            x: self.y * o.z - self.z * o.y,
            y: self.z * o.x - self.x * o.z,
            z: self.x * o.y - self.y * o.x,
        }
    }

    fn length(self) -> Ivl {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }

    fn mid_point(self) -> Point3 {
        Point3::new(self.x.mid(), self.y.mid(), self.z.mid())
    }

    /// Upper bound on the Euclidean distance from [`Self::mid_point`] to any point in `self`.
    fn half_diag_hi(self) -> f64 {
        let mid = self.mid_point();
        let dx = (self.x - Ivl::from(mid.x)).mag();
        let dy = (self.y - Ivl::from(mid.y)).mag();
        let dz = (self.z - Ivl::from(mid.z)).mag();
        (Ivl::from(dx) * Ivl::from(dx)
            + Ivl::from(dy) * Ivl::from(dy)
            + Ivl::from(dz) * Ivl::from(dz))
        .sqrt()
        .hi
    }

    fn hull(self, o: Self) -> Self {
        Self {
            x: self.x.hull(o.x),
            y: self.y.hull(o.y),
            z: self.z.hull(o.z),
        }
    }
}

/// Exact interval negation (zero rounding).
#[inline]
fn ivl_neg(x: Ivl) -> Ivl {
    if x.is_finite() {
        Ivl::new(-x.hi, -x.lo)
    } else {
        Ivl::whole()
    }
}

/// Interval absolute value.
#[inline]
fn ivl_abs(x: Ivl) -> Ivl {
    if !x.is_finite() {
        Ivl::whole()
    } else if x.lo >= 0.0 {
        x
    } else if x.hi <= 0.0 {
        Ivl::new(-x.hi, -x.lo)
    } else {
        Ivl::new(0.0, x.mag())
    }
}

/// Homogeneous 3D interval control point `(X, Y, Z, W)`.
type HomogPt = (Ivl, Ivl, Ivl, Ivl);

/// Exact plane description enclosed in interval arithmetic.
#[derive(Debug, Clone, Copy)]
struct PlaneData {
    origin: Vec3,
    normal: Ivl3,
    normal_len: Ivl,
    unit_normal: Ivl3,
    eps: f64,
}

impl PlaneData {
    fn from_surface(surface: &Surface) -> Option<Self> {
        let AnalyticSupport::Plane { placement, .. } = AnalyticSupport::of(surface)? else {
            return None;
        };
        let origin = placement.origin();
        let x = Ivl3::point(placement.x_axis());
        let y = Ivl3::point(placement.y_axis());
        let normal = x.cross(y);
        let normal_len = normal.length();
        if !normal.is_finite() || !normal_len.is_finite() || normal_len.lo <= 0.0 {
            return None;
        }
        let unit_normal = Ivl3 {
            x: normal.x / normal_len,
            y: normal.y / normal_len,
            z: normal.z / normal_len,
        };
        if !unit_normal.is_finite() {
            return None;
        }
        let eps = definition_bound(surface);
        if !eps.is_finite() || eps < 0.0 {
            return None;
        }
        Some(Self {
            origin,
            normal,
            normal_len,
            unit_normal,
            eps,
        })
    }

    fn point_distance_hi(&self, p: Point3) -> f64 {
        let d = Ivl3::point(p)
            .sub(Ivl3::point(self.origin))
            .dot(self.unit_normal);
        let dist = ivl_abs(d) + Ivl::from(self.eps);
        if dist.is_finite() {
            dist.hi
        } else {
            f64::INFINITY
        }
    }
}

/// Exact sphere (or certified `BallPatch`) description.
#[derive(Debug, Clone, Copy)]
struct SphereData {
    centre: Vec3,
    radius: f64,
    eps: f64,
}

impl SphereData {
    fn from_surface(surface: &Surface) -> Option<Self> {
        let (centre, radius, eps) = match surface.kind() {
            SurfaceKind::Sphere(sp) => (
                sp.base.position.origin(),
                sp.radius,
                definition_bound(surface),
            ),
            SurfaceKind::BallPatch(bp) => {
                let r = bp.radius();
                let ball_eps = round_up(ON_SPHERE_REL_TOL * r);
                (
                    bp.centre(),
                    r,
                    round_up(definition_bound(surface) + ball_eps),
                )
            }
            _ => return None,
        };
        if !centre.x.is_finite()
            || !centre.y.is_finite()
            || !centre.z.is_finite()
            || !radius.is_finite()
            || radius <= 0.0
            || !eps.is_finite()
            || eps < 0.0
        {
            return None;
        }
        Some(Self {
            centre,
            radius,
            eps,
        })
    }

    fn point_distance_hi(&self, p: Point3) -> f64 {
        let r = Ivl3::point(p).sub(Ivl3::point(self.centre)).length();
        let dist = ivl_abs(r - Ivl::from(self.radius)) + Ivl::from(self.eps);
        if dist.is_finite() {
            dist.hi
        } else {
            f64::INFINITY
        }
    }
}

/// B-spline surface (or `ProceduralBlend` carrying a net and definition bound).
#[derive(Clone, Copy)]
struct BSplineData<'a> {
    bsp: &'a BSplineSurface,
    eps: f64,
    uncertified: bool,
}

impl<'a> BSplineData<'a> {
    fn from_surface(surface: &'a Surface) -> Option<Self> {
        let (bsp, eps, uncertified) = match surface.kind() {
            SurfaceKind::BSpline(b) => (b, 0.0, false),
            SurfaceKind::ProceduralBlend(pb) => (
                &pb.net,
                definition_bound(surface),
                pb.definition().uncertified,
            ),
            _ => return None,
        };
        if !eps.is_finite() || eps < 0.0 {
            return None;
        }
        Some(Self {
            bsp,
            eps,
            uncertified,
        })
    }
}

/// Surface kinds supported by the `#2412` cap enclosure.
enum SupportedSurface<'a> {
    Plane(PlaneData),
    Sphere(SphereData),
    BSpline(BSplineData<'a>),
}

impl<'a> SupportedSurface<'a> {
    fn classify(surface: &'a Surface) -> Option<Self> {
        if let Some(p) = PlaneData::from_surface(surface) {
            return Some(Self::Plane(p));
        }
        if let Some(s) = SphereData::from_surface(surface) {
            return Some(Self::Sphere(s));
        }
        if let Some(b) = BSplineData::from_surface(surface) {
            return Some(Self::BSpline(b));
        }
        None
    }
}

/// Proved `#2412` cap-enclosure classification for one intersection curve between two faces.
///
/// Propagates [`SolidError::Unported`](crate::error::SolidError::Unported) and cancellation;
/// non-fatal geometric query failures return [`CapVerdict::Undecided`]. `patches` is the pair's
/// own, the same for all its curves.
pub(crate) fn enclose_cap(
    k: &Kernel,
    breps: &mut CapBreps<'_>,
    faces: [FaceId; 2],
    surfaces: [&Surface; 2],
    uv_curves: [Option<&Curve>; 2],
    patches: &mut PairPatches,
    approx_tol_3d: f64,
) -> Result<CapVerdict> {
    if !approx_tol_3d.is_finite() || approx_tol_3d <= 0.0 {
        return Ok(CapVerdict::Undecided);
    }
    let s0 = SupportedSurface::classify(surfaces[0]);
    let s1 = SupportedSurface::classify(surfaces[1]);
    match (s0, s1) {
        (Some(SupportedSurface::Plane(pln)), Some(SupportedSurface::Sphere(sph))) => {
            enclose_plane_sphere(
                k,
                breps,
                [faces[0], faces[1]],
                [0, 1],
                pln,
                sph,
                approx_tol_3d,
            )
        }
        (Some(SupportedSurface::Sphere(sph)), Some(SupportedSurface::Plane(pln))) => {
            enclose_plane_sphere(
                k,
                breps,
                [faces[1], faces[0]],
                [1, 0],
                pln,
                sph,
                approx_tol_3d,
            )
        }
        (Some(SupportedSurface::Sphere(sp0)), Some(SupportedSurface::Sphere(sp1))) => {
            enclose_sphere_sphere(k, breps, faces, sp0, sp1, approx_tol_3d)
        }
        (Some(SupportedSurface::Plane(pln)), Some(SupportedSurface::BSpline(bsp))) => {
            enclose_plane_bspline(
                k,
                breps,
                [faces[0], faces[1]],
                [0, 1],
                pln,
                bsp,
                uv_curves[1],
                patches,
                approx_tol_3d,
            )
        }
        (Some(SupportedSurface::BSpline(bsp)), Some(SupportedSurface::Plane(pln))) => {
            enclose_plane_bspline(
                k,
                breps,
                [faces[1], faces[0]],
                [1, 0],
                pln,
                bsp,
                uv_curves[0],
                patches,
                approx_tol_3d,
            )
        }
        _ => Ok(CapVerdict::Unsupported),
    }
}

/// Effective upper and lower tolerances `(tau_upper, tau_lower)` accounting for surface
/// definition bounds `eps0 + eps1`. Returns `None` if `tau_lower` is non-finite.
fn effective_tols(tol: f64, eps0: f64, eps1: f64) -> Option<(f64, f64)> {
    let eps = round_up(eps0 + eps1);
    let tau_upper = round_down(tol - eps);
    let tau_lower = round_up(tol + eps);
    if tau_upper.is_finite() && tau_lower.is_finite() {
        Some((tau_upper, tau_lower))
    } else {
        None
    }
}

/// Checks whether an edge `e` of face `f` is an internal seam or closed-pole edge of `f`
/// rather than a real 3D trim boundary of `f`.
fn is_internal_seam_or_pole_edge(k: &Kernel, b: &Brep, f: FaceId, e: EdgeId) -> Result<bool> {
    if edge::face_on_both_sides(b, e, f)? {
        return Ok(true);
    }
    let rec = b.edge(e)?;
    let Some(crv) = rec.curve.as_ref() else {
        return Ok(false);
    };
    let edge_tol = edge::tolerance(b, e)?;
    let is_degen = match crv.is_degenerate(k, edge_tol, Some(&rec.interval)) {
        Ok(d) => d,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => false,
    };
    if !is_degen {
        return Ok(false);
    }
    // A degenerate edge is an internal parametric pole only when every face adjacent to it
    // is `f` itself (otherwise it meets another face and is a real boundary). Note that if a
    // non-closed patch has a pinched degenerate edge, the adjacent non-degenerate boundary
    // edges still meet at that exact point and are checked below.
    for eu in edge::edgeuses(b, e, None, None)? {
        if let Some(adj_face) = eu1::face(b, eu)? {
            if adj_face != f {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Certified global lower bound proving every point of 3D curve `crv` over `edge_ivl` lies
/// strictly outside the closed ball `B(witness, clearance)`.
///
/// Unlike a local closest-point drop (which can converge to a strict local minimum on the far
/// side of a rational ellipse hole while the near side cuts the cap), this decomposes the
/// curve's exact NURBS form into rational Bézier spans with Higham knot-insertion slack,
/// clips to `edge_ivl` via outward-rounded interval de Casteljau, and proves either global
/// clearance ([`EdgeBallVerdict::StrictlyOutside`]) or ball entry
/// ([`EdgeBallVerdict::EntersBall`]), returning [`EdgeBallVerdict::Undecided`] for
/// unsupported curve kinds or budget exhaustion.
fn edge_curve_strictly_outside_ball(
    k: &Kernel,
    crv: &Curve,
    edge_ivl: Extent1d,
    witness: Point3,
    clearance: f64,
) -> Result<EdgeBallVerdict> {
    if !clearance.is_finite() || clearance < 0.0 {
        return Ok(EdgeBallVerdict::Undecided);
    }
    let Some(bsp) = (match crv.bspline_part(k) {
        Ok(b) => b,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => return Ok(EdgeBallVerdict::Undecided),
    }) else {
        return Ok(EdgeBallVerdict::Undecided);
    };
    let Ok(nurb) = bsp.nurb_ref() else {
        return Ok(EdgeBallVerdict::Undecided);
    };
    let deg = nurb.degree();
    if deg == 0 || deg > MAX_SHORT_DEGREE {
        return Ok(EdgeBallVerdict::Undecided);
    }

    let mut max_xyz = 0.0_f64;
    let mut max_w = 0.0_f64;
    for c in nurb.cpts() {
        let w = if c.w == NOW { 1.0 } else { c.w };
        if !c.x.is_finite() || !c.y.is_finite() || !c.z.is_finite() || !w.is_finite() || w <= 0.0 {
            return Ok(EdgeBallVerdict::Undecided);
        }
        max_xyz = max_xyz.max(c.x.abs()).max(c.y.abs()).max(c.z.abs());
        max_w = max_w.max(w.abs());
    }
    let levels = deg.saturating_mul(deg.saturating_sub(1)) / 2;
    let g = gamma(8usize.saturating_mul(levels).saturating_add(16));
    let slack_xyz = round_up(g * max_xyz);
    let slack_w = round_up(g * max_w);

    let Ok(bez_segs) = nurb.decompose_bez() else {
        return Ok(EdgeBallVerdict::Undecided);
    };
    if bez_segs.is_empty() {
        return Ok(EdgeBallVerdict::Undecided);
    }

    let w_ivl = Ivl3::point(witness);
    let (e_lo, e_hi) = (edge_ivl.min(), edge_ivl.max());
    let has_valid_edge_ivl = e_lo.is_finite() && e_hi.is_finite() && e_lo <= e_hi;

    let mut any_undecided = false;

    for seg in &bez_segs {
        k.check_cancelled(OP)?;
        let knots = seg.knots();
        let (Some(&t_lo), Some(&t_hi)) = (knots.first(), knots.last()) else {
            return Ok(EdgeBallVerdict::Undecided);
        };
        if has_valid_edge_ivl && (t_hi < e_lo || t_lo > e_hi) {
            continue;
        }
        let mut pts = Vec::new();
        for c in seg.cpts() {
            let w_raw = if c.w == NOW { 1.0 } else { c.w };
            let x = Ivl::checked(c.x - slack_xyz, c.x + slack_xyz);
            let y = Ivl::checked(c.y - slack_xyz, c.y + slack_xyz);
            let z = Ivl::checked(c.z - slack_xyz, c.z + slack_xyz);
            let w = Ivl::checked(w_raw - slack_w, w_raw + slack_w);
            if !x.is_finite() || !y.is_finite() || !z.is_finite() || !w.is_finite() || w.lo <= 0.0 {
                return Ok(EdgeBallVerdict::Undecided);
            }
            pts.push((x, y, z, w));
        }

        // Clip segment to `edge_ivl` when `edge_ivl` trims inside `[t_lo, t_hi]`.
        if has_valid_edge_ivl && t_lo < t_hi {
            let mut cur_lo = t_lo;
            let cur_hi = t_hi;
            let a = cur_lo.max(e_lo);
            let b = cur_hi.min(e_hi);
            if a > cur_lo {
                let t =
                    (Ivl::from(a) - Ivl::from(cur_lo)) / (Ivl::from(cur_hi) - Ivl::from(cur_lo));
                if !t.is_finite() || t.lo < 0.0 || t.hi > 1.0 {
                    return Ok(EdgeBallVerdict::Undecided);
                }
                let Some((_, right)) = split_homog_1d(&pts, t) else {
                    return Ok(EdgeBallVerdict::Undecided);
                };
                pts = right;
                cur_lo = a;
            }
            if b < cur_hi && cur_lo < cur_hi {
                let t =
                    (Ivl::from(b) - Ivl::from(cur_lo)) / (Ivl::from(cur_hi) - Ivl::from(cur_lo));
                if !t.is_finite() || t.lo < 0.0 || t.hi > 1.0 {
                    return Ok(EdgeBallVerdict::Undecided);
                }
                let Some((left, _)) = split_homog_1d(&pts, t) else {
                    return Ok(EdgeBallVerdict::Undecided);
                };
                pts = left;
            }
        }

        let mut stack: Vec<(Vec<HomogPt>, usize)> = vec![(pts, 0)];
        let mut processed = 0usize;
        while let Some((sub, depth)) = stack.pop() {
            processed += 1;
            if processed > MAX_EDGE_SUBSEGS {
                any_undecided = true;
                break;
            }
            if processed % 16 == 1 {
                k.check_cancelled(OP)?;
            }
            let mut hull: Option<Ivl3> = None;
            for &(x, y, z, w) in &sub {
                let p = Ivl3 {
                    x: x / w,
                    y: y / w,
                    z: z / w,
                };
                if !p.is_finite() {
                    return Ok(EdgeBallVerdict::Undecided);
                }
                hull = Some(match hull {
                    Some(h) => h.hull(p),
                    None => p,
                });
            }
            let Some(b3) = hull else {
                return Ok(EdgeBallVerdict::Undecided);
            };
            // Certified lower bound on Euclidean distance from `witness` to the 3D box `b3`.
            let dx = (b3.x - w_ivl.x).mig();
            let dy = (b3.y - w_ivl.y).mig();
            let dz = (b3.z - w_ivl.z).mig();
            let d_lo = (Ivl::from(dx) * Ivl::from(dx)
                + Ivl::from(dy) * Ivl::from(dy)
                + Ivl::from(dz) * Ivl::from(dz))
            .sqrt();
            if d_lo.is_finite() && d_lo.lo > clearance {
                continue;
            }

            // Early reject if either endpoint is proved inside the closed ball.
            for end in [sub.first(), sub.last()].into_iter().flatten() {
                let p = Ivl3 {
                    x: end.0 / end.3,
                    y: end.1 / end.3,
                    z: end.2 / end.3,
                };
                let d_end = p.sub(w_ivl).length();
                if d_end.is_finite() && d_end.hi <= clearance {
                    return Ok(EdgeBallVerdict::EntersBall);
                }
            }

            if depth >= MAX_EDGE_DEPTH {
                any_undecided = true;
                continue;
            }
            let Some((left, right)) = split_homog_1d(&sub, Ivl::from(0.5)) else {
                return Ok(EdgeBallVerdict::Undecided);
            };
            stack.push((right, depth + 1));
            stack.push((left, depth + 1));
        }
    }

    Ok(if any_undecided {
        EdgeBallVerdict::Undecided
    } else {
        EdgeBallVerdict::StrictlyOutside
    })
}

/// Proves whether `witness` lies on trimmed face `f` and the entire 3D ball
/// `B(witness, radius + surface_eps)` clears every real trim boundary edge
/// (via [`edge_curve_strictly_outside_ball`], a certified global lower bound) and every
/// isolated vertex-only loop of `f`.
///
/// When `allow_seam_or_pole_class` is `true`, `witness` may classify as `Edge` or `Vertex`
/// (e.g. a sphere's pole or seam); real boundary edges are still checked against `radius`.
fn cap_footprint_inside_trimmed_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    witness: Point3,
    radius: f64,
    surface_eps: f64,
    allow_seam_or_pole_class: bool,
) -> Result<FootprintVerdict> {
    if !radius.is_finite() || radius < 0.0 || !surface_eps.is_finite() || surface_eps < 0.0 {
        return Ok(FootprintVerdict::Undecided);
    }
    let face_tol = face2::tolerance(b, f)?;
    if !face_tol.is_finite() {
        return Ok(FootprintVerdict::Undecided);
    }
    let pct = match point_3d_classify(k, b, f, witness, face_tol) {
        Ok(c) => c,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => return Ok(FootprintVerdict::Undecided),
    };
    match pct {
        PointClassType::Face => {}
        PointClassType::Edge | PointClassType::Vertex if allow_seam_or_pole_class => {}
        PointClassType::Edge | PointClassType::Vertex => return Ok(FootprintVerdict::CutByTrim),
        _ => return Ok(FootprintVerdict::WitnessOutside),
    }

    let mut any_undecided = false;

    // Check every real boundary edge of `f` (skipping internal seams and closed poles)
    // using a certified global interval Bézier lower bound — never a local drop.
    let edges = face_edges(b, f)?;
    for e in edges {
        if is_internal_seam_or_pole_edge(k, b, f, e)? {
            continue;
        }
        let rec = b.edge(e)?;
        let Some(crv) = rec.curve.as_ref() else {
            return Ok(FootprintVerdict::TrimUndecided);
        };
        let edge_tol = edge::tolerance(b, e)?;
        let clearance = round_up(radius + round_up(surface_eps + round_up(edge_tol + face_tol)));
        match edge_curve_strictly_outside_ball(k, crv, rec.interval, witness, clearance)? {
            EdgeBallVerdict::StrictlyOutside => {}
            EdgeBallVerdict::EntersBall => return Ok(FootprintVerdict::CutByTrim),
            EdgeBallVerdict::Undecided => any_undecided = true,
        }
    }

    // Check any isolated vertex-only loops (pinholes) on `f`.
    if let Some(fu) = b.face(f)?.faceuse {
        for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
            if !loopuse::is_vertex_loopuse(b, lu)? {
                continue;
            }
            if let LoopuseStart::Vertexuse(Some(vu)) = b.loopuse(lu)?.start {
                if let Some(v) = b.vertexuse(vu)?.vertex {
                    let vp = vertex::point(b, v)?;
                    let vtol = vertex::tolerance(b, v)?;
                    let clearance =
                        round_up(radius + round_up(surface_eps + round_up(vtol + face_tol)));
                    let dist = Ivl3::point(witness).sub(Ivl3::point(vp)).length();
                    if !dist.is_finite() {
                        any_undecided = true;
                    } else if dist.hi <= clearance {
                        return Ok(FootprintVerdict::CutByTrim);
                    } else if dist.lo <= clearance {
                        any_undecided = true;
                    }
                }
            }
        }
    }

    Ok(if any_undecided {
        FootprintVerdict::TrimUndecided
    } else {
        FootprintVerdict::Inside
    })
}

// ---- Pair 1: Plane vs. Sphere / BallPatch ---------------------------------------------------

/// Exact outward-rounded enclosure of a Plane vs. Sphere cap.
fn enclose_plane_sphere(
    k: &Kernel,
    breps: &mut CapBreps<'_>,
    faces: [FaceId; 2], // [f_pln, f_sph]
    sides: [usize; 2],  // [side_pln, side_sph]
    pln: PlaneData,
    sph: SphereData,
    tol: f64,
) -> Result<CapVerdict> {
    let Some((tau_upper, tau_lower)) = effective_tols(tol, pln.eps, sph.eps) else {
        return Ok(CapVerdict::Undecided);
    };
    let tol_pln = tol.min(face2::tolerance(breps.brep_mut(sides[0]), faces[0])?);
    let tol_sph = tol.min(face2::tolerance(breps.brep_mut(sides[1]), faces[1])?);
    let (p_pln, p_sph, p_mid, r_pln, r_sph) =
        match plane_sphere_geometry(pln, sph, tol_pln, tol_sph, tau_upper, tau_lower) {
            AnalyticCapOutcome::WithinTol {
                p0,
                p1,
                p_mid,
                r0,
                r1,
            } => (p0, p1, p_mid, r0, r1),
            AnalyticCapOutcome::ProvedCrossing => return Ok(CapVerdict::KeepCrossing),
            AnalyticCapOutcome::Undecided => return Ok(CapVerdict::Undecided),
        };

    let pln_v = cap_footprint_inside_trimmed_face(
        k,
        breps.brep_mut(sides[0]),
        faces[0],
        p_pln,
        r_pln,
        pln.eps,
        false,
    )?;

    let sph_v = cap_footprint_inside_trimmed_face(
        k,
        breps.brep_mut(sides[1]),
        faces[1],
        p_sph,
        r_sph,
        sph.eps,
        true,
    )?;

    Ok(trimmed_cap_verdict([pln_v, sph_v], p_mid))
}

/// Pure geometric enclosure for Plane vs. Sphere.
fn plane_sphere_geometry(
    pln: PlaneData,
    sph: SphereData,
    tol_pln: f64,
    tol_sph: f64,
    tau_upper: f64,
    tau_lower: f64,
) -> AnalyticCapOutcome {
    let c_ivl = Ivl3::point(sph.centre);
    let o_ivl = Ivl3::point(pln.origin);
    let d_signed = c_ivl.sub(o_ivl).dot(pln.unit_normal);
    if !d_signed.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }
    // Require a unique shallow side (plane strictly away from sphere center: 0 not in d_signed).
    let (d_abs, dir) = if d_signed.lo > 0.0 {
        // Sphere center is on +normal side -> cap apex points along -normal.
        (
            d_signed,
            Ivl3 {
                x: ivl_neg(pln.unit_normal.x),
                y: ivl_neg(pln.unit_normal.y),
                z: ivl_neg(pln.unit_normal.z),
            },
        )
    } else if d_signed.hi < 0.0 {
        // Sphere center is on -normal side -> cap apex points along +normal.
        (ivl_neg(d_signed), pln.unit_normal)
    } else {
        // Plane passes through (or straddles) the sphere center: height is ~R.
        let r_ivl = Ivl::from(sph.radius);
        let h_eq = r_ivl - ivl_abs(d_signed);
        return if h_eq.is_finite() && h_eq.lo > tau_lower {
            AnalyticCapOutcome::ProvedCrossing
        } else {
            AnalyticCapOutcome::Undecided
        };
    };

    let r_ivl = Ivl::from(sph.radius);
    let h = r_ivl - d_abs;
    if !h.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }
    if h.lo > tau_lower || h.hi < 0.0 || h.lo >= sph.radius {
        return AnalyticCapOutcome::ProvedCrossing;
    }
    if !tau_upper.is_finite() || tau_upper <= 0.0 || h.hi > tau_upper || h.lo < 0.0 {
        return AnalyticCapOutcome::Undecided;
    }
    if h.hi >= sph.radius {
        return AnalyticCapOutcome::Undecided;
    }

    let p_sph_ivl = c_ivl.add(dir.scale(r_ivl));
    let p_pln_ivl = c_ivl.add(dir.scale(d_abs));
    let p_mid_ivl = p_sph_ivl.add(p_pln_ivl).scale(Ivl::from(0.5));
    if !p_sph_ivl.is_finite() || !p_pln_ivl.is_finite() || !p_mid_ivl.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }

    let p_sph = p_sph_ivl.mid_point();
    let p_pln = p_pln_ivl.mid_point();
    let p_mid = p_mid_ivl.mid_point();

    // Certify emitted contact point lies within each face's acceptance tolerance so
    // downstream `point_3d_classify` at `face_tol` can never discard it.
    if !(pln.point_distance_hi(p_mid) <= tol_pln && sph.point_distance_hi(p_mid) <= tol_sph) {
        return AnalyticCapOutcome::Undecided;
    }

    // 3D cap footprints: disk radius sqrt((R + d) h) on plane, chord radius sqrt(2 R h) on sphere.
    let r_cap = ((r_ivl + d_abs) * h).sqrt();
    let r_chord = (Ivl::from(2.0) * r_ivl * h).sqrt();
    if !r_cap.is_finite() || !r_chord.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }
    let r_pln = round_up(r_cap.hi + p_pln_ivl.half_diag_hi());
    let r_sph = round_up(r_chord.hi + p_sph_ivl.half_diag_hi());
    if !r_pln.is_finite() || !r_sph.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }

    AnalyticCapOutcome::WithinTol {
        p0: p_pln,
        p1: p_sph,
        p_mid,
        r0: r_pln,
        r1: r_sph,
    }
}

// ---- Pair 2: Sphere / BallPatch vs. Sphere / BallPatch --------------------------------------

/// Exact outward-rounded enclosure of a Sphere vs. Sphere cap (both external lens caps and
/// internal crescent caps, rejecting near-concentric equal-radius hemispheres).
fn enclose_sphere_sphere(
    k: &Kernel,
    breps: &mut CapBreps<'_>,
    faces: [FaceId; 2],
    sp0: SphereData,
    sp1: SphereData,
    tol: f64,
) -> Result<CapVerdict> {
    let Some((tau_upper, tau_lower)) = effective_tols(tol, sp0.eps, sp1.eps) else {
        return Ok(CapVerdict::Undecided);
    };
    let tol0 = tol.min(face2::tolerance(breps.brep_mut(0), faces[0])?);
    let tol1 = tol.min(face2::tolerance(breps.brep_mut(1), faces[1])?);
    let (p0, p1, p_mid, r0, r1) =
        match sphere_sphere_geometry(sp0, sp1, tol0, tol1, tau_upper, tau_lower) {
            AnalyticCapOutcome::WithinTol {
                p0,
                p1,
                p_mid,
                r0,
                r1,
            } => (p0, p1, p_mid, r0, r1),
            AnalyticCapOutcome::ProvedCrossing => return Ok(CapVerdict::KeepCrossing),
            AnalyticCapOutcome::Undecided => return Ok(CapVerdict::Undecided),
        };

    let v0 =
        cap_footprint_inside_trimmed_face(k, breps.brep_mut(0), faces[0], p0, r0, sp0.eps, true)?;
    let v1 =
        cap_footprint_inside_trimmed_face(k, breps.brep_mut(1), faces[1], p1, r1, sp1.eps, true)?;

    Ok(trimmed_cap_verdict([v0, v1], p_mid))
}

/// Pure geometric enclosure for Sphere vs. Sphere.
fn sphere_sphere_geometry(
    sp0: SphereData,
    sp1: SphereData,
    tol0: f64,
    tol1: f64,
    tau_upper: f64,
    tau_lower: f64,
) -> AnalyticCapOutcome {
    let c0 = Ivl3::point(sp0.centre);
    let c1 = Ivl3::point(sp1.centre);
    let delta = c1.sub(c0);
    let d2 = delta.dot(delta);
    let dist = d2.sqrt();
    if !dist.is_finite() || dist.lo <= 0.0 {
        return AnalyticCapOutcome::Undecided;
    }
    let u = Ivl3 {
        x: delta.x / dist,
        y: delta.y / dist,
        z: delta.z / dist,
    };
    if !u.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }

    let r0_ivl = Ivl::from(sp0.radius);
    let r1_ivl = Ivl::from(sp1.radius);
    let r_diff_abs = ivl_abs(r0_ivl - r1_ivl);

    // External overlap depth `R0 + R1 - D` and internal crescent depth `D - |R0 - R1|`.
    let s_ext = (r0_ivl + r1_ivl) - dist;
    let s_int = dist - r_diff_abs;
    let s_opp = dist + r_diff_abs;
    if !s_ext.is_finite() || !s_int.is_finite() || !s_opp.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }
    // Not a proper intersecting pair (`|R0 - R1| < D < R0 + R1`) or both branches proved past tol.
    if s_ext.hi <= 0.0 || s_int.hi <= 0.0 || (s_ext.lo > tau_lower && s_int.lo > tau_lower) {
        return AnalyticCapOutcome::ProvedCrossing;
    }
    if !tau_upper.is_finite() || tau_upper <= 0.0 {
        return AnalyticCapOutcome::Undecided;
    }

    // Plane of intersection circle along `u` from `c0`: `a = (D^2 + R0^2 - R1^2) / (2 D)`.
    let a = (d2 + r0_ivl * r0_ivl - r1_ivl * r1_ivl) / (Ivl::from(2.0) * dist);
    if !a.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }

    let (p0_ivl, p1_ivl, h0, h1) =
        if s_ext.hi <= tau_upper && s_ext.lo >= 0.0 && s_int.lo > tau_lower {
            // Unique external shallow lens cap (`c0 + R0 u` meets `c1 - R1 u`).
            let h0 = r0_ivl - a;
            let h1 = r1_ivl - (dist - a);
            if !h0.is_finite() || !h1.is_finite() || h0.lo < 0.0 || h1.lo < 0.0 {
                return AnalyticCapOutcome::Undecided;
            }
            if h0.lo >= sp0.radius || h1.lo >= sp1.radius {
                return AnalyticCapOutcome::ProvedCrossing;
            }
            if h0.hi >= sp0.radius || h1.hi >= sp1.radius {
                return AnalyticCapOutcome::Undecided;
            }
            let neg_u = Ivl3 {
                x: ivl_neg(u.x),
                y: ivl_neg(u.y),
                z: ivl_neg(u.z),
            };
            (c0.add(u.scale(r0_ivl)), c1.add(neg_u.scale(r1_ivl)), h0, h1)
        } else if s_int.hi <= tau_upper && s_int.lo >= 0.0 && s_ext.lo > tau_lower {
            if s_opp.hi <= tau_upper || sp0.radius == sp1.radius {
                // Near-concentric spheres where both hemispheres stay within tolerance.
                return AnalyticCapOutcome::ProvedCrossing;
            }
            if s_opp.lo <= tau_lower {
                return AnalyticCapOutcome::Undecided;
            }
            if sp0.radius > sp1.radius {
                let h0 = r0_ivl - a;
                let h1 = r1_ivl - (a - dist);
                if !h0.is_finite() || !h1.is_finite() || h0.lo < 0.0 || h1.lo < 0.0 {
                    return AnalyticCapOutcome::Undecided;
                }
                if h0.lo >= sp0.radius || h1.lo >= sp1.radius {
                    return AnalyticCapOutcome::ProvedCrossing;
                }
                if h0.hi >= sp0.radius || h1.hi >= sp1.radius {
                    return AnalyticCapOutcome::Undecided;
                }
                (c0.add(u.scale(r0_ivl)), c1.add(u.scale(r1_ivl)), h0, h1)
            } else {
                let a1 = dist - a;
                let h1 = r1_ivl - a1;
                let h0 = r0_ivl - (a1 - dist);
                if !h0.is_finite() || !h1.is_finite() || h0.lo < 0.0 || h1.lo < 0.0 {
                    return AnalyticCapOutcome::Undecided;
                }
                if h0.lo >= sp0.radius || h1.lo >= sp1.radius {
                    return AnalyticCapOutcome::ProvedCrossing;
                }
                if h0.hi >= sp0.radius || h1.hi >= sp1.radius {
                    return AnalyticCapOutcome::Undecided;
                }
                let neg_u = Ivl3 {
                    x: ivl_neg(u.x),
                    y: ivl_neg(u.y),
                    z: ivl_neg(u.z),
                };
                (
                    c0.add(neg_u.scale(r0_ivl)),
                    c1.add(neg_u.scale(r1_ivl)),
                    h0,
                    h1,
                )
            }
        } else {
            return AnalyticCapOutcome::Undecided;
        };

    let p_mid_ivl = p0_ivl.add(p1_ivl).scale(Ivl::from(0.5));
    if !p0_ivl.is_finite() || !p1_ivl.is_finite() || !p_mid_ivl.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }
    let p0 = p0_ivl.mid_point();
    let p1 = p1_ivl.mid_point();
    let p_mid = p_mid_ivl.mid_point();

    if !(sp0.point_distance_hi(p_mid) <= tol0 && sp1.point_distance_hi(p_mid) <= tol1) {
        return AnalyticCapOutcome::Undecided;
    }

    // Exact 3D Euclidean chord radius of each cap about its apex: `sqrt(2 * R * h_cap)`.
    let chord0 = (Ivl::from(2.0) * r0_ivl * h0).sqrt();
    let chord1 = (Ivl::from(2.0) * r1_ivl * h1).sqrt();
    if !chord0.is_finite() || !chord1.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }
    let r0 = round_up(chord0.hi + p0_ivl.half_diag_hi());
    let r1 = round_up(chord1.hi + p1_ivl.half_diag_hi());
    if !r0.is_finite() || !r1.is_finite() {
        return AnalyticCapOutcome::Undecided;
    }

    AnalyticCapOutcome::WithinTol {
        p0,
        p1,
        p_mid,
        r0,
        r1,
    }
}

// ---- Pair 3: Plane vs. B-spline / ProceduralBlend -------------------------------------------

/// A 2D rational Bézier span in homogeneous coordinates `(X, Y, W)` with `W.lo > 0`, plus
/// its dehomogenized UV bounding box `[u_box, v_box]`.
#[derive(Debug, Clone)]
struct UvBezierSpan {
    pts: Vec<(Ivl, Ivl, Ivl)>,
    u_box: Ivl,
    v_box: Ivl,
}

/// Certified 2D point-in-loop classification returned by the rational Bézier ray-caster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UvClass {
    StrictlyInside,
    StrictlyOutside,
    Undecided,
}

/// A closed 2D UV loop decomposed into interval rational Bézier spans, its UV bounding box,
/// and an optional uncertainty tube around any sub-`1e-10` numerical closing bridge.
struct ClosedUvLoop {
    spans: Vec<UvBezierSpan>,
    loop_u: Ivl,
    loop_v: Ivl,
    gap_tube: Option<(Ivl, Ivl)>,
}

/// Homogeneous interval Bézier surface patch over UV box `[u_ivl] x [v_ivl]`, stored as
/// `(p + 1)` rows (in `u`) of `(q + 1)` points (in `v`), each `(X, Y, Z, W)` with `W.lo > 0`.
#[derive(Debug, Clone)]
struct IvlBezierPatch {
    rows: Vec<Vec<HomogPt>>,
    u_lo: f64,
    u_hi: f64,
    v_lo: f64,
    v_hi: f64,
    depth: usize,
}

/// Extract the NURBS curve backing a 2D UV curve when available.
fn extract_nurb_curve<'a>(
    k: &Kernel,
    curve: &'a Curve,
) -> Result<Option<std::borrow::Cow<'a, NurbCurve>>> {
    let Some(bsp) = (match curve.bspline_part(k) {
        Ok(b) => b,
        Err(err) if err.is_unported_or_cancelled() => return Err(err),
        Err(_) => return Ok(None),
    }) else {
        return Ok(None);
    };
    Ok(match bsp {
        std::borrow::Cow::Borrowed(b) => b.nurb_ref().ok().map(std::borrow::Cow::Borrowed),
        std::borrow::Cow::Owned(b) => b.nurb_ref().ok().cloned().map(std::borrow::Cow::Owned),
    })
}

/// Decompose a closed 2D UV curve into homogeneous interval Bézier spans with Higham
/// knot-insertion rounding slack.
///
/// Only accepts loops that are closed to numerical endpoint rounding (`<= 1e-10 * diag`).
/// When a non-zero rounding gap is present, returns a conservative uncertainty tube
/// `gap_tube` around the closing bridge so no quadtree cell touching it can be skipped as
/// `StrictlyOutside`. Returns `None` if the curve is open, invalid, or non-positive weight.
fn build_closed_uv_loop(nurb: &NurbCurve) -> Option<ClosedUvLoop> {
    let deg = nurb.degree();
    if deg == 0 || deg > MAX_SHORT_DEGREE {
        return None;
    }
    let mut max_xy = 0.0_f64;
    let mut max_w = 0.0_f64;
    for c in nurb.cpts() {
        let w = if c.w == NOW { 1.0 } else { c.w };
        if !c.x.is_finite() || !c.y.is_finite() || !w.is_finite() || w <= 0.0 {
            return None;
        }
        max_xy = max_xy.max(c.x.abs()).max(c.y.abs());
        max_w = max_w.max(w.abs());
    }
    let levels = deg.saturating_mul(deg.saturating_sub(1)) / 2;
    let g = gamma(8usize.saturating_mul(levels).saturating_add(16));
    let slack_xy = round_up(g * max_xy);
    let slack_w = round_up(g * max_w);

    let bez_segs = nurb.decompose_bez().ok()?;
    if bez_segs.is_empty() {
        return None;
    }

    let mut spans = Vec::new();
    let mut loop_u: Option<Ivl> = None;
    let mut loop_v: Option<Ivl> = None;
    let mut first_pt: Option<(f64, f64)> = None;
    let mut last_pt: Option<(f64, f64)> = None;

    for seg in &bez_segs {
        let cpts = seg.cpts();
        if cpts.len() < 2 {
            return None;
        }
        let mut pts = Vec::new();
        let mut u_box: Option<Ivl> = None;
        let mut v_box: Option<Ivl> = None;
        for (idx, c) in cpts.iter().enumerate() {
            let w_raw = if c.w == NOW { 1.0 } else { c.w };
            if !c.x.is_finite() || !c.y.is_finite() || !w_raw.is_finite() || w_raw <= 0.0 {
                return None;
            }
            let x_ivl = Ivl::checked(c.x - slack_xy, c.x + slack_xy);
            let y_ivl = Ivl::checked(c.y - slack_xy, c.y + slack_xy);
            let w_ivl = Ivl::checked(w_raw - slack_w, w_raw + slack_w);
            if !x_ivl.is_finite() || !y_ivl.is_finite() || !w_ivl.is_finite() || w_ivl.lo <= 0.0 {
                return None;
            }
            let u = x_ivl / w_ivl;
            let v = y_ivl / w_ivl;
            if !u.is_finite() || !v.is_finite() {
                return None;
            }
            u_box = Some(match u_box {
                Some(b) => b.hull(u),
                None => u,
            });
            v_box = Some(match v_box {
                Some(b) => b.hull(v),
                None => v,
            });
            if idx == 0 && first_pt.is_none() {
                first_pt = Some((c.x / w_raw, c.y / w_raw));
            }
            if idx + 1 == cpts.len() {
                last_pt = Some((c.x / w_raw, c.y / w_raw));
            }
            pts.push((x_ivl, y_ivl, w_ivl));
        }
        let (ub, vb) = (u_box?, v_box?);
        loop_u = Some(match loop_u {
            Some(b) => b.hull(ub),
            None => ub,
        });
        loop_v = Some(match loop_v {
            Some(b) => b.hull(vb),
            None => vb,
        });
        spans.push(UvBezierSpan {
            pts,
            u_box: ub,
            v_box: vb,
        });
    }

    let (lu, lv) = (loop_u?, loop_v?);
    let (p0, p1) = (first_pt?, last_pt?);
    let diag = det::hypot(lu.hi - lu.lo, lv.hi - lv.lo).max(1.0);
    let end_gap = det::hypot(p1.0 - p0.0, p1.1 - p0.1);
    if !end_gap.is_finite() || end_gap > 1e-10 * diag {
        // Refuse to invent topology across a non-negligible endpoint gap.
        return None;
    }
    let gap_tube = if end_gap > 0.0 {
        let pad = round_up(end_gap + slack_xy);
        let p_end = (
            Ivl::checked(p1.0 - slack_xy, p1.0 + slack_xy),
            Ivl::checked(p1.1 - slack_xy, p1.1 + slack_xy),
            Ivl::from(1.0),
        );
        let p_start = (
            Ivl::checked(p0.0 - slack_xy, p0.0 + slack_xy),
            Ivl::checked(p0.1 - slack_xy, p0.1 + slack_xy),
            Ivl::from(1.0),
        );
        let ub = p_end.0.hull(p_start.0);
        let vb = p_end.1.hull(p_start.1);
        spans.push(UvBezierSpan {
            pts: vec![p_end, p_start],
            u_box: ub,
            v_box: vb,
        });
        Some((
            Ivl::checked(ub.lo - pad, ub.hi + pad),
            Ivl::checked(vb.lo - pad, vb.hi + pad),
        ))
    } else {
        None
    };

    Some(ClosedUvLoop {
        spans,
        loop_u: lu,
        loop_v: lv,
        gap_tube,
    })
}

/// Outward-rounded 1D Bernstein de Casteljau split at parameter `t` in `(0, 1)`.
fn split_bernstein_1d(poly: &[Ivl], t: f64) -> Option<(Vec<Ivl>, Vec<Ivl>)> {
    let n = poly.len();
    if n < 2 {
        return None;
    }
    let t_ivl = Ivl::from(t);
    let omt = Ivl::from(1.0) - t_ivl;
    let mut work = poly.to_vec();
    let mut left = Vec::new();
    let mut right = vec![Ivl::from(0.0); n];
    left.push(*work.first()?);
    if let Some(slot) = right.last_mut() {
        *slot = *work.last()?;
    }
    for r in 1..n {
        for i in 0..(n - r) {
            let a = *work.get(i)?;
            let b = *work.get(i + 1)?;
            let val = omt * a + t_ivl * b;
            if !val.is_finite() {
                return None;
            }
            if let Some(slot) = work.get_mut(i) {
                *slot = val;
            }
        }
        left.push(*work.first()?);
        if let Some(slot) = right.get_mut(n - 1 - r) {
            *slot = *work.get(n - 1 - r)?;
        }
    }
    Some((left, right))
}

/// Certified 2D point-in-loop test for a closed loop of rational Bézier spans.
///
/// Rotates exact integer ray directions `(a, b)` through the **same** query point `(u0, v0)`
/// whenever a ray touches a span endpoint or fails to resolve monotonicity, returning
/// [`UvClass::StrictlyInside`], [`UvClass::StrictlyOutside`], or [`UvClass::Undecided`].
fn classify_uv_point(spans: &[UvBezierSpan], u0: f64, v0: f64) -> UvClass {
    if spans.is_empty() || !u0.is_finite() || !v0.is_finite() {
        return UvClass::Undecided;
    }
    let u0_ivl = Ivl::from(u0);
    let v0_ivl = Ivl::from(v0);

    'dir: for &(a, b) in &RAY_DIRS {
        let a_ivl = Ivl::from(a);
        let b_ivl = Ivl::from(b);
        let neg_b_ivl = Ivl::from(-b);
        let mut crossings = 0usize;

        for span in spans {
            let mut q = Vec::new();
            let mut p = Vec::new();
            for &(x, y, w) in &span.pts {
                let dx = x - u0_ivl * w;
                let dy = y - v0_ivl * w;
                let qk = neg_b_ivl * dx + a_ivl * dy;
                let pk = a_ivl * dx + b_ivl * dy;
                if !qk.is_finite() || !pk.is_finite() {
                    continue 'dir;
                }
                q.push(qk);
                p.push(pk);
            }
            let (Some(&q_first), Some(&q_last)) = (q.first(), q.last()) else {
                continue 'dir;
            };
            // Abort this ray direction if the ray touches or cannot separate from a span endpoint.
            if (q_first.lo <= 0.0 && q_first.hi >= 0.0) || (q_last.lo <= 0.0 && q_last.hi >= 0.0) {
                continue 'dir;
            }

            let mut stack: Vec<(Vec<Ivl>, Vec<Ivl>, usize)> = vec![(q, p, 0)];
            let mut processed = 0usize;

            while let Some((sq, sp, depth)) = stack.pop() {
                processed += 1;
                if processed > MAX_RAY_SUBSEGS {
                    continue 'dir;
                }
                // 1. Prune if Q has one strict sign over the whole sub-segment.
                if sq.iter().all(|c| c.lo > 0.0) || sq.iter().all(|c| c.hi < 0.0) {
                    continue;
                }
                // 2. Prune if P < 0 over the whole sub-segment (strictly behind the ray).
                if sp.iter().all(|c| c.hi < 0.0) {
                    continue;
                }

                let (Some(&q0), Some(&qd)) = (sq.first(), sq.last()) else {
                    continue 'dir;
                };
                if (q0.lo <= 0.0 && q0.hi >= 0.0) || (qd.lo <= 0.0 && qd.hi >= 0.0) {
                    continue 'dir;
                }

                // 3. Monotone simple-crossing certificate: derivative Q' has one strict sign.
                let deg = sq.len().saturating_sub(1);
                let mut dq_pos = true;
                let mut dq_neg = true;
                for i in 0..deg {
                    let (Some(&c0), Some(&c1)) = (sq.get(i), sq.get(i + 1)) else {
                        continue 'dir;
                    };
                    let d = c1 - c0;
                    dq_pos &= d.lo > 0.0;
                    dq_neg &= d.hi < 0.0;
                }
                if dq_pos || dq_neg {
                    let same_sign = (q0.lo > 0.0 && qd.lo > 0.0) || (q0.hi < 0.0 && qd.hi < 0.0);
                    if same_sign {
                        continue;
                    }
                    // Strictly one simple root on this sub-segment.
                    if sp.iter().all(|c| c.lo > 0.0) {
                        crossings += 1;
                        continue;
                    }
                    if sp.iter().all(|c| c.hi < 0.0) {
                        continue;
                    }
                }

                // 4. Subdivide at exact dyadic 0.5 (or 0.375 if 0.5 hits Q = 0).
                if depth >= MAX_RAY_DEPTH {
                    continue 'dir;
                }
                let mut split_choice = None;
                for t in [0.5_f64, 0.375_f64] {
                    if let (Some((ql, qr)), Some((pl, pr))) =
                        (split_bernstein_1d(&sq, t), split_bernstein_1d(&sp, t))
                    {
                        if let Some(&q_mid) = ql.last() {
                            if q_mid.lo > 0.0 || q_mid.hi < 0.0 {
                                split_choice = Some(((ql, pl), (qr, pr)));
                                break;
                            }
                        }
                    }
                }
                let Some(((ql, pl), (qr, pr))) = split_choice else {
                    continue 'dir;
                };
                stack.push((qr, pr, depth + 1));
                stack.push((ql, pl, depth + 1));
            }
        }

        return if crossings % 2 == 1 {
            UvClass::StrictlyInside
        } else {
            UvClass::StrictlyOutside
        };
    }

    UvClass::Undecided
}

/// Outward-rounded de Casteljau split of a 1D slice of homogeneous 3D points at `t` in `[0, 1]`.
fn split_homog_1d(pts: &[HomogPt], t: Ivl) -> Option<(Vec<HomogPt>, Vec<HomogPt>)> {
    let n = pts.len();
    if n < 2 || !t.is_finite() {
        return None;
    }
    let omt = Ivl::from(1.0) - t;
    let mut work = pts.to_vec();
    let mut left = Vec::new();
    let mut right = vec![
        (
            Ivl::from(0.0),
            Ivl::from(0.0),
            Ivl::from(0.0),
            Ivl::from(1.0)
        );
        n
    ];
    left.push(*work.first()?);
    if let Some(slot) = right.last_mut() {
        *slot = *work.last()?;
    }
    for r in 1..n {
        for i in 0..(n - r) {
            let a = *work.get(i)?;
            let b = *work.get(i + 1)?;
            let c = (
                omt * a.0 + t * b.0,
                omt * a.1 + t * b.1,
                omt * a.2 + t * b.2,
                omt * a.3 + t * b.3,
            );
            if !c.0.is_finite()
                || !c.1.is_finite()
                || !c.2.is_finite()
                || !c.3.is_finite()
                || c.3.lo <= 0.0
            {
                return None;
            }
            if let Some(slot) = work.get_mut(i) {
                *slot = c;
            }
        }
        left.push(*work.first()?);
        if let Some(slot) = right.get_mut(n - 1 - r) {
            *slot = *work.get(n - 1 - r)?;
        }
    }
    Some((left, right))
}

impl IvlBezierPatch {
    /// Split patch in `v` (columns) at local parameter `t` in `(0, 1)`.
    fn split_v(&self, t: Ivl, v_split: f64, next_depth: usize) -> Option<(Self, Self)> {
        let mut left_rows = Vec::new();
        let mut right_rows = Vec::new();
        for row in &self.rows {
            let (l, r) = split_homog_1d(row, t)?;
            left_rows.push(l);
            right_rows.push(r);
        }
        Some((
            Self {
                rows: left_rows,
                u_lo: self.u_lo,
                u_hi: self.u_hi,
                v_lo: self.v_lo,
                v_hi: v_split,
                depth: next_depth,
            },
            Self {
                rows: right_rows,
                u_lo: self.u_lo,
                u_hi: self.u_hi,
                v_lo: v_split,
                v_hi: self.v_hi,
                depth: next_depth,
            },
        ))
    }

    /// Split patch in `u` (rows) at local parameter `t` in `(0, 1)`.
    fn split_u(&self, t: Ivl, u_split: f64, next_depth: usize) -> Option<(Self, Self)> {
        let n_u = self.rows.len();
        let n_v = self.rows.first()?.len();
        let mut left_rows = vec![Vec::new(); n_u];
        let mut right_rows = vec![Vec::new(); n_u];
        let mut col = Vec::new();
        for j in 0..n_v {
            col.clear();
            for row in &self.rows {
                col.push(*row.get(j)?);
            }
            let (l, r) = split_homog_1d(&col, t)?;
            for i in 0..n_u {
                left_rows.get_mut(i)?.push(*l.get(i)?);
                right_rows.get_mut(i)?.push(*r.get(i)?);
            }
        }
        Some((
            Self {
                rows: left_rows,
                u_lo: self.u_lo,
                u_hi: u_split,
                v_lo: self.v_lo,
                v_hi: self.v_hi,
                depth: next_depth,
            },
            Self {
                rows: right_rows,
                u_lo: u_split,
                u_hi: self.u_hi,
                v_lo: self.v_lo,
                v_hi: self.v_hi,
                depth: next_depth,
            },
        ))
    }

    /// Exact outward-rounded de Casteljau clip of this patch to the intersection of its UV
    /// domain with `[target_u, target_v]`.
    fn clip_to_uv(&self, target_u: Ivl, target_v: Ivl) -> Option<Self> {
        let mut cur = self.clone();
        let a = cur.u_lo.max(target_u.lo);
        let b = cur.u_hi.min(target_u.hi);
        let c = cur.v_lo.max(target_v.lo);
        let d = cur.v_hi.min(target_v.hi);
        if !(a < b && c < d) {
            return None;
        }
        if a > cur.u_lo {
            let t =
                (Ivl::from(a) - Ivl::from(cur.u_lo)) / (Ivl::from(cur.u_hi) - Ivl::from(cur.u_lo));
            if !t.is_finite() || t.lo < 0.0 || t.hi > 1.0 {
                return None;
            }
            let (_, right) = cur.split_u(t, a, cur.depth)?;
            cur = right;
        }
        if b < cur.u_hi {
            let t =
                (Ivl::from(b) - Ivl::from(cur.u_lo)) / (Ivl::from(cur.u_hi) - Ivl::from(cur.u_lo));
            if !t.is_finite() || t.lo < 0.0 || t.hi > 1.0 {
                return None;
            }
            let (left, _) = cur.split_u(t, b, cur.depth)?;
            cur = left;
        }
        if c > cur.v_lo {
            let t =
                (Ivl::from(c) - Ivl::from(cur.v_lo)) / (Ivl::from(cur.v_hi) - Ivl::from(cur.v_lo));
            if !t.is_finite() || t.lo < 0.0 || t.hi > 1.0 {
                return None;
            }
            let (_, right) = cur.split_v(t, c, cur.depth)?;
            cur = right;
        }
        if d < cur.v_hi {
            let t =
                (Ivl::from(d) - Ivl::from(cur.v_lo)) / (Ivl::from(cur.v_hi) - Ivl::from(cur.v_lo));
            if !t.is_finite() || t.lo < 0.0 || t.hi > 1.0 {
                return None;
            }
            let (left, _) = cur.split_v(t, d, cur.depth)?;
            cur = left;
        }
        Some(cur)
    }

    /// Subdivide into 4 children at a representable interior midpoint in `u` and `v`,
    /// splitting each Bézier net with an outward-rounded interval enclosure of the exact
    /// normalized parameter corresponding to the recorded UV split coordinate.
    fn subdivide_4(&self) -> Option<[Self; 4]> {
        let u_mid = 0.5 * (self.u_lo + self.u_hi);
        let v_mid = 0.5 * (self.v_lo + self.v_hi);
        if !(u_mid > self.u_lo && u_mid < self.u_hi && v_mid > self.v_lo && v_mid < self.v_hi) {
            return None;
        }
        let tu = (Ivl::from(u_mid) - Ivl::from(self.u_lo))
            / (Ivl::from(self.u_hi) - Ivl::from(self.u_lo));
        let tv = (Ivl::from(v_mid) - Ivl::from(self.v_lo))
            / (Ivl::from(self.v_hi) - Ivl::from(self.v_lo));
        if !tu.is_finite()
            || !tv.is_finite()
            || tu.lo < 0.0
            || tu.hi > 1.0
            || tv.lo < 0.0
            || tv.hi > 1.0
        {
            return None;
        }
        let next = self.depth + 1;
        let (u0, u1) = self.split_u(tu, u_mid, next)?;
        let (c00, c01) = u0.split_v(tv, v_mid, next)?;
        let (c10, c11) = u1.split_v(tv, v_mid, next)?;
        Some([c00, c01, c10, c11])
    }

    /// Certified 3D Euclidean bounding box of all dehomogenized control points.
    fn bbox_3d(&self) -> Option<Ivl3> {
        let mut hull: Option<Ivl3> = None;
        for row in &self.rows {
            for &(x, y, z, w) in row {
                let p = Ivl3 {
                    x: x / w,
                    y: y / w,
                    z: z / w,
                };
                if !p.is_finite() {
                    return None;
                }
                hull = Some(match hull {
                    Some(h) => h.hull(p),
                    None => p,
                });
            }
        }
        hull
    }

    /// Evaluate the patch at `(u, v)` inside its UV domain using outward-rounded de Casteljau.
    fn eval_ivl(&self, u: f64, v: f64) -> Option<Ivl3> {
        let tu =
            (Ivl::from(u) - Ivl::from(self.u_lo)) / (Ivl::from(self.u_hi) - Ivl::from(self.u_lo));
        let tv =
            (Ivl::from(v) - Ivl::from(self.v_lo)) / (Ivl::from(self.v_hi) - Ivl::from(self.v_lo));
        if !tu.is_finite() || !tv.is_finite() {
            return None;
        }
        let mut col = Vec::new();
        for row in &self.rows {
            col.push(eval_homog_1d(row, tv)?);
        }
        let h = eval_homog_1d(&col, tu)?;
        let p = Ivl3 {
            x: h.0 / h.3,
            y: h.1 / h.3,
            z: h.2 / h.3,
        };
        p.is_finite().then_some(p)
    }
}

/// Evaluate a 1D homogeneous Bézier curve at `t` in `Ivl` via de Casteljau.
fn eval_homog_1d(pts: &[HomogPt], t: Ivl) -> Option<HomogPt> {
    let n = pts.len();
    if n == 0 || !t.is_finite() {
        return None;
    }
    let omt = Ivl::from(1.0) - t;
    let mut work = pts.to_vec();
    for r in 1..n {
        for i in 0..(n - r) {
            let a = *work.get(i)?;
            let b = *work.get(i + 1)?;
            let c = (
                omt * a.0 + t * b.0,
                omt * a.1 + t * b.1,
                omt * a.2 + t * b.2,
                omt * a.3 + t * b.3,
            );
            if !c.0.is_finite()
                || !c.1.is_finite()
                || !c.2.is_finite()
                || !c.3.is_finite()
                || c.3.lo <= 0.0
            {
                return None;
            }
            if let Some(slot) = work.get_mut(i) {
                *slot = c;
            }
        }
    }
    work.first().copied()
}

/// Division-free Bernstein plane residual verdict over one patch cell relative to `cap_sign`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellPlaneVerdict {
    /// Every point of the cell lies strictly on the opposite side of the plane from `cap_sign`
    /// (`cap_sign * F < 0`), proving it outside the true `cap_sign * F >= 0` cap component.
    OppositeSign {
        within_upper: bool,
        beyond_lower: bool,
    },
    /// Every point of the cell is proved strictly beyond `tau_lower` on the cap's own side.
    BeyondLowerSameSide,
    /// Every point of the cell is proved within `tau_upper` of the plane (and not `OppositeSign`).
    WithinUpper,
    /// Neither bound proved on this cell; must subdivide.
    Straddling,
}

/// Direct division-free Bernstein test on `F_ij = n · (X_ij - O * W_ij)` oriented by `cap_sign`:
/// - `OppositeSign`: `∀ i,j: (cap_sign * F_ij).hi < 0`
/// - `BeyondLowerSameSide`: `∀ i,j: (cap_sign * F_ij).lo > (tau_lower * |n| * W_ij).hi`
/// - `WithinUpper`: `∀ i,j: (tau_upper * |n| * W_ij ± F_ij).lo >= 0`
fn test_patch_against_plane(
    patch: &IvlBezierPatch,
    pln: PlaneData,
    cap_sign: i8,
    tau_upper: f64,
    tau_lower: f64,
) -> Option<CellPlaneVerdict> {
    let ox = Ivl::from(pln.origin.x);
    let oy = Ivl::from(pln.origin.y);
    let oz = Ivl::from(pln.origin.z);
    let tu_n = Ivl::from(tau_upper) * pln.normal_len;
    let tl_n = Ivl::from(tau_lower) * pln.normal_len;
    if !tu_n.is_finite() || !tl_n.is_finite() {
        return None;
    }

    let mut all_opposite = true;
    let mut all_within = tau_upper > 0.0;
    let mut all_beyond_same = true;
    let mut all_beyond_opp = true;

    for row in &patch.rows {
        for &(x, y, z, w) in row {
            let f = pln.normal.x * (x - ox * w)
                + pln.normal.y * (y - oy * w)
                + pln.normal.z * (z - oz * w);
            if !f.is_finite() {
                return None;
            }
            let signed_f = if cap_sign > 0 { f } else { ivl_neg(f) };
            all_opposite &= signed_f.hi < 0.0;
            if all_within {
                let b_up = tu_n * w;
                all_within &= b_up.is_finite() && (b_up + f).lo >= 0.0 && (b_up - f).lo >= 0.0;
            }
            if all_beyond_same || all_beyond_opp {
                let b_lo = tl_n * w;
                if b_lo.is_finite() {
                    all_beyond_same &= signed_f.lo > b_lo.hi;
                    all_beyond_opp &= (-signed_f.hi) > b_lo.hi;
                } else {
                    all_beyond_same = false;
                    all_beyond_opp = false;
                }
            }
        }
    }

    if all_opposite {
        Some(CellPlaneVerdict::OppositeSign {
            within_upper: all_within,
            beyond_lower: all_beyond_opp,
        })
    } else if all_beyond_same {
        Some(CellPlaneVerdict::BeyondLowerSameSide)
    } else if all_within {
        Some(CellPlaneVerdict::WithinUpper)
    } else {
        Some(CellPlaneVerdict::Straddling)
    }
}

/// Maximum Euclidean distance from `p` to any corner of the 3D box `b`, rounded upward.
fn max_dist_to_box_hi(b: Ivl3, p: Point3) -> f64 {
    let dx = (b.x - Ivl::from(p.x)).mag();
    let dy = (b.y - Ivl::from(p.y)).mag();
    let dz = (b.z - Ivl::from(p.z)).mag();
    (Ivl::from(dx) * Ivl::from(dx) + Ivl::from(dy) * Ivl::from(dy) + Ivl::from(dz) * Ivl::from(dz))
        .sqrt()
        .hi
}

/// A B-spline surface taken apart into its Bézier patches, with what the enclosure reads off
/// its whole net.
pub(crate) struct SplinePatches {
    grid: Vec<Vec<NurbSurface>>,
    /// Rounding slack of a patch's control points and weights.
    slack_xyz: f64,
    slack_w: f64,
    /// The knot extent in u and v.
    dom_u: Ivl,
    dom_v: Ivl,
    /// Whether the surface closes on itself in u and v.
    closed: [bool; 2],
}

impl SplinePatches {
    /// `None` where the surface has no patches the enclosure can use.
    fn new(k: &Kernel, srf: &NurbSurface) -> Result<Option<Self>> {
        let (p_deg, q_deg) = srf.degrees();
        if p_deg > MAX_SHORT_DEGREE || q_deg > MAX_SHORT_DEGREE {
            return Ok(None);
        }

        // Higham decomposition rounding slack matching `surface::implicit::off_surface_bound`.
        let mut max_xyz = 0.0_f64;
        let mut max_w = 0.0_f64;
        for row in srf.rows() {
            for c in row {
                let w = if c.w == NOW { 1.0 } else { c.w };
                if !c.x.is_finite()
                    || !c.y.is_finite()
                    || !c.z.is_finite()
                    || !w.is_finite()
                    || w <= 0.0
                {
                    return Ok(None);
                }
                max_xyz = max_xyz.max(c.x.abs()).max(c.y.abs()).max(c.z.abs());
                max_w = max_w.max(w.abs());
            }
        }
        let levels = 2usize
            .saturating_mul(p_deg)
            .saturating_add(p_deg.saturating_mul(p_deg.saturating_sub(1)) / 2)
            .saturating_add(2usize.saturating_mul(q_deg))
            .saturating_add(q_deg.saturating_mul(q_deg.saturating_sub(1)) / 2);
        let g = gamma(8usize.saturating_mul(levels).saturating_add(16));
        let slack_xyz = round_up(g * max_xyz);
        let slack_w = round_up(g * max_w);

        k.check_cancelled(OP)?;
        let bez_grid = match decompose_to_bez(srf) {
            Ok(grid) => grid,
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => return Ok(None),
        };

        // The full UV knot extent of the patches.
        let mut dom_u_lo = f64::INFINITY;
        let mut dom_u_hi = f64::NEG_INFINITY;
        let mut dom_v_lo = f64::INFINITY;
        let mut dom_v_hi = f64::NEG_INFINITY;
        for strip in &bez_grid {
            for patch in strip {
                let (Some(&u_lo), Some(&u_hi)) = (patch.u_knots().first(), patch.u_knots().last())
                else {
                    return Ok(None);
                };
                let (Some(&v_lo), Some(&v_hi)) = (patch.v_knots().first(), patch.v_knots().last())
                else {
                    return Ok(None);
                };
                dom_u_lo = dom_u_lo.min(u_lo);
                dom_u_hi = dom_u_hi.max(u_hi);
                dom_v_lo = dom_v_lo.min(v_lo);
                dom_v_hi = dom_v_hi.max(v_hi);
            }
        }
        if !(dom_u_lo.is_finite()
            && dom_u_hi.is_finite()
            && dom_v_lo.is_finite()
            && dom_v_hi.is_finite()
            && dom_u_lo < dom_u_hi
            && dom_v_lo < dom_v_hi)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            grid: bez_grid,
            slack_xyz,
            slack_w,
            dom_u: Ivl::checked(dom_u_lo, dom_u_hi),
            dom_v: Ivl::checked(dom_v_lo, dom_v_hi),
            closed: [srf.is_closed(Direction::U), srf.is_closed(Direction::V)],
        }))
    }
}

/// The patches of the one B-spline surface of a pair of faces, taken apart for the first curve
/// that needs them and kept for the pair's other curves. Use a new one for every pair.
#[derive(Default)]
pub(crate) enum PairPatches {
    #[default]
    NotRead,
    /// The surface has no patches the enclosure can use.
    Unusable,
    Read(SplinePatches),
}

impl PairPatches {
    fn of(&mut self, k: &Kernel, srf: &NurbSurface) -> Result<Option<&SplinePatches>> {
        if matches!(self, Self::NotRead) {
            *self = SplinePatches::new(k, srf)?.map_or(Self::Unusable, Self::Read);
        }
        Ok(match self {
            Self::Read(patches) => Some(patches),
            Self::NotRead | Self::Unusable => None,
        })
    }
}

/// Proved `#2412` enclosure for Plane vs. B-spline / `ProceduralBlend`.
///
/// On a closed skin a cap can lie across the seam. Its UV curve is then no closed loop, or the
/// search box is cut off at the seam and has no moat on that side, so nothing is proved either
/// way: [`CapVerdict::Unsupported`], and the caller's sampled check decides.
#[allow(clippy::too_many_arguments)]
fn enclose_plane_bspline(
    k: &Kernel,
    breps: &mut CapBreps<'_>,
    faces: [FaceId; 2], // [f_pln, f_bsp]
    sides: [usize; 2],  // [side_pln, side_bsp]
    pln: PlaneData,
    bsp_data: BSplineData<'_>,
    uv_bsp: Option<&Curve>,
    patches: &mut PairPatches,
    tol: f64,
) -> Result<CapVerdict> {
    let mut cut_at_seam = false;
    let verdict = enclose_plane_bspline_in_box(
        k,
        breps,
        faces,
        sides,
        pln,
        bsp_data,
        uv_bsp,
        patches,
        tol,
        &mut cut_at_seam,
    )?;
    let undecided = matches!(
        verdict,
        CapVerdict::Undecided | CapVerdict::TrimUndecided(_)
    );
    Ok(if cut_at_seam && undecided {
        CapVerdict::Unsupported
    } else {
        verdict
    })
}

/// [`enclose_plane_bspline`] on the search box about the UV loop. Sets `cut_at_seam` where the
/// surface is closed in a direction in which the box ends at the surface's domain.
#[allow(clippy::too_many_arguments)]
fn enclose_plane_bspline_in_box(
    k: &Kernel,
    breps: &mut CapBreps<'_>,
    faces: [FaceId; 2], // [f_pln, f_bsp]
    sides: [usize; 2],  // [side_pln, side_bsp]
    pln: PlaneData,
    bsp_data: BSplineData<'_>,
    uv_bsp: Option<&Curve>,
    patches: &mut PairPatches,
    tol: f64,
    cut_at_seam: &mut bool,
) -> Result<CapVerdict> {
    if bsp_data.uncertified {
        // A blend built with "Certify geometry" off has only a sampled bound: nothing to prove
        // a cap with.
        return Ok(CapVerdict::Unsupported);
    }
    let Some(uv_curve) = uv_bsp else {
        return Ok(CapVerdict::Undecided);
    };
    let Some((tau_upper, tau_lower)) = effective_tols(tol, pln.eps, bsp_data.eps) else {
        return Ok(CapVerdict::Undecided);
    };
    let Some(uv_nurb) = extract_nurb_curve(k, uv_curve)? else {
        return Ok(CapVerdict::Undecided);
    };
    let Some(ClosedUvLoop {
        spans: uv_spans,
        loop_u,
        loop_v,
        gap_tube,
    }) = build_closed_uv_loop(&uv_nurb)
    else {
        // No region to enclose: the curve is open, or it runs across the seam of a closed skin
        // (whole, or as one of the pieces the seam cuts it into).
        return Ok(CapVerdict::Unsupported);
    };

    let Some(srf_nurb) = bsp_data.bsp.gw_nurb() else {
        return Ok(CapVerdict::Undecided);
    };
    let Some(SplinePatches {
        grid: bez_grid,
        slack_xyz,
        slack_w,
        dom_u,
        dom_v,
        closed,
    }) = patches.of(k, srf_nurb)?
    else {
        return Ok(CapVerdict::Undecided);
    };
    let (slack_xyz, slack_w) = (*slack_xyz, *slack_w);

    // Expand `loop_u x loop_v` into a surrounding search box `search_u x search_v`. Never clip
    // tightly to the fitted pcurve's box before proving an outer opposite-sign barrier
    // (`cap_sign * F < 0` on all of `∂B`), so an inward-bowed fitted rim cannot hide a tall
    // outer lobe (Doot Round 6 `bd482c7d`).
    let pad_u = 0.5 * (loop_u.hi - loop_u.lo);
    let pad_v = 0.5 * (loop_v.hi - loop_v.lo);
    let search_u = Ivl::checked(
        (loop_u.lo - pad_u).max(dom_u.lo),
        (loop_u.hi + pad_u).min(dom_u.hi),
    );
    let search_v = Ivl::checked(
        (loop_v.lo - pad_v).max(dom_v.lo),
        (loop_v.hi + pad_v).min(dom_v.hi),
    );
    if !(search_u.is_finite()
        && search_v.is_finite()
        && search_u.lo < search_u.hi
        && search_v.lo < search_v.hi)
    {
        return Ok(CapVerdict::Undecided);
    }

    *cut_at_seam = ((loop_u.lo - pad_u <= dom_u.lo || loop_u.hi + pad_u >= dom_u.hi) && closed[0])
        || ((loop_v.lo - pad_v <= dom_v.lo || loop_v.hi + pad_v >= dom_v.hi) && closed[1]);

    // Build initial clipped Bézier patches tiling `search_u x search_v`.
    let mut queue: VecDeque<IvlBezierPatch> = VecDeque::new();
    let mut clipped_patches: Vec<IvlBezierPatch> = Vec::new();
    for strip in bez_grid {
        k.check_cancelled(OP)?;
        for patch in strip {
            let (Some(&u_lo), Some(&u_hi)) = (patch.u_knots().first(), patch.u_knots().last())
            else {
                return Ok(CapVerdict::Undecided);
            };
            let (Some(&v_lo), Some(&v_hi)) = (patch.v_knots().first(), patch.v_knots().last())
            else {
                return Ok(CapVerdict::Undecided);
            };
            if u_hi <= search_u.lo
                || u_lo >= search_u.hi
                || v_hi <= search_v.lo
                || v_lo >= search_v.hi
            {
                continue;
            }
            let mut rows = Vec::new();
            for row in patch.rows() {
                let mut ivl_row = Vec::new();
                for c in row {
                    let w_raw = if c.w == NOW { 1.0 } else { c.w };
                    let x = Ivl::checked(c.x - slack_xyz, c.x + slack_xyz);
                    let y = Ivl::checked(c.y - slack_xyz, c.y + slack_xyz);
                    let z = Ivl::checked(c.z - slack_xyz, c.z + slack_xyz);
                    let w = Ivl::checked(w_raw - slack_w, w_raw + slack_w);
                    if !x.is_finite()
                        || !y.is_finite()
                        || !z.is_finite()
                        || !w.is_finite()
                        || w.lo <= 0.0
                    {
                        return Ok(CapVerdict::Undecided);
                    }
                    ivl_row.push((x, y, z, w));
                }
                rows.push(ivl_row);
            }
            let raw = IvlBezierPatch {
                rows,
                u_lo,
                u_hi,
                v_lo,
                v_hi,
                depth: 0,
            };
            let Some(clipped) = raw.clip_to_uv(search_u, search_v) else {
                return Ok(CapVerdict::Undecided);
            };
            clipped_patches.push(clipped.clone());
            queue.push_back(clipped);
            if queue.len() > MAX_QUADTREE_CELLS {
                return Ok(CapVerdict::Undecided);
            }
        }
    }
    if queue.is_empty() {
        return Ok(CapVerdict::Undecided);
    }

    // Find a certified strictly-interior seed `(u_c, v_c)` inside the fitted loop and determine
    // the cap's strict signed side `cap_sign` (rejecting immediately as `KeepCrossing` if the
    // seed itself is certified strictly beyond `tau_lower`).
    let mut seed: Option<(f64, f64, Ivl3, Ivl, i8)> = None;
    'seed_grid: for n in [2usize, 4, 8] {
        for iu in 1..n {
            let u = loop_u.lo + (loop_u.hi - loop_u.lo) * (iu as f64) / (n as f64);
            for iv in 1..n {
                let v = loop_v.lo + (loop_v.hi - loop_v.lo) * (iv as f64) / (n as f64);
                if classify_uv_point(&uv_spans, u, v) != UvClass::StrictlyInside {
                    continue;
                }
                let Some(p_ivl) = clipped_patches
                    .iter()
                    .find(|p| u >= p.u_lo && u <= p.u_hi && v >= p.v_lo && v <= p.v_hi)
                    .and_then(|p| p.eval_ivl(u, v))
                else {
                    return Ok(CapVerdict::Undecided);
                };
                let d_signed = p_ivl.sub(Ivl3::point(pln.origin)).dot(pln.unit_normal);
                if !d_signed.is_finite() {
                    return Ok(CapVerdict::Undecided);
                }
                if d_signed.lo > tau_lower || d_signed.hi < -tau_lower {
                    return Ok(CapVerdict::KeepCrossing);
                }
                if d_signed.lo > 0.0 {
                    seed = Some((u, v, p_ivl, d_signed, 1));
                    break 'seed_grid;
                }
                if d_signed.hi < 0.0 {
                    seed = Some((u, v, p_ivl, d_signed, -1));
                    break 'seed_grid;
                }
            }
        }
    }
    let Some((u_c, v_c, p_bsp_ivl, d_signed, cap_sign)) = seed else {
        return Ok(CapVerdict::Undecided);
    };

    // BFS quadtree over `search_u x search_v`:
    // - Only cells proved `OppositeSign` (`cap_sign * F < 0`) may be pruned outside `uv_bsp`,
    //   and EVERY cell touching the outer perimeter `∂B` must resolve as `OppositeSign`,
    //   proving the entire true `cap_sign * F >= 0` component is trapped inside `int(B)`.
    // - Every non-pruned cell must resolve as `WithinUpper` (`|F| <= tau_upper`) and enters
    //   `cap_3d_box` for 3D trim-boundary clearance.
    let mut cells_processed = 0usize;
    let mut cap_3d_box: Option<Ivl3> = None;

    while let Some(cell) = queue.pop_front() {
        k.check_cancelled(OP)?;
        cells_processed += 1;
        if cells_processed > MAX_QUADTREE_CELLS {
            return Ok(CapVerdict::Undecided);
        }

        let touches_outer = cell.u_lo <= search_u.lo
            || cell.u_hi >= search_u.hi
            || cell.v_lo <= search_v.lo
            || cell.v_hi >= search_v.hi;
        let u_mid = 0.5 * (cell.u_lo + cell.u_hi);
        let v_mid = 0.5 * (cell.v_lo + cell.v_hi);
        let touches_fit_boundary = uv_spans.iter().any(|sp| {
            sp.u_box.hi >= cell.u_lo
                && sp.u_box.lo <= cell.u_hi
                && sp.v_box.hi >= cell.v_lo
                && sp.v_box.lo <= cell.v_hi
        }) || gap_tube.is_some_and(|(gu, gv)| {
            gu.hi >= cell.u_lo && gu.lo <= cell.u_hi && gv.hi >= cell.v_lo && gv.lo <= cell.v_hi
        });

        let Some(verdict) = test_patch_against_plane(&cell, pln, cap_sign, tau_upper, tau_lower)
        else {
            return Ok(CapVerdict::Undecided);
        };
        match verdict {
            CellPlaneVerdict::OppositeSign {
                within_upper,
                beyond_lower,
            } => {
                // Guard against a sign-flipping peak strictly inside the fitted loop while
                // allowing all exterior/moat `OppositeSign` cells to prune immediately.
                if !touches_fit_boundary
                    && !touches_outer
                    && classify_uv_point(&uv_spans, u_mid, v_mid) == UvClass::StrictlyInside
                {
                    if beyond_lower {
                        return Ok(CapVerdict::KeepCrossing);
                    }
                    if within_upper {
                        let Some(b3) = cell.bbox_3d() else {
                            return Ok(CapVerdict::Undecided);
                        };
                        cap_3d_box = Some(match cap_3d_box {
                            Some(prev) => prev.hull(b3),
                            None => b3,
                        });
                        continue;
                    }
                    if cell.depth >= MAX_QUADTREE_DEPTH {
                        return Ok(CapVerdict::Undecided);
                    }
                    let Some(children) = cell.subdivide_4() else {
                        return Ok(CapVerdict::Undecided);
                    };
                    for child in children {
                        queue.push_back(child);
                    }
                }
            }
            CellPlaneVerdict::BeyondLowerSameSide => {
                let cls = classify_uv_point(&uv_spans, u_mid, v_mid);
                if cls == UvClass::StrictlyInside {
                    // Certified strictly-interior point exceeds `tol + eps` -> proved crossing.
                    return Ok(CapVerdict::KeepCrossing);
                }
                if !touches_fit_boundary && cls == UvClass::StrictlyOutside {
                    // Tall same-sign lobe outside the fitted rim (either an inward-bowed rim
                    // hiding an outer lobe or a second disconnected same-sign lobe): never
                    // Collapse, and never emit KeepCrossing from an unverified outer lobe.
                    return Ok(CapVerdict::Undecided);
                }
                if cell.depth >= MAX_QUADTREE_DEPTH {
                    return Ok(CapVerdict::Undecided);
                }
                let Some(children) = cell.subdivide_4() else {
                    return Ok(CapVerdict::Undecided);
                };
                for child in children {
                    queue.push_back(child);
                }
            }
            CellPlaneVerdict::WithinUpper => {
                if touches_outer {
                    // Outer moat barrier not yet certified strictly opposite-sign on `∂B`:
                    // subdivide to separate the cap from an `OppositeSign` outer collar.
                    if cell.depth >= MAX_QUADTREE_DEPTH {
                        return Ok(CapVerdict::Undecided);
                    }
                    let Some(children) = cell.subdivide_4() else {
                        return Ok(CapVerdict::Undecided);
                    };
                    for child in children {
                        queue.push_back(child);
                    }
                    continue;
                }
                let Some(b3) = cell.bbox_3d() else {
                    return Ok(CapVerdict::Undecided);
                };
                cap_3d_box = Some(match cap_3d_box {
                    Some(prev) => prev.hull(b3),
                    None => b3,
                });
            }
            CellPlaneVerdict::Straddling => {
                if cell.depth >= MAX_QUADTREE_DEPTH {
                    return Ok(CapVerdict::Undecided);
                }
                let Some(children) = cell.subdivide_4() else {
                    return Ok(CapVerdict::Undecided);
                };
                for child in children {
                    queue.push_back(child);
                }
            }
        }
    }

    // Every cell in the certified true `cap_sign * F >= 0` component is enclosed in `cap_box`
    // and proved within `tau_upper`, surrounded by an `OppositeSign` outer moat on `∂B`.
    let Some(cap_box) = cap_3d_box else {
        return Ok(CapVerdict::Undecided);
    };
    let p_pln_ivl = p_bsp_ivl.sub(pln.unit_normal.scale(d_signed));
    let p_mid_ivl = p_bsp_ivl.add(p_pln_ivl).scale(Ivl::from(0.5));
    if !p_pln_ivl.is_finite() || !p_mid_ivl.is_finite() {
        return Ok(CapVerdict::Undecided);
    }

    let p_bsp = p_bsp_ivl.mid_point();
    let p_pln = p_pln_ivl.mid_point();
    let p_mid = p_mid_ivl.mid_point();

    // Certify `p_mid` is within `min(tol, face_tol)` of both surfaces so downstream
    // `point_3d_classify` at `face_tol` can never discard the collapsed touch point.
    let tol_pln = tol.min(face2::tolerance(breps.brep_mut(sides[0]), faces[0])?);
    let tol_bsp = tol.min(face2::tolerance(breps.brep_mut(sides[1]), faces[1])?);
    let dist_mid_bsp = round_up(Ivl3::point(p_mid).sub(p_bsp_ivl).length().hi + bsp_data.eps);
    if !(pln.point_distance_hi(p_mid) <= tol_pln && dist_mid_bsp <= tol_bsp) {
        return Ok(CapVerdict::Undecided);
    }

    // 3D trim-boundary clearance on both faces using the certified cap 3D bounding box.
    let r_pln = max_dist_to_box_hi(cap_box, p_pln);
    let r_bsp = max_dist_to_box_hi(cap_box, p_bsp);
    let pln_v = cap_footprint_inside_trimmed_face(
        k,
        breps.brep_mut(sides[0]),
        faces[0],
        p_pln,
        r_pln,
        pln.eps,
        false,
    )?;
    let bsp_v = cap_footprint_inside_trimmed_face(
        k,
        breps.brep_mut(sides[1]),
        faces[1],
        p_bsp,
        r_bsp,
        bsp_data.eps,
        true,
    )?;
    let verdict = trimmed_cap_verdict([pln_v, bsp_v], p_mid);
    if verdict == CapVerdict::KeepCrossing {
        return Ok(verdict);
    }

    // Sanity check that evaluating the exact surface at `(u_c, v_c)` stays finite.
    if let Err(err) = bsp_data.bsp.evaluate_point(Point2::new(u_c, v_c)) {
        if err.is_unported_or_cancelled() {
            return Err(err);
        }
        return Ok(CapVerdict::Undecided);
    }

    Ok(verdict)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::surface::plane::Plane;
    use crate::surface::sphere::Sphere;

    fn xy_plane(z: f64) -> PlaneData {
        let frame = Axis2Placement::new(
            Vec3::new(0.0, 0.0, z),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let plane = Surface::from(Plane::create_canonical(&frame).unwrap());
        PlaneData::from_surface(&plane).unwrap()
    }

    fn sphere_at(z: f64, radius: f64) -> SphereData {
        let k = Kernel::default();
        let frame = Axis2Placement::new(
            Vec3::new(0.0, 0.0, z),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let sphere = Surface::from(Sphere::create_canonical(&k, &frame, radius).unwrap());
        SphereData::from_surface(&sphere).unwrap()
    }

    #[test]
    fn ray_caster_certifies_rational_unit_circle_including_axis_aligned_vertices() {
        let frame = Axis2Placement::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let bsp = BSplineCurve::create_circle_segment(
            2,
            &frame,
            1.0,
            0.0,
            360.0,
            NurbCircleParam::Quadratic,
        )
        .unwrap();
        let nurb = bsp.nurb_ref().unwrap();
        let ClosedUvLoop {
            spans,
            loop_u: lu,
            loop_v: lv,
            ..
        } = build_closed_uv_loop(nurb).unwrap();
        assert!(lu.lo <= -1.0 && lu.hi >= 1.0);
        assert!(lv.lo <= -1.0 && lv.hi >= 1.0);

        // Origin hits span vertices on both (1, 0) and (0, 1) rays, so ray-caster must rotate
        // cleanly to (3, 4) and still certify StrictlyInside.
        assert_eq!(classify_uv_point(&spans, 0.0, 0.0), UvClass::StrictlyInside);
        assert_eq!(classify_uv_point(&spans, 0.5, 0.5), UvClass::StrictlyInside);
        assert_eq!(
            classify_uv_point(&spans, -0.7, 0.2),
            UvClass::StrictlyInside
        );
        assert_eq!(
            classify_uv_point(&spans, 1.05, 0.0),
            UvClass::StrictlyOutside
        );
        assert_eq!(
            classify_uv_point(&spans, 0.8, 0.8),
            UvClass::StrictlyOutside
        );
        assert_eq!(
            classify_uv_point(&spans, -2.0, -2.0),
            UvClass::StrictlyOutside
        );
    }

    #[test]
    fn ray_caster_certifies_concave_polygon_loop() {
        // C-shaped non-convex loop: (0,0)-(4,0)-(4,1)-(1,1)-(1,3)-(4,3)-(4,4)-(0,4)-(0,0).
        let verts = [
            (0.0, 0.0),
            (4.0, 0.0),
            (4.0, 1.0),
            (1.0, 1.0),
            (1.0, 3.0),
            (4.0, 3.0),
            (4.0, 4.0),
            (0.0, 4.0),
        ];
        let mut spans = Vec::new();
        for i in 0..verts.len() {
            let a = verts[i];
            let b = verts[(i + 1) % verts.len()];
            let pa = (Ivl::from(a.0), Ivl::from(a.1), Ivl::from(1.0));
            let pb = (Ivl::from(b.0), Ivl::from(b.1), Ivl::from(1.0));
            spans.push(UvBezierSpan {
                pts: vec![pa, pb],
                u_box: pa.0.hull(pb.0),
                v_box: pa.1.hull(pb.1),
            });
        }
        // Inside the vertical bar of the C (including y = 1.0 and y = 3.0 which align with
        // vertices horizontally, forcing ray rotation).
        assert_eq!(classify_uv_point(&spans, 0.5, 1.0), UvClass::StrictlyInside);
        assert_eq!(classify_uv_point(&spans, 0.5, 2.0), UvClass::StrictlyInside);
        assert_eq!(classify_uv_point(&spans, 3.0, 0.5), UvClass::StrictlyInside);
        // Inside the concave notch (must be StrictlyOutside).
        assert_eq!(
            classify_uv_point(&spans, 2.5, 2.0),
            UvClass::StrictlyOutside
        );
        assert_eq!(
            classify_uv_point(&spans, 3.5, 2.5),
            UvClass::StrictlyOutside
        );
    }

    #[test]
    fn plane_sphere_geometry_straddles_tolerance_and_rejects_equator() {
        let tol = 5e-6;
        let (tu, tl) = effective_tols(tol, 0.0, 0.0).unwrap();
        let sph = sphere_at(0.0, 10.0);

        let AnalyticCapOutcome::WithinTol {
            p0: p_pln,
            p1: p_sph,
            p_mid,
            r0: r_pln,
            r1: r_sph,
        } = plane_sphere_geometry(xy_plane(10.0 - 0.5 * tol), sph, tol, tol, tu, tl)
        else {
            panic!("expected WithinTol below tol");
        };
        assert!((p_pln.z - (10.0 - 0.5 * tol)).abs() < 1e-12);
        assert!((p_sph.z - 10.0).abs() < 1e-12);
        assert!((p_mid.z - (10.0 - 0.25 * tol)).abs() < 1e-12);
        assert!(r_pln > 0.007 && r_sph > 0.007);

        assert_eq!(
            plane_sphere_geometry(xy_plane(10.0 - 2.0 * tol), sph, tol, tol, tu, tl),
            AnalyticCapOutcome::ProvedCrossing
        );
        // Equatorial cut through sphere center must be proved crossing.
        assert_eq!(
            plane_sphere_geometry(xy_plane(0.0), sph, tol, tol, tu, tl),
            AnalyticCapOutcome::ProvedCrossing
        );
    }

    #[test]
    fn sphere_sphere_geometry_handles_external_internal_and_rejects_near_concentric() {
        let tol = 5e-6;
        let (tu, tl) = effective_tols(tol, 0.0, 0.0).unwrap();
        let s0 = sphere_at(0.0, 10.0);

        // External below/above tol.
        assert!(matches!(
            sphere_sphere_geometry(s0, sphere_at(16.0 - 0.5 * tol, 6.0), tol, tol, tu, tl),
            AnalyticCapOutcome::WithinTol { .. }
        ));
        assert_eq!(
            sphere_sphere_geometry(s0, sphere_at(16.0 - 2.0 * tol, 6.0), tol, tol, tu, tl),
            AnalyticCapOutcome::ProvedCrossing
        );

        // Internal below/above tol.
        let AnalyticCapOutcome::WithinTol { p_mid, .. } =
            sphere_sphere_geometry(s0, sphere_at(4.0 + 0.5 * tol, 6.0), tol, tol, tu, tl)
        else {
            panic!("expected WithinTol for internal shallow cap");
        };
        assert!((p_mid.z - (10.0 + 0.25 * tol)).abs() < 1e-12);
        assert_eq!(
            sphere_sphere_geometry(s0, sphere_at(4.0 + 2.0 * tol, 6.0), tol, tol, tu, tl),
            AnalyticCapOutcome::ProvedCrossing
        );

        // Near-concentric equal-radius spheres shifted by 0.5 * tol intersect along a great
        // circle of radius ~10 and must be proved crossing.
        assert_eq!(
            sphere_sphere_geometry(s0, sphere_at(0.5 * tol, 10.0), tol, tol, tu, tl),
            AnalyticCapOutcome::ProvedCrossing
        );
    }

    #[test]
    fn plane_bspline_enclosure_collapses_below_tol_and_keeps_above_tol() {
        use crate::nurbs::b_spline_curve::p1::KnotType;
        use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::topology_traverser::Marks;

        let mut k = Kernel::default();
        let tol = k.tolerances.approx_tol_3d;
        let half = 0.5_f64;
        let r_curv = 10.0_f64;
        let bx = [half * half, -half * half, half * half];
        let scale = 1.0 / (2.0 * r_curv);

        let make_paraboloid = |h: f64| -> Surface {
            let mut ctrl = Vec::with_capacity(9);
            for (i, &xi) in bx.iter().enumerate() {
                let x = -half + half * (i as f64);
                for (j, &yj) in bx.iter().enumerate() {
                    let y = -half + half * (j as f64);
                    ctrl.push(Point3::new(x, y, (xi + yj) * scale - h));
                }
            }
            let knots = [0.0, 1.0];
            let mults = [3, 3];
            Surface::from(
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: 2,
                    v_degree: 2,
                    control_points: &ctrl,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &mults,
                    v_multiplicities: &mults,
                    u_knots: &knots,
                    v_knots: &knots,
                    knot_type: KnotType::Unspecified,
                    weights: None,
                    uv_domain: None,
                })
                .unwrap(),
            )
        };

        for (h, expect_collapse) in [(0.5 * tol, true), (2.0 * tol, false)] {
            let surf = make_paraboloid(h);
            let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
            let mut sheet = new_brep(
                &mut k,
                crate::geom::tol::USE_DEFAULT,
                crate::geom::tol::USE_DEFAULT,
            )
            .unwrap();
            sheet.set_editing_enabled(true);
            {
                let mut state = ArenaNotifyState::new(&sheet);
                let mut env = state.env(None);
                let mut marks = Marks::default();
                let this_face =
                    |fid: FaceId| loopuse::notify_ref(crate::error::EntityRef::Face(fid));
                let mut fenv = FaceBuildEnv {
                    env: &mut env,
                    marks: &mut marks,
                    this_face: &this_face,
                };
                create_face_from_surface(
                    &mut k,
                    &mut sheet,
                    Some(surf.clone_for_evaluation().unwrap()),
                    &dom,
                    &mut fenv,
                )
                .unwrap();
            }
            sheet.set_editing_enabled(false);
            let mut plate =
                create_box(&mut k, Point3::new(-1.0, -1.0, -1.0), 2.0, 2.0, 1.0).unwrap();
            let sf = *sheet.face_list().first().unwrap();
            let pf = plate
                .face_list()
                .iter()
                .copied()
                .find(|&fid| {
                    let s = plate.face(fid).unwrap().surface.as_ref().unwrap();
                    matches!(AnalyticSupport::of(s), Some(AnalyticSupport::Plane { placement, .. })
                        if placement.origin().z.abs() < 1e-9 && placement.z_axis().z.abs() > 0.99)
                })
                .unwrap();

            // Exact closed rational UV circle in [0, 1]^2 matching x^2 + y^2 = 2 * r_curv * h.
            let r_world = (2.0 * r_curv * h).sqrt();
            let r_uv = r_world / (2.0 * half);
            let uv_frame = Axis2Placement::new(
                Vec3::new(0.5, 0.5, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            );
            let uv_crv = Curve::from(
                BSplineCurve::create_circle_segment(
                    2,
                    &uv_frame,
                    r_uv,
                    0.0,
                    360.0,
                    NurbCircleParam::Quadratic,
                )
                .unwrap(),
            );

            let p_surf = plate
                .face(pf)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .clone_for_evaluation()
                .unwrap();
            let mut breps = CapBreps::Two(&mut plate, &mut sheet);
            let verdict = enclose_cap(
                &k,
                &mut breps,
                [pf, sf],
                [&p_surf, &surf],
                [None, Some(&uv_crv)],
                &mut PairPatches::default(),
                tol,
            )
            .unwrap();
            if expect_collapse {
                match verdict {
                    CapVerdict::Collapse(pt) => {
                        assert!(pt.z.abs() <= tol && det::hypot(pt.x, pt.y) <= r_world + tol);
                    }
                    other => panic!("expected Collapse for h={h}, got {other:?}"),
                }
            } else {
                assert_eq!(
                    verdict,
                    CapVerdict::KeepCrossing,
                    "expected KeepCrossing for h={h}"
                );
            }

            // Missing UV curve on a supported Plane/B-spline pair must decline cleanly
            // (`Undecided`, keeping the crossing) rather than routing to the sampled fallback.
            let missing_uv = enclose_cap(
                &k,
                &mut breps,
                [pf, sf],
                [&p_surf, &surf],
                [None, None],
                &mut PairPatches::default(),
                tol,
            )
            .unwrap();
            assert_eq!(
                missing_uv,
                CapVerdict::Undecided,
                "missing UV curve must return Undecided, never Unsupported"
            );
        }
    }

    /// A ball of radius 1 that reaches a fifth of the tolerance past the top of a box, over the
    /// middle of an edge of it (tangency-labs/solidcraft#41500): the cap, `sqrt(0.4 tol)` wide,
    /// is within the tolerance, and the edge cuts it. Over the middle of the top it is a touch.
    #[test]
    fn a_shallow_cap_an_edge_cuts_is_told_from_one_past_the_tolerance() {
        use crate::primitive::api_primitives::{create_box, create_sphere};
        use crate::topology::brep::p1::faces;

        let mut k = Kernel::default();
        let tol = k.tolerances.approx_tol_3d;
        for (x, height, cut) in [(0.0, 0.2, true), (2.0, 0.2, false), (0.0, 3.0, false)] {
            let mut plate = create_box(&mut k, Vec3::new(0.0, -2.0, -1.0), 4.0, 4.0, 1.0).unwrap();
            let centre = Vec3::new(x, 0.0, 1.0 - height * tol);
            let mut ball = create_sphere(&mut k, centre, 1.0).unwrap();
            let surface = |b: &Brep, f: FaceId| {
                let s = b.face(f).unwrap().surface.as_ref().unwrap();
                s.clone_for_evaluation().unwrap()
            };
            let top = faces(&plate, None)
                .unwrap()
                .into_iter()
                .find(|&f| {
                    matches!(AnalyticSupport::of(&surface(&plate, f)), Some(AnalyticSupport::Plane { placement, .. })
                        if placement.origin().z.abs() < 1e-9 && placement.z_axis().z.abs() > 0.99)
                })
                .unwrap();
            let round = faces(&ball, None).unwrap()[0];
            let surfaces = [surface(&plate, top), surface(&ball, round)];
            let verdict = enclose_cap(
                &k,
                &mut CapBreps::Two(&mut plate, &mut ball),
                [top, round],
                [&surfaces[0], &surfaces[1]],
                [None, None],
                &mut PairPatches::default(),
                tol,
            )
            .unwrap();
            match verdict {
                CapVerdict::CutByTrim(at) if cut => assert!(at.distance(Vec3::ZERO) <= tol),
                CapVerdict::Collapse(at) if !cut && height < 1.0 => {
                    assert!(at.distance(Vec3::new(x, 0.0, 0.0)) <= tol);
                }
                CapVerdict::KeepCrossing if height > 1.0 => {}
                other => panic!("x {x}, height {height}: {other:?}"),
            }
        }
    }

    /// The same shallow cap, 0.2 of the tolerance high, over a ring whose hole is smaller than the
    /// cap's rim: the rim, `sqrt(0.4 tol)` in radius, is on the ring all round, and its middle is
    /// in the hole. As a touch at the middle the whole crossing would be lost, so it is one with
    /// every reading. With the hole beside the middle but inside the rim it is a cap a trim cuts.
    #[test]
    fn a_shallow_cap_round_a_hole_is_a_crossing() {
        use crate::primitive::api_curves::create_circle;
        use crate::primitive::api_primitives::create_sphere;
        use crate::primitive::api_trim_ops::create_planar_faces;
        use crate::topology::brep::p1::faces;

        let mut k = Kernel::default();
        let tol = k.tolerances.approx_tol_3d;
        let rim = (0.4 * tol).sqrt();
        for (at, hole) in [(0.0, 0.7 * rim), (0.6 * rim, 0.3 * rim)] {
            let circles = [
                Curve::from(create_circle(Vec3::ZERO, 1.0).unwrap()),
                Curve::from(create_circle(Vec3::new(at, 0.0, 0.0), hole).unwrap()),
            ];
            let mut ring = create_planar_faces(&mut k, &circles).unwrap();
            let mut ball =
                create_sphere(&mut k, Vec3::new(0.0, 0.0, 1.0 - 0.2 * tol), 1.0).unwrap();
            let (flat, round) = (faces(&ring, None).unwrap(), faces(&ball, None).unwrap());
            assert_eq!((flat.len(), round.len()), (1, 1));
            let surface = |b: &Brep, f: FaceId| {
                let s = b.face(f).unwrap().surface.as_ref().unwrap();
                s.clone_for_evaluation().unwrap()
            };
            let surfaces = [surface(&ring, flat[0]), surface(&ball, round[0])];
            let verdict = enclose_cap(
                &k,
                &mut CapBreps::Two(&mut ring, &mut ball),
                [flat[0], round[0]],
                [&surfaces[0], &surfaces[1]],
                [None, None],
                &mut PairPatches::default(),
                tol,
            )
            .unwrap();
            if at == 0.0 {
                assert_eq!(verdict, CapVerdict::KeepCrossing);
            } else {
                assert!(
                    matches!(verdict, CapVerdict::CutByTrim(p) if p.distance(Vec3::ZERO) <= tol)
                );
            }
        }
    }

    /// A cap is a touch, or may be one on a boolean's last try, only with its middle on both
    /// faces; one whose trims are not decided says so.
    #[test]
    fn a_caps_verdict_asks_for_its_middle_on_both_faces() {
        use FootprintVerdict::{CutByTrim, Inside, TrimUndecided, Undecided, WitnessOutside};
        let p = Vec3::new(1.0, 2.0, 3.0);
        for (pair, verdict) in [
            ([Inside, Inside], CapVerdict::Collapse(p)),
            ([Inside, CutByTrim], CapVerdict::CutByTrim(p)),
            ([TrimUndecided, CutByTrim], CapVerdict::CutByTrim(p)),
            ([Inside, TrimUndecided], CapVerdict::TrimUndecided(p)),
            ([Inside, Undecided], CapVerdict::Undecided),
            ([TrimUndecided, Undecided], CapVerdict::Undecided),
            ([CutByTrim, Undecided], CapVerdict::KeepCrossing),
            ([CutByTrim, WitnessOutside], CapVerdict::KeepCrossing),
            ([Inside, WitnessOutside], CapVerdict::KeepCrossing),
            ([Undecided, WitnessOutside], CapVerdict::KeepCrossing),
        ] {
            let [a, b] = pair;
            assert_eq!(trimmed_cap_verdict([a, b], p), verdict, "{pair:?}");
            assert_eq!(trimmed_cap_verdict([b, a], p), verdict, "{pair:?}, turned");
        }
    }

    /// Adversarial local-minimum trap on a rational ellipse hole (Doot Round 5):
    /// Plane `z = 0`, sphere `R = 1000` at `(0, 0, -sqrt(999999))` (cap radius `1.0`,
    /// height `~0.0005`, `tol = 0.001`), closed rational ellipse `(3 cos t, 1.1 + sin t, 0)`.
    /// Its top `(0, 2.1, 0)` is a strict local minimum of distance (`4.41 + 6.9 t^2 + O(t^4)`),
    /// while its bottom `(0, 0.1, 0)` cuts right through the radius-1 cap. Our certified
    /// global interval Bézier check must reject it (and accept an ellipse shifted to `y = 2.5`).
    #[test]
    fn certified_edge_ball_clearance_rejects_rational_ellipse_local_minimum_trap() {
        use crate::curve::ellipse::Ellipse;

        let k = Kernel::default();
        let tol = 0.001;
        let (tu, tl) = effective_tols(tol, 0.0, 0.0).unwrap();
        let sph = sphere_at(-(999_999.0_f64.sqrt()), 1000.0);
        let AnalyticCapOutcome::WithinTol {
            p0: p_pln,
            r0: r_pln,
            ..
        } = plane_sphere_geometry(xy_plane(0.0), sph, tol, tol, tu, tl)
        else {
            panic!("expected WithinTol for R=1000 sphere cap");
        };
        assert!(
            (r_pln - 1.0).abs() < 1e-4,
            "expected cap radius ~1, got {r_pln}"
        );

        // Cutting ellipse: closest point is (0, 0.1, 0) at 0.1 <= r_pln, top (0, 2.1, 0) is a
        // strict local minimum at 2.1 > r_pln.
        let cut_frame = Axis2Placement::new(
            Vec3::new(0.0, 1.1, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let cut_ellipse =
            Curve::from(Ellipse::create_canonical(&k, &cut_frame, 3.0, 1.0, None, None).unwrap());
        let cut_ivl = cut_ellipse.natural_interval();
        assert_eq!(
            edge_curve_strictly_outside_ball(&k, &cut_ellipse, cut_ivl, p_pln, r_pln).unwrap(),
            EdgeBallVerdict::EntersBall,
            "rational ellipse cutting the cap at 0.1 must be proved EntersBall despite top local min at 2.1"
        );

        // Clear ellipse shifted to y = 2.5: closest point is (0, 1.5, 0) > r_pln.
        let clear_frame = Axis2Placement::new(
            Vec3::new(0.0, 2.5, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let clear_ellipse =
            Curve::from(Ellipse::create_canonical(&k, &clear_frame, 3.0, 1.0, None, None).unwrap());
        let clear_ivl = clear_ellipse.natural_interval();
        assert_eq!(
            edge_curve_strictly_outside_ball(&k, &clear_ellipse, clear_ivl, p_pln, r_pln).unwrap(),
            EdgeBallVerdict::StrictlyOutside,
            "clear rational ellipse at distance 1.5 must be certified StrictlyOutside radius-1 ball"
        );
    }

    /// Doot Round 6 (`bd482c7d`) fitted-pcurve inward-bow counterexample:
    /// True rim `u^2 + v^2 = 1`, fitted UV rim `r0 = 0.9` (`delta = 0.1`), piecewise-polynomial
    /// `C^2` height `F(u, v) = (1 - u^2 - v^2) * [a + K * max(u - r0, 0)^3]` over `z = 0`,
    /// with `a = 0.2 * tol` and `K` chosen so `F(0.95, 0) ~ 97.5 * tol >> tol`.
    /// Inside the fitted rim `r <= r0`, `|F| <= 0.2 * tol < tol` everywhere; clipping initial
    /// patches to `[-r0, r0]^2` would falsely collapse the cap! The seeded-component moat must
    /// reject `Collapse`.
    #[test]
    fn plane_bspline_inward_bowed_fitted_rim_with_c2_outer_lobe_never_collapses() {
        use crate::nurbs::b_spline_curve::p1::KnotType;
        use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::topology_traverser::Marks;

        // Convert monomial `sum_{j=0}^d c[j] * s^j` on `s in [0, 1]` to degree-`d` Bernstein coeffs.
        fn power_to_bernstein(c: &[f64]) -> Vec<f64> {
            let d = c.len() - 1;
            let binom = |n: usize, k: usize| -> f64 {
                let mut r = 1.0;
                for i in 0..k {
                    r = r * ((n - i) as f64) / ((i + 1) as f64);
                }
                r
            };
            (0..=d)
                .map(|k| {
                    (0..=k)
                        .map(|j| c[j] * binom(k, j) / binom(d, j))
                        .sum::<f64>()
                })
                .collect()
        }

        // Convert monomial `sum c[j] * (u0 + h*s)^j` to monomial in `s in [0, 1]`.
        fn reparam_monomial(c: &[f64], u0: f64, h: f64) -> Vec<f64> {
            let d = c.len() - 1;
            let mut out = vec![0.0; d + 1];
            let mut pow = vec![0.0; d + 1];
            pow[0] = 1.0;
            for &cj in c {
                for (o, &p) in out.iter_mut().zip(&pow) {
                    *o += cj * p;
                }
                let mut next = vec![0.0; d + 1];
                for i in 0..=d {
                    next[i] += pow[i] * u0;
                    if i < d {
                        next[i + 1] += pow[i] * h;
                    }
                }
                pow = next;
            }
            out
        }

        let mut k = Kernel::default();
        let tol = k.tolerances.approx_tol_3d;
        let a = 0.2 * tol;
        let r0 = 0.9_f64;
        let k_lobe = 1000.0 * tol / det::powi(0.05, 3);
        let dom_lo = -1.5_f64;
        let dom_hi = 1.5_f64;

        // Build exact two-span degree-(5, 2) B-spline over `[-1.5, r0] U [r0, 1.5]` x `[-1.5, 1.5]`:
        //   F(u, v) = (1 - u^2) * P(u) - v^2 * P(u)
        // where `P(u) = a` on `u <= r0` and `P(u) = a + k_lobe * (u - r0)^3` on `u >= r0`.
        // Note: on `s in [0, 1]` with `u = u_a + h*s`, `u` is degree 1 (elevated to 5) and `v` is
        // degree 1 (elevated to 2): `v_bern = [-1.5, 0.0, 1.5]`, `v^2_bern = [2.25, -2.25, 2.25]`.
        let v_bern = [dom_lo, 0.0, dom_hi];
        let v2_bern = [dom_lo * dom_lo, -dom_lo * dom_lo, dom_hi * dom_hi];

        // Span 0 (`[-1.5, r0]`): P(u) = a; (1 - u^2) * P(u) = a - a*u^2.
        let p0_u = [a, 0.0, 0.0, 0.0, 0.0, 0.0];
        let q0_u = [a, 0.0, -a, 0.0, 0.0, 0.0];

        // Span 1 (`[r0, 1.5]`): P(u) = a + k_lobe * (u - r0)^3
        //   = (a - k*r0^3) + (3*k*r0^2)*u + (-3*k*r0)*u^2 + k*u^3.
        let p1_u = [
            a - k_lobe * det::powi(r0, 3),
            3.0 * k_lobe * r0 * r0,
            -3.0 * k_lobe * r0,
            k_lobe,
            0.0,
            0.0,
        ];
        // (1 - u^2) * P(u) = P(u) - u^2 * P(u).
        let q1_u = [
            p1_u[0],
            p1_u[1],
            p1_u[2] - p1_u[0],
            p1_u[3] - p1_u[1],
            -p1_u[2],
            -p1_u[3],
        ];

        let span_rows = |u_a: f64, u_b: f64, p_u: &[f64; 6], q_u: &[f64; 6]| -> Vec<[Point3; 3]> {
            let h = u_b - u_a;
            let b_p = power_to_bernstein(&reparam_monomial(p_u, u_a, h));
            let b_q = power_to_bernstein(&reparam_monomial(q_u, u_a, h));
            (0..=5)
                .map(|i| {
                    let u_i = u_a + h * (i as f64) / 5.0;
                    [0, 1, 2].map(|j| Point3::new(u_i, v_bern[j], b_q[i] - v2_bern[j] * b_p[i]))
                })
                .collect()
        };

        let r_left = span_rows(dom_lo, r0, &p0_u, &q0_u);
        let r_right = span_rows(r0, dom_hi, &p1_u, &q1_u);
        // Join at `u = r0` with knot multiplicity 5 (exact C^0 join of two C^2-matching spans,
        // sharing the control row at `u = r0`).
        let mut ctrl = Vec::with_capacity(11 * 3);
        for row in r_left.iter().chain(r_right.iter().skip(1)) {
            ctrl.extend_from_slice(row);
        }
        let u_knots = [dom_lo, r0, dom_hi];
        let u_mults = [6, 5, 6];
        let v_knots = [dom_lo, dom_hi];
        let v_mults = [3, 3];
        let surf = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 5,
                v_degree: 2,
                control_points: &ctrl,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &u_mults,
                v_multiplicities: &v_mults,
                u_knots: &u_knots,
                v_knots: &v_knots,
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        // Sanity check the surface peak at `(0.95, 0.0)` exceeds `50 * tol` while `(0.0, 0.0)` is `0.2 * tol`.
        let p_center = surf.evaluate_point(&k, Point2::new(0.0, 0.0)).unwrap();
        let p_lobe = surf.evaluate_point(&k, Point2::new(0.95, 0.0)).unwrap();
        assert!((p_center.z - a).abs() < 1e-12, "center z={}", p_center.z);
        assert!(
            p_lobe.z > 50.0 * tol,
            "lobe z={} must exceed 50*tol",
            p_lobe.z
        );

        let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
        let mut sheet = new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        sheet.set_editing_enabled(true);
        {
            let mut state = ArenaNotifyState::new(&sheet);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let this_face = |fid: FaceId| loopuse::notify_ref(crate::error::EntityRef::Face(fid));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            create_face_from_surface(
                &mut k,
                &mut sheet,
                Some(surf.clone_for_evaluation().unwrap()),
                &dom,
                &mut fenv,
            )
            .unwrap();
        }
        sheet.set_editing_enabled(false);
        let sf = *sheet.face_list().first().unwrap();

        let mut plate = create_box(&mut k, Point3::new(-2.0, -2.0, -1.0), 4.0, 4.0, 1.0).unwrap();
        let pf = plate
            .face_list()
            .iter()
            .copied()
            .find(|&fid| {
                let s = plate.face(fid).unwrap().surface.as_ref().unwrap();
                matches!(AnalyticSupport::of(s), Some(AnalyticSupport::Plane { placement, .. })
                    if placement.origin().z.abs() < 1e-9 && placement.z_axis().z.abs() > 0.99)
            })
            .unwrap();
        let p_surf = plate
            .face(pf)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .clone_for_evaluation()
            .unwrap();

        // Fitted UV rim bowed inward to `r0 = 0.9` (every point inside `r <= r0` has `F <= 0.2 * tol`).
        let uv_crv = Curve::from(
            BSplineCurve::create_circle_segment(
                2,
                &Axis2Placement::IDENTITY,
                r0,
                0.0,
                360.0,
                NurbCircleParam::Quadratic,
            )
            .unwrap(),
        );

        let mut breps = CapBreps::Two(&mut plate, &mut sheet);
        let verdict = enclose_cap(
            &k,
            &mut breps,
            [pf, sf],
            [&p_surf, &surf],
            [None, Some(&uv_crv)],
            &mut PairPatches::default(),
            tol,
        )
        .unwrap();
        assert!(
            !matches!(verdict, CapVerdict::Collapse(_)),
            "inward-bowed fitted rim hiding 97.5*tol C^2 lobe must NEVER return Collapse, got {verdict:?}"
        );
    }
}
