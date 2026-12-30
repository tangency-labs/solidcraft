//! Screw sweeps: a profile carried by a screw motion about an axis (a thread's groove, a
//! coil), each wall its profile curve turned exactly and lifted within a tolerance of
//! its true screw surface, capped at both ends. Each B-spline wall keeps that screw
//! surface as its definition, the wall its certified net (#2572,
//! [`crate::surface::procedural_sweep::ProceduralSweep`]).
//!
//! Source: the SolidCraft fork's C API, `capi/src/smlib_sweeps.cpp` of
//! tangency-labs/smlib at `83748ba` (Apache-2.0), commits `d6d44b4` (the screw sweep),
//! `9ddb350` (walls within the tolerance asked, end spans included, #1162), `a19e7bf`
//! (a profile line along the axis sweeps an exact cylinder, #1163), `9354003`
//! (`smlib_screw_sweep_radial`) and `9d665d0` (no radial law adds no offset). It is not
//! part of SMLib: the construction uses only kernel calls that are.
//!
//! | Rust                         | Fork (`capi/src/smlib_sweeps.cpp`)  |
//! |------------------------------|-------------------------------------|
//! | [`screw_sweep`]              | `smlib_screw_sweep`                 |
//! | [`screw_sweep_radial`]       | `smlib_screw_sweep_radial`          |
//! | [`screw_sweep_body`], [`screw_sweep_radial_body`] | the same, up to `finish` (not included) |
//! | `Screw` (private)            | `Screw`                             |
//! | `Stations` (private)         | `Stations`                          |
//! | `lift_error` (private)       | `lift_error`                        |
//! | `offset_error` (private)     | `offset_error`                      |
//! | `path` (private)             | `path`                              |
//! | `nurbs_of` (private)         | `nurbs_of`                          |
//! | `path_curve` (private)       | `path_curve`                        |
//! | `axial_radius` (private)     | `axial_radius`                      |
//! | `cylinder_piece` (private)   | `cylinder_piece`                    |
//! | `screw_wall` (private)       | `screw_wall`                        |
//! | `sweep` (private)            | `screw_sweep`                       |
//! | [`screw_sweep_with`], [`screw_sweep_with_body`], [`Walls`] | none (SolidCraft's screw sweep's joined walls) |
//!
//! Deviations:
//! - **Inputs.** The profile is a slice of [`Curve`]s (the fork parses a flat curve
//!   list); each must be an `SmBSplineCurve` (a B-spline, line or conic) of dimension 3.
//!   The radial law is `(turn, offset)` pairs. The result is the new [`Brep`]; a
//!   rejected input is [`SolidError::InvalidInput`] (`SMLIB_ERR_ARG`), and a result that
//!   is not a closed manifold solid is `SM_ERR` (`SMLIB_ERR_NOT_SOLID`). The `_body`
//!   variants stop where the fork hands the body to its `finish`, without that check,
//!   so a C API port can give `SMLIB_ERR_EMPTY` / `SMLIB_ERR_NOT_SOLID` itself.
//! - **Bounds.** As the fork: at most [`MAX_STATIONS`] spans in all and [`MAX_LAW`] law
//!   pairs. The turns are bounded by the spans: at most [`MAX_TURNS`], as many as the spans
//!   hold at a span of an eighth of a turn (the fork's 200 is no bound of the work). Added:
//!   the span width's shrinking loop stops after [`MAX_SHRINK`] steps, and a wall's control
//!   net holds at most [`MAX_NET_POINTS`] points; past either the sweep is `InvalidInput`.
//!   The sweep checks for cancellation before each wall face.
//! - **The caps.** A point at turn 0 is the point itself (moved by the radial shift), and
//!   one at the last turn is the end cap's placement applied to it, so a wall's first and
//!   last stations and the caps are the same points by construction; the fork computes
//!   them as `o + R (p - o) + k lift`, which can be an ulp off.
//! - **Faces.** Faces are made under arena notification identities and stitched under
//!   them, as the kernel's own primitives are; the result's cached topology is
//!   refreshed ([`Brep::refresh_cached_topology`]).
//! - **Joined walls (not the fork's).** With [`Walls::Joined`] a B-spline wall is one
//!   face across the half turns the cylinders break at (SolidCraft's screw sweep's
//!   `join_spline_walls`, which made a thread's flanks continuous): the pieces' nets
//!   joined at their shared stations, each span keeping its piece's width, and its
//!   definition one half angle per span. The fork's layout is [`Walls::Pieces`].
//! - **Definitions (#2572, not the fork's).** Each B-spline wall's surface carries its
//!   definition, the profile curve under the screw motion over the wall's stations, and
//!   the wall's certified distance from it. The wall itself is built as before; an exact
//!   cylinder (a profile line along the axis) and the caps keep none.
//! - **A profile curve on the axis (#23809, not the fork's).** It sweeps a stretch of the
//!   axis, no face: its wall is left out (the port built it, a surface degenerate to a line,
//!   and failed), and the stitch joins the walls and caps beside it along the axis, splitting
//!   their edges where each ends.
//! - **A profile across the axis (#23808, not the fork's).** A profile on a plane through the
//!   axis that crosses it is refused (`refuse_crossing`): its two sides' coils meet along the
//!   axis alone near the ends, which no solid holds. The port built the walls, a body whose
//!   volume could not be measured. A side the exact search leaves undecided within its bound
//!   is never taken as clear: the sweep is refused, naming the bound
//!   ([`SweepFailure::AxisSideUndecided`], #25645).

// The fork's range tests are NaN-safe negations (`!(x > y)`); kept as written.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::math::det;
use std::f64::consts::TAU;

use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::line::Line;
use crate::error::sweep::{ProfileCurveStep, SweepFailure};
use crate::error::{EntityRef, Failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::{
    BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData, SurfParamType,
};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::cone::Cone;
use crate::surface::procedural_sweep::ScrewAxialLift;
use crate::surface::procedural_sweep::{
    NormalOffsetSource, ProceduralSweep, RadialLaw, ScrewMotion,
};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p8::{self, FaceBuildEnv};
use crate::topology::{Brep, FaceId};

mod overlap;

const OP: &str = "sweep::screw::screw_sweep";

/// The most spans a screw sweep's walls take in all (`SMLIB_SCREW_MAX_STATIONS`).
pub const MAX_STATIONS: f64 = 12000.0;
/// The most turns a screw sweep takes: as many as [`MAX_STATIONS`] spans hold at the widest
/// span, an eighth of a turn, so more turns always take more spans. It only refuses early
/// what the span bound refuses anyway (the fork's `SMLIB_SCREW_MAX_TURNS`, 200, has no
/// reason of its own).
pub const MAX_TURNS: f64 = MAX_STATIONS / 8.0;
/// The most `(turn, offset)` pairs of a radial law (`SMLIB_SCREW_MAX_LAW`).
pub const MAX_LAW: usize = 1024;
/// The most steps the span width shrinks by 1% to meet the tolerance (not in the fork,
/// whose loop ends because the lift error vanishes with the span).
pub const MAX_SHRINK: usize = 20_000;
/// The most control points of one wall (profile curve control points times
/// `2 * spans + 1`; not in the fork).
pub const MAX_NET_POINTS: usize = 4_000_000;
/// A coordinate no larger than this (the fork's `MAX_COORD`: mm, 1000 km).
const MAX_COORD: f64 = 1e9;

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// `std::min`: `b` when it is less, else `a`.
fn min2(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

/// `std::max`: `b` when `a` is less, else `a`.
fn max2(a: f64, b: f64) -> f64 {
    if a < b {
        b
    } else {
        a
    }
}

/// The screw motion: about the axis through `o` along unit `k`, rising `pitch` per turn,
/// the section carried by angle `a` (radians, right-handed about `k`), and first moved
/// off the axis by `offset(a)` along `e` (the radial variant: the unit direction from the
/// axis into the profile's half-plane), `offset(a)` piecewise linear through (`angles`,
/// `offsets`) and held beyond them. No offsets: none.
struct Screw {
    o: Point3,
    k: Vec3,
    e: Vec3,
    pitch: f64,
    /// The angle the motion ends at, `2 pi turns`: where the end cap sits.
    total: f64,
    /// The turns the motion makes.
    turns: f64,
    angles: Vec<f64>,
    offsets: Vec<f64>,
}

impl Screw {
    /// Rodrigues: `v` turned right-handed about `k` by angle `a`.
    fn turn(&self, v: Vec3, a: f64) -> Vec3 {
        v * det::cos(a)
            + self.k.cross(v) * det::sin(a)
            + self.k * (self.k.dot(v) * (1.0 - det::cos(a)))
    }

    fn lift(&self, a: f64) -> f64 {
        self.pitch * a / TAU
    }

    fn offset(&self, a: f64) -> f64 {
        let (Some(&a0), Some(&o0)) = (self.angles.first(), self.offsets.first()) else {
            return 0.0;
        };
        if !(a > a0) {
            return o0;
        }
        for (wa, wo) in self.angles.windows(2).zip(self.offsets.windows(2)) {
            if let (&[a_prev, a_i], &[o_prev, o_i]) = (wa, wo) {
                if a <= a_i {
                    return o_prev + (o_i - o_prev) * (a - a_prev) / (a_i - a_prev);
                }
            }
        }
        self.offsets.last().copied().unwrap_or(0.0)
    }

    /// The move off the axis at angle `a`, before the turn: `e * offset(a)`, or none
    /// without a law (`e` is then unset).
    fn shift(&self, a: f64) -> Vec3 {
        if self.offsets.is_empty() {
            Vec3::ZERO
        } else {
            self.e * self.offset(a)
        }
    }

    /// Where `p` goes at angle `a`. Where a cap sits the point is the cap's own: at turn 0
    /// the motion is the identity but for the radial shift, so `p` goes to `p + shift(0)`
    /// exactly, the point the start cap has (placed by [`Self::placement`] at 0, the identity
    /// moved by the shift); at the end, `total`, it is [`Self::placement`] at `total` applied
    /// to `p`, as the end cap's points are placed. Elsewhere `o + R (p - o + shift) + k lift`,
    /// which at the caps can be an ulp of `|o|` off them.
    fn at(&self, p: Point3, a: f64) -> Point3 {
        if a == 0.0 {
            return p + self.shift(0.0);
        }
        if a == self.total {
            return self.placement(a).transform_point(p);
        }
        self.o + self.turn(p - self.o + self.shift(a), a) + self.k * self.lift(a)
    }

    /// How far `p` lies from the axis.
    fn reach(&self, p: Point3) -> f64 {
        let w = p - self.o;
        (w - self.k * w.dot(self.k)).length()
    }

    /// The motion as a placement of the section:
    /// `p -> o + R (p - o + e offset) + k lift`, its origin
    /// `o - R o + R e offset + k lift`.
    fn placement(&self, a: f64) -> Axis2Placement {
        let origin = self.o - self.turn(Vec3::new(self.o.x, self.o.y, self.o.z), a)
            + self.turn(self.shift(a), a)
            + self.k * self.lift(a);
        Axis2Placement::new(origin, self.turn(Vec3::X, a), self.turn(Vec3::Y, a))
    }
}

/// The stations of a piece of the turns: `n` spans of `h` radians each, from `t[0]` to
/// `t[n]`. Each span carries the profile round as an exact rational quadratic arc does
/// a point (its middle control point at the span's middle angle, out by
/// `1 / cos(h / 2)`, weighted `cos(h / 2)`), and lifts it by the same rational
/// quadratic of the lifts at the span's ends and middle: every point of a wall lies
/// exactly as far from the axis as its profile point and exactly at the angle the arc
/// turns it to, only lifted off the screw surface there, by at most
/// `|pitch| / (2 pi) * lift_error(h)`. A radial offset that changes by `d` across a
/// span strays at most `|d| * offset_error(h)` more.
struct Stations {
    t: Vec<f64>,
    /// The first station (`t` is never empty: it holds `n + 1` stations).
    start: f64,
    /// The last station.
    end: f64,
    /// `h / 2`.
    half: f64,
}

impl Stations {
    fn new(from: f64, to: f64, n: usize) -> Self {
        let mut t = Vec::new();
        for i in 0..=n {
            t.push(if i == n {
                to
            } else {
                from + (to - from) * i as f64 / n as f64
            });
        }
        let start = t.first().copied().unwrap_or(to);
        let end = t.last().copied().unwrap_or(to);
        Self {
            t,
            start,
            end,
            half: 0.5 * (to - from) / n as f64,
        }
    }

    fn spans(&self) -> usize {
        self.t.len().saturating_sub(1)
    }

    /// The knots across the stations, as unique values and multiplicities: double
    /// inside (the arcs meet tangent), triple at the ends.
    fn knots(&self) -> (Vec<f64>, Vec<usize>) {
        let n = self.t.len();
        let mult = (0..n)
            .map(|i| if i == 0 || i + 1 == n { 3 } else { 2 })
            .collect();
        (self.t.clone(), mult)
    }

    /// The weight of control point `j` (of `2 * spans + 1`) across the stations.
    fn weight(&self, j: usize) -> f64 {
        if j % 2 == 0 {
            1.0
        } else {
            det::cos(self.half)
        }
    }
}

/// How far, in radians of turn, the rational quadratic lift of a span of half-angle
/// `half` leads or lags the true lift, at most (sampled: the difference is smooth, odd
/// and nought at the span's middle and ends, about `0.008 h^3`).
pub(crate) fn lift_error(half: f64) -> f64 {
    let mut worst: f64 = 0.0;
    for i in 0..=2048 {
        let s = f64::from(i) / 2048.0;
        let lift = half * s / (1.0 - (1.0 - s * s) * (1.0 - det::cos(half)) / 2.0);
        worst = max2(
            worst,
            (lift - 2.0 * det::atan(det::tan(half / 2.0) * s)).abs(),
        );
    }
    worst
}

/// How far, per unit change of offset across a span of half-angle `half`, the rational
/// quadratic offset strays from the true offset turned with the profile, at most
/// (about `h / 8`).
fn offset_error(half: f64) -> f64 {
    let c = det::cos(half);
    let h = 2.0 * half;
    let mut worst: f64 = 0.0;
    for i in 0..=4096 {
        let s = -1.0 + f64::from(i) / 2048.0;
        let t = 0.5 * (s + 1.0);
        let b0 = (1.0 - t) * (1.0 - t);
        let b1 = 2.0 * t * (1.0 - t);
        let b2 = t * t;
        let den = b0 + c * b1 + b2;
        let ax = 0.5 * (b2 - b0) * c / den;
        let ay = 0.5 * (b2 + b0) * det::sin(half) / den;
        let phi = 2.0 * det::atan(det::tan(half / 2.0) * s);
        worst = max2(
            worst,
            det::hypot(ax - phi / h * det::cos(phi), ay - phi / h * det::sin(phi)),
        );
    }
    worst
}

/// The control points of `p`'s path under the screw motion over `st` (`2 * spans + 1`
/// of them).
fn path(m: &Screw, p: Point3, st: &Stations) -> Vec<Point3> {
    let w = p - m.o;
    let axial = w.dot(m.k);
    let radial = w - m.k * axial;
    let mut d = Vec::new();
    for pair in st.t.windows(2) {
        if let [t0, t1] = *pair {
            d.push(m.at(p, t0));
            let mid = 0.5 * (t0 + t1);
            d.push(
                m.o + m.turn(radial + m.shift(mid), mid) * (1.0 / det::cos(st.half))
                    + m.k * (axial + m.lift(mid)),
            );
        }
    }
    if let Some(&last) = st.t.last() {
        d.push(m.at(p, last));
    }
    d
}

/// A profile curve as the NURBS its control points pair up in.
struct Nurbs {
    degree: usize,
    points: Vec<Point3>,
    mult: Vec<usize>,
    unique: Vec<f64>,
    weights: Vec<f64>,
    /// The parameter interval of the curve the axis-side search reads (`None`: the whole
    /// NURBS, as the screw sweep's walls are built). A revolution sweeps each curve over its
    /// natural interval ([`refuse_overlapping_revolution`]).
    active: Option<(f64, f64)>,
}

/// The `SmBSplineCurve` part of a profile curve (`SM_CAST_PTR(SmBSplineCurve, ..)`).
fn bspline_of(curve: &Curve) -> Result<BSplineCurve> {
    match curve.clone().into_kind() {
        CurveKind::BSpline(b) => Ok(b),
        CurveKind::Line(l) => Ok(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Ok(e.base().clone()),
        CurveKind::Hyperbola(h) => Ok(h.base().clone()),
        CurveKind::Parabola(p) => Ok(p.base().clone()),
        _ => Err(SolidError::sweep(
            OP,
            SweepFailure::CurveWithoutBSplineForm { entity: None },
        )),
    }
}

/// [`SweepFailure::ProfileCurveStepFailed`] for `step`, chaining the error it gave.
fn profile_step_failed(step: ProfileCurveStep, cause: SolidError) -> SolidError {
    Failure::new(OP, SweepFailure::ProfileCurveStepFailed { step })
        .caused_by(cause)
        .into_error()
}

fn nurbs_of(curve: &Curve) -> Result<Nurbs> {
    let c = bspline_of(curve)?
        .canonical()
        .map_err(|cause| profile_step_failed(ProfileCurveStep::Nurbs, cause))?;
    if c.dim != 3 {
        return Err(SolidError::sweep(
            OP,
            SweepFailure::ProfileCurveNotThreeDimensional { dim: c.dim },
        ));
    }
    if c.control_points
        .iter()
        .any(|p| !(p.x.abs() <= MAX_COORD && p.y.abs() <= MAX_COORD && p.z.abs() <= MAX_COORD))
    {
        return Err(bad("a profile control point is not finite or out of range"));
    }
    Ok(Nurbs {
        degree: c.degree,
        points: c.control_points,
        mult: c.knot_multiplicities,
        unique: c.knots,
        weights: c.weights,
        active: None,
    })
}

/// The path of `p` over `st` as a curve: the edge a profile vertex traces, exactly as
/// the walls on either side of it have it.
fn path_curve(m: &Screw, p: Point3, st: &Stations) -> Result<Curve> {
    let d = path(m, p, st);
    let weights: Vec<f64> = (0..d.len()).map(|j| st.weight(j)).collect();
    let (knots, mult) = st.knots();
    let c = BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: 2,
        control_points: &d,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &mult,
        knots: &knots,
        knot_type: KnotType::Unspecified,
        weights: Some(&weights),
        trim: None,
    })?;
    Ok(Curve::from(c))
}

/// A profile line parallel to the axis sweeps the cylinder its points turn on: its
/// radius when `line` runs within a thousandth of `tolerance` of parallel to the axis,
/// at least `1e-6` off it; `0` otherwise.
fn axial_radius(k: &Kernel, m: &Screw, line: &Curve, tolerance: f64) -> Result<f64> {
    if !matches!(line.kind(), CurveKind::Line(_)) {
        return Ok(0.0);
    }
    let ends = line.ends(k)?;
    let (a, b) = (ends.start, ends.end);
    // How far a point of the line strays from the axis lies between the ends' and the
    // nearest point's (the distance is convex along the line).
    let w = a - m.o;
    let d = b - a;
    let wp = w - m.k * w.dot(m.k);
    let dp = d - m.k * d.dot(m.k);
    let t = if dp.dot(dp) > 0.0 {
        (-wp.dot(dp) / dp.dot(dp)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let ra = m.reach(a);
    let rb = m.reach(b);
    let nearest = (wp + dp * t).length();
    let far = max2(ra, rb);
    let near = min2(nearest, min2(ra, rb));
    if !(near >= 1e-6 && far - near <= 1e-3 * tolerance) {
        return Ok(0.0);
    }
    Ok(0.5 * (ra + rb))
}

/// Runs `body` with a face-construction environment over an arena-only notification
/// store, as the kernel's primitives build their faces.
fn with_face_env<T>(
    k: &mut Kernel,
    b: &mut Brep,
    body: impl FnOnce(&mut Kernel, &mut Brep, &mut FaceBuildEnv<'_, '_>) -> Result<T>,
) -> Result<T> {
    let mut state = crate::topology::brep::p2::ArenaNotifyState::new(b);
    let mut env = state.env(None);
    let mut marks = crate::topology::topology_traverser::Marks::default();
    let this_face = |f: FaceId| crate::topology::loopuse::notify_ref(EntityRef::Face(f));
    let mut fenv = FaceBuildEnv {
        env: &mut env,
        marks: &mut marks,
        this_face: &this_face,
    };
    body(k, b, &mut fenv)
}

/// The piece of the cylinder of `radius` the profile line from `a` to `b` sweeps over
/// the stations of `st` (at most 202.5 degrees of turn): an exact cylinder about the
/// axis, bounded by the line placed at both ends of the piece and its ends' paths. The
/// cylinder's own turn starts a quarter turn before the piece and its height runs past
/// it, so the piece lies inside its domain.
fn cylinder_piece(
    k: &mut Kernel,
    brep: &mut Brep,
    m: &Screw,
    a: Point3,
    b: Point3,
    radius: f64,
    st: &Stations,
) -> Result<FaceId> {
    let (a0, a1) = (st.start, st.end);
    let w = a - m.o;
    let radial = w - m.k * w.dot(m.k);
    let e = radial * (1.0 / radial.length());
    let x = m.turn(e, a0 - 0.25 * TAU);
    let y = m.k.cross(x);
    let z0 = min2((a - m.o).dot(m.k), (b - m.o).dot(m.k)) + min2(m.lift(a0), m.lift(a1));
    let z1 = max2((a - m.o).dot(m.k), (b - m.o).dot(m.k)) + max2(m.lift(a0), m.lift(a1));
    let margin = 0.25 * (z1 - z0) + 1e-3;
    let base = m.o + m.k * (z0 - margin);
    let cylinder = Cone::new_cylinder_bounded(
        base,
        x,
        y,
        radius,
        0.0,
        360.0,
        z1 - z0 + 2.0 * margin,
        false,
        false,
        false,
    );
    let line = |at: f64| -> Result<Curve> {
        Ok(Curve::from(Line::create_line_segment(
            3,
            m.at(a, at),
            m.at(b, at),
            None,
        )?))
    };
    let curves = vec![
        Some(line(a0)?),
        Some(path_curve(m, b, st)?),
        Some(line(a1)?),
        Some(path_curve(m, a, st)?),
    ];
    let orient = [
        OrientType::Same,
        OrientType::Same,
        OrientType::Opposite,
        OrientType::Opposite,
    ];
    let made = with_face_env(k, brep, |k, brep, fenv| {
        let region = brep.infinite_region();
        p8::create_faces_with_curves(
            k,
            brep,
            region,
            &[4],
            Some(curves),
            &orient,
            Some(Surface::from(cylinder)),
            fenv,
        )
    })?;
    let [face] = made.faces.as_slice() else {
        return Err(SolidError::sweep(
            OP,
            SweepFailure::CylinderPieceNotOneFace {
                faces: made.faces.len(),
            },
        ));
    };
    Ok(*face)
}

/// The wall one profile curve sweeps over the consecutive pieces `pieces` (one, unless
/// the walls are joined): across the profile curve its NURBS, across the turns each
/// control point's path, the weights the curve's times the arcs'. A wall's point is the
/// curve's weighted mean of its control points' paths at the same parameter, which all
/// turn and lift alike, so the wall is the profile curve turned and lifted as one. The
/// pieces' paths are joined at their shared stations as they are, each span keeping its
/// piece's width (nothing is refitted): the knots are the pieces' stations, double inside
/// and triple at the ends.
fn screw_wall(m: &Screw, c: &Nurbs, pieces: &[Stations]) -> Result<BSplineSurface> {
    let count = c.points.len();
    let across = 2 * pieces.iter().map(Stations::spans).sum::<usize>() + 1;
    // `path` gives each control point `2 * spans + 1` points: the net has `count * across`
    count
        .checked_mul(across)
        .filter(|&n| n <= MAX_NET_POINTS)
        .ok_or_else(|| bad("a wall's control net is too large"))?;
    let mut net = Vec::new();
    let mut weights = Vec::new();
    for (l, &p) in c.points.iter().enumerate() {
        let w = c.weights.get(l).copied().unwrap_or(1.0);
        for (i, st) in pieces.iter().enumerate() {
            // a later piece's first point is the one before it ended on
            for (j, q) in path(m, p, st)
                .into_iter()
                .enumerate()
                .skip(usize::from(i > 0))
            {
                net.push(q);
                weights.push(w * st.weight(j));
            }
        }
    }
    let (vknots, vmult) = joined_knots(pieces);
    BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: c.degree,
        v_degree: 2,
        control_points: &net,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &c.mult,
        v_multiplicities: &vmult,
        u_knots: &c.unique,
        v_knots: &vknots,
        knot_type: KnotType::Unspecified,
        weights: Some(&weights),
        uv_domain: None,
    })
}

/// Make the support that a normal move of a retained straight screw wall needs.
/// The fitted profile is swept by the ordinary screw-wall builder. The exact
/// source rides on it for evaluations tighter than the certified net bound.
/// The existing turn spans and face parameter map are preserved.
///
/// # Errors
/// Refuses a general path, a non-affine screw profile, a radial law, and a net
/// whose error cannot reach `tolerance` without changing the old chart.
pub fn offset_screw_support(
    k: &Kernel,
    definition: &ProceduralSweep,
    distance: f64,
    tolerance: f64,
) -> Result<Surface> {
    offset_screw_support_with_lift(
        k,
        definition,
        distance,
        tolerance,
        ScrewAxialLift::Quadratic,
    )
}

/// The affine source of a straight screw wall moved by `distance` along its face's normal:
/// the source keeps its line, and its distance is measured in the source's own profile and
/// turn orientation, which the face's chart may reverse.
///
/// # Errors
/// Refuses a non-affine screw profile, a singular face chart, and a distance that is not finite
/// or takes the source's own past the finite numbers.
pub fn moved_screw_source(
    definition: &ProceduralSweep,
    distance: f64,
) -> Result<NormalOffsetSource> {
    let mut source = definition
        .affine_screw_source()?
        .ok_or_else(|| bad("a normal screw offset requires an affine polynomial source"))?;
    let ([a, c], [b, d], swapped) = definition.definition_map();
    if ![a, b, c, d].into_iter().all(f64::is_finite) || b == 0.0 || d == 0.0 {
        return Err(bad("a screw offset needs a nonsingular face chart"));
    }
    source.distance += distance * b.signum() * d.signum() * if swapped { -1.0 } else { 1.0 };
    if !source.distance.is_finite() {
        return Err(bad("a screw offset needs a finite distance"));
    }
    Ok(source)
}

/// Make a normal screw support with a selected axial lift representation.
///
/// # Errors
///
/// Those of [`offset_screw_support`].
pub fn offset_screw_support_with_lift(
    k: &Kernel,
    definition: &ProceduralSweep,
    distance: f64,
    tolerance: f64,
    lift: ScrewAxialLift,
) -> Result<Surface> {
    if !(distance.is_finite() && tolerance.is_finite() && tolerance > 0.0) {
        return Err(bad(
            "a screw offset needs a finite distance and positive tolerance",
        ));
    }
    let motion = definition
        .screw()
        .and_then(ScrewMotion::invariant_motion)
        .ok_or_else(|| bad("expected an invariant screw motion"))?;
    let source = moved_screw_source(definition, distance)?;
    let domain = definition.profile().natural_interval();
    let (profile, _) = source.section(&motion)?.approximate_profile(
        source.parameters,
        [domain.min(), domain.max()],
        tolerance * 0.25,
    )?;
    let mut offset = ProceduralSweep::create_normal_offset(
        &profile,
        motion,
        definition.stations(),
        definition.half_angles(),
        source,
    )?;
    refined_screw_wall(
        k,
        &mut offset,
        definition.definition_map(),
        tolerance,
        None,
        lift,
    )
}

/// Try a normal support on a retained wall. Labels read from a file can supply
/// operands only after reconstructing the full net and proving its correspondence
/// on the actual face chart. Missing definitions or different nets return `None`.
///
/// # Errors
/// Those of rebuilding and offsetting a recognized screw wall.
pub fn offset_retained_screw_support(
    k: &Kernel,
    surface: &Surface,
    distance: f64,
    tolerance: f64,
) -> Result<Option<Surface>> {
    let Some(definition) = verified_screw_definition(k, surface)? else {
        return Ok(None);
    };
    offset_screw_support(k, definition, distance, tolerance).map(Some)
}

/// Find a retained screw definition with a proved connection to its parameter net.
/// A remembered definition is checked against every control entry before it can
/// be used for another modelling operation.
///
/// # Errors
/// Those of reading and reconstructing the net.
pub fn verified_screw_definition<'a>(
    k: &Kernel,
    surface: &'a Surface,
) -> Result<Option<&'a ProceduralSweep>> {
    let Some(definition) = surface.kept_sweep().filter(|d| {
        d.screw()
            .is_some_and(ScrewMotion::has_zero_radial_displacement)
    }) else {
        return Ok(None);
    };
    if definition.is_label() {
        let rebuilt = if definition.normal_offset_source().is_some() {
            let SurfaceKind::BSpline(net) = surface.kind() else {
                return Ok(None);
            };
            let canonical = net.canonical()?;
            let (angular, degree) = if definition.definition_map().2 {
                (&canonical.u_knots, canonical.u_degree)
            } else {
                (&canonical.v_knots, canonical.v_degree)
            };
            let lift = match degree {
                2 => ScrewAxialLift::Quadratic,
                3 => ScrewAxialLift::Cubic,
                _ => return Ok(None),
            };
            let originals = definition.half_angles().len();
            let turns = angular.len().saturating_sub(1);
            let Some(divisions) = turns.checked_div(originals).filter(|&n| n > 0) else {
                return Ok(None);
            };
            if turns.checked_rem(originals) != Some(0) {
                return Ok(None);
            }
            let mut rebuilt = definition.clone();
            refined_screw_wall(
                k,
                &mut rebuilt,
                definition.definition_map(),
                f64::MAX,
                Some(divisions),
                lift,
            )?
        } else {
            screw_wall_on_chart(k, definition, definition.definition_map())?
        };
        let (SurfaceKind::BSpline(a), SurfaceKind::BSpline(b)) = (surface.kind(), rebuilt.kind())
        else {
            return Ok(None);
        };
        if !definition.matches_rebuilt_net(a, b)? {
            return Ok(None);
        }
    }
    Ok(Some(definition))
}

/// Continue a straight screw wall by the operation's proved extension, while retaining
/// the source, displacement, and all chart spans of the existing wall.
///
/// # Errors
/// An invalid reach, a singular section, or a fitted support outside the station
/// count or tolerance budgets.
pub fn continue_screw_support(
    k: &Kernel,
    definition: &ProceduralSweep,
    reach: f64,
    extra_turn: f64,
    tolerance: f64,
) -> Result<Surface> {
    continue_screw_support_with_lift(
        k,
        definition,
        reach,
        extra_turn,
        tolerance,
        ScrewAxialLift::Quadratic,
    )
}

/// The share of an offset's approximation tolerance a continued support's net takes when explicit
/// sections are cut from it. That tolerance is half the body's and a section must fit a quarter
/// of the body's, the net's error included: at the whole tolerance the net's axial lift alone may
/// use that quarter up. At a quarter of it the net uses at most an eighth of the body's tolerance.
pub const SECTION_NET_SHARE: f64 = 0.25;

/// Continue a normal screw support using the chart of the original surface.
///
/// # Errors
///
/// Those of [`continue_screw_support`].
pub fn continue_screw_support_with_lift(
    k: &Kernel,
    definition: &ProceduralSweep,
    reach: f64,
    extra_turn: f64,
    tolerance: f64,
    lift: ScrewAxialLift,
) -> Result<Surface> {
    if !(reach.is_finite()
        && reach > 0.0
        && extra_turn.is_finite()
        && extra_turn >= 0.0
        && tolerance.is_finite()
        && tolerance > 0.0)
    {
        return Err(bad(
            "screw continuation needs finite positive reach and tolerance",
        ));
    }
    let motion = definition
        .screw()
        .ok_or_else(|| bad("a general path is not a screw motion"))?;
    let source = definition
        .affine_screw_source()?
        .ok_or_else(|| bad("screw continuation requires an affine polynomial source"))?;
    let section = source.section(motion)?;
    let [lo, hi] = source.parameters;
    let width = Ivl::from(hi) - Ivl::from(lo);
    let speed = (Ivl::from(section.profile_speed_lower_bound()) / width).lo;
    if !speed.is_finite() || speed <= 0.0 {
        return Err(bad("screw continuation needs a positive profile speed"));
    }
    let padding = Ivl::from(reach) / Ivl::from(speed);
    let kept = definition.profile().natural_interval();
    let w0 = (Ivl::from(kept.min()) - padding).lo;
    let w1 = (Ivl::from(kept.max()) + padding).hi;
    let root = (Ivl::new(w0, w1) - Ivl::from(lo)) / width;
    let turn_speed = section.turn_speed_lower_bound(root)?;
    let angle = (Ivl::from(reach) / Ivl::from(turn_speed) + Ivl::from(extra_turn)).hi;
    let (Some(&start), Some(&end)) = (definition.stations().first(), definition.stations().last())
    else {
        return Err(bad("screw continuation has no old station interval"));
    };
    let from = (Ivl::from(start) - Ivl::from(angle)).lo;
    let to = (Ivl::from(end) + Ivl::from(angle)).hi;
    let max_width = span_width(motion.pitch().abs() / TAU, tolerance * 0.25)?;
    let count_left = ((start - from) / max_width).ceil();
    let count_right = ((to - end) / max_width).ceil();
    let count = count_left + count_right + definition.half_angles().len() as f64;
    if !count.is_finite() || count > MAX_STATIONS || count_left < 1.0 || count_right < 1.0 {
        return Err(bad("screw continuation exceeds its station limit"));
    }
    let before = Stations::new(from, start, count_left as usize);
    let after = Stations::new(end, to, count_right as usize);
    let stations: Vec<_> = before
        .t
        .iter()
        .copied()
        .chain(definition.stations().iter().copied().skip(1))
        .chain(after.t.iter().copied().skip(1))
        .collect();
    let halves: Vec<_> = std::iter::repeat_n(before.half, before.spans())
        .chain(definition.half_angles().iter().copied())
        .chain(std::iter::repeat_n(after.half, after.spans()))
        .collect();
    let (profile, _) =
        section.approximate_profile(source.parameters, [w0, w1], tolerance * 0.25)?;
    let mut continued = ProceduralSweep::create_normal_offset(
        &profile,
        motion.clone(),
        &stations,
        &halves,
        source,
    )?;
    refined_screw_wall(
        k,
        &mut continued,
        definition.definition_map(),
        tolerance,
        None,
        lift,
    )
}

/// The axial lift degree of an existing retained normal support.
#[must_use]
pub fn retained_screw_lift(surface: &Surface, definition: &ProceduralSweep) -> ScrewAxialLift {
    let cubic = match surface.kind() {
        SurfaceKind::BSpline(net) => net.gw_nurb().is_some_and(|net| {
            (if definition.definition_map().2 {
                net.p()
            } else {
                net.q()
            }) == 3
        }),
        _ => false,
    };
    if cubic {
        ScrewAxialLift::Cubic
    } else {
        ScrewAxialLift::Quadratic
    }
}

fn refined_screw_wall(
    k: &Kernel,
    definition: &mut ProceduralSweep,
    chart: ([f64; 2], [f64; 2], bool),
    tolerance: f64,
    divisions: Option<usize>,
    lift: ScrewAxialLift,
) -> Result<Surface> {
    let (a, b, _) = chart;
    if a != [0.0, 0.0] || b != [1.0, 1.0] {
        return Err(bad("refined screw support needs the original chart"));
    }
    let net = definition.refined_normal_support_with_lift(
        k,
        divisions,
        tolerance,
        MAX_STATIONS as usize,
        MAX_NET_POINTS,
        lift,
    )?;
    let mut surface = Surface::from(net);
    surface.set_sweep_definition(definition.clone());
    if chart.2 {
        surface.swap_uv(k)?;
    }
    Ok(surface)
}

/// Reconstruct the ordinary screw wall over its original stations and face map.
fn screw_wall_on_chart(
    k: &Kernel,
    definition: &ProceduralSweep,
    chart: ([f64; 2], [f64; 2], bool),
) -> Result<Surface> {
    let motion = definition
        .screw()
        .ok_or_else(|| bad("a general path is not a screw motion"))?;
    if !motion.has_zero_radial_displacement() {
        return Err(bad("a normal screw wall needs an invariant motion"));
    }
    let profile = definition.profile();
    let domain = profile.natural_interval();
    let ([a, c], [b, d], swapped) = chart;
    if ![a, b, c, d].into_iter().all(f64::is_finite) || b == 0.0 || d == 0.0 {
        return Err(bad("a screw wall needs a nonsingular face chart"));
    }
    let nurbs = nurbs_of(&Curve::from(profile.copy()))?;
    let stations = definition.stations();
    let halves = definition.half_angles();
    let (Some(&start), Some(&end)) = (stations.first(), stations.last()) else {
        return Err(bad("a screw offset has no station interval"));
    };
    if stations.len() > MAX_STATIONS as usize + 1 || halves.len() + 1 != stations.len() {
        return Err(bad("a screw offset has an invalid station count"));
    }
    let mut pieces: Vec<Stations> = Vec::new();
    for (points, &half) in stations.windows(2).zip(halves) {
        let [lo, hi] = *points else { continue };
        if let Some(piece) = pieces.last_mut().filter(|piece| piece.half == half) {
            piece.t.push(hi);
            piece.end = hi;
        } else {
            pieces.push(Stations {
                t: vec![lo, hi],
                start: lo,
                end: hi,
                half,
            });
        }
    }
    let ordinary = Screw {
        o: motion.origin(),
        k: motion.axis(),
        e: Vec3::ZERO,
        pitch: motion.pitch(),
        total: end,
        turns: (end - start) / TAU,
        angles: Vec::new(),
        offsets: Vec::new(),
    };
    k.check_cancelled(OP)?;
    let net = screw_wall(&ordinary, &nurbs, &pieces)?;
    let mut made = Surface::from(net);
    let [ua, ub] = [(domain.min() - a) / b, (domain.max() - a) / b];
    let [va, vb] = [(start - c) / d, (end - c) / d];
    if ![ua, ub, va, vb].into_iter().all(f64::is_finite) || ua == ub || va == vb {
        return Err(bad(
            "the offset support cannot carry the original face chart",
        ));
    }
    if b < 0.0 {
        made.reverse(k, SurfParamType::U)?;
    }
    if d < 0.0 {
        made.reverse(k, SurfParamType::V)?;
    }
    if [a, b, c, d] != [0.0, 1.0, 0.0, 1.0] {
        let [u0, u1] = if b > 0.0 { [ua, ub] } else { [ub, ua] };
        let [v0, v1] = if d > 0.0 { [va, vb] } else { [vb, va] };
        made.reparameterize(k, &Extent2d::from_bounds(u0, v0, u1, v1))?;
    }
    if swapped {
        made.swap_uv(k)?;
    }
    Ok(made)
}

/// The knots across consecutive pieces' stations, as unique values and multiplicities:
/// each piece's stations, a shared one once, double inside and triple at the ends (one
/// piece's are [`Stations::knots`]).
fn joined_knots(pieces: &[Stations]) -> (Vec<f64>, Vec<usize>) {
    let knots: Vec<f64> = pieces
        .iter()
        .enumerate()
        .flat_map(|(i, st)| st.t.iter().copied().skip(usize::from(i > 0)))
        .collect();
    let n = knots.len();
    let mult = (0..n)
        .map(|i| if i == 0 || i + 1 == n { 3 } else { 2 })
        .collect();
    (knots, mult)
}

/// Stitches and orients the B-rep under the identities its faces were made with. When `exact_tol`
/// is `Some(t)`, matches edges strictly within `t` so turns near the tolerance boundary stay
/// separate and thin exposed walls in `(tol, 2 * tol]` are not collapsed; otherwise uses the
/// standard stitch.
fn stitch(
    k: &mut Kernel,
    b: &mut Brep,
    exact_tol: Option<f64>,
    split_edges_with_vertices: bool,
) -> Result<()> {
    use crate::query::brep::BrepIdentity;
    use crate::topology::brep::p5::{
        stitch_and_orient_exact_sweep_with, stitch_and_orient_with_identity, StitchAndOrientOptions,
    };
    let key_of: &dyn Fn(EntityRef) -> crate::geom::object::ObjectRef =
        &crate::topology::loopuse::notify_ref;
    let keys = |object| crate::topology::brep::p2::caller_cache_key(key_of, object);
    let identity = Some(BrepIdentity {
        keys: &keys,
        ..BrepIdentity::default()
    });
    match exact_tol {
        Some(tol) => stitch_and_orient_exact_sweep_with(
            k,
            b,
            identity,
            Some(tol),
            split_edges_with_vertices,
            false,
        ),
        None => stitch_and_orient_with_identity(k, b, &StitchAndOrientOptions::default(), identity),
    }
}

/// The common checks of both entry points; the unit axis.
/// The axis's unit direction: finite, with a usable length.
fn unit_axis(axis: Vec3) -> Result<Vec3> {
    if !(axis.x.is_finite() && axis.y.is_finite() && axis.z.is_finite()) {
        return Err(bad("axis is not finite"));
    }
    let n = (axis.x * axis.x + axis.y * axis.y + axis.z * axis.z).sqrt();
    if !(n > 1e-12) || !n.is_finite() {
        return Err(bad("axis has no usable length"));
    }
    Ok(Vec3::new(axis.x / n, axis.y / n, axis.z / n))
}

fn screw_of(origin: Point3, axis: Vec3, pitch: f64, turns: f64, tolerance: f64) -> Result<Screw> {
    let coord_ok =
        |v: Point3| v.x.abs() <= MAX_COORD && v.y.abs() <= MAX_COORD && v.z.abs() <= MAX_COORD;
    let in_range = coord_ok(origin)
        && pitch.is_finite()
        && pitch.abs() > 1e-6
        && pitch.abs() < MAX_COORD
        && turns.is_finite()
        && (1e-3..=MAX_TURNS).contains(&turns)
        && tolerance.is_finite()
        && (1e-6..1e3).contains(&tolerance);
    if !in_range {
        return Err(bad("origin, pitch, turns or tolerance out of range"));
    }
    Ok(Screw {
        o: origin,
        k: unit_axis(axis)?,
        e: Vec3::ZERO,
        pitch,
        total: TAU * turns,
        turns,
        angles: Vec::new(),
        offsets: Vec::new(),
    })
}

/// The screw sweep of `profile` (closed, planar, in a half-plane bounded by the axis
/// through `origin` along `axis`): `turns` (`0.001` to [`MAX_TURNS`]) turns right-handed
/// about the axis, rising `pitch` (signed, non-zero) per turn, capped at both ends. Each
/// wall is its profile curve turned exactly (rational quadratic arcs across the turns:
/// every point of it lies as far from the axis as its profile point) and lifted within
/// `tolerance` (`>= 1e-6`) of its true screw surface, end to end. A profile line
/// parallel to the axis sweeps an exact cylinder; then every wall comes in faces of
/// half a turn (a cylinder face cannot turn on itself). At most [`MAX_STATIONS`] spans.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an input out of range (as the fork's
/// `SMLIB_ERR_ARG`), a profile on the axis or too many spans; `SM_ERR` for a profile
/// curve that is not a 3D `SmBSplineCurve` or a result that is not a closed manifold
/// solid; those of the face construction and the stitch.
pub fn screw_sweep(
    k: &mut Kernel,
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    tolerance: f64,
) -> Result<Brep> {
    solid(screw_sweep_body(
        k, profile, origin, axis, pitch, turns, tolerance,
    )?)
}

/// [`screw_sweep`] up to the fork's `finish`: the stitched and oriented body, its cached
/// topology refreshed, without the check that it has faces and is a closed manifold
/// solid.
///
/// # Errors
///
/// Those of [`screw_sweep`] but the closed-solid check.
pub fn screw_sweep_body(
    k: &mut Kernel,
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    tolerance: f64,
) -> Result<Brep> {
    screw_sweep_with_body(
        k,
        profile,
        origin,
        axis,
        pitch,
        turns,
        None,
        tolerance,
        Walls::Pieces,
    )
}

/// [`screw_sweep`] with the section moved off the axis as it turns: a thread's groove
/// fading in or out over a runout, or a taper. At turn `t` (`0` to `turns`) every point
/// of the profile is first moved `offset(t)` away from the axis (negative: towards it)
/// within the profile's half-plane, then carried by the screw motion. `offset` is
/// piecewise linear through the `law` pairs `(turn, offset)` (1 to [`MAX_LAW`]), turns
/// strictly ascending within `[0, turns]`, and held at its first and last offsets
/// before and after them.
///
/// # Errors
///
/// Those of [`screw_sweep`]; [`SolidError::InvalidInput`] for a law out of range, a
/// profile not within one half-plane of the axis, or an offset that moves it onto the
/// axis.
pub fn screw_sweep_radial(
    k: &mut Kernel,
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    law: &[(f64, f64)],
    tolerance: f64,
) -> Result<Brep> {
    solid(screw_sweep_radial_body(
        k, profile, origin, axis, pitch, turns, law, tolerance,
    )?)
}

/// [`screw_sweep_radial`] up to the fork's `finish`, as [`screw_sweep_body`].
///
/// # Errors
///
/// Those of [`screw_sweep_radial`] but the closed-solid check.
pub fn screw_sweep_radial_body(
    k: &mut Kernel,
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    law: &[(f64, f64)],
    tolerance: f64,
) -> Result<Brep> {
    screw_sweep_with_body(
        k,
        profile,
        origin,
        axis,
        pitch,
        turns,
        Some(law),
        tolerance,
        Walls::Pieces,
    )
}

/// How a screw sweep lays its B-spline walls out in faces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Walls {
    /// A face per piece: the walls break wherever any wall does, at a radial law's
    /// angles and, when a profile line along the axis sweeps a cylinder, every half
    /// turn ([`screw_sweep`]'s faces).
    #[default]
    Pieces,
    /// A B-spline wall runs on as one face across the half turns, which only the
    /// cylinders need: it breaks at a radial law's angles only (where its tangent may
    /// turn). Its spans are the pieces' own, joined where they meet (nothing is refitted),
    /// so the wall is the same surface and the edges it shares with the cylinder pieces
    /// beside it are the same curves. A cylinder wall keeps its half-turn faces.
    Joined,
}

/// [`screw_sweep`] or, with a `law`, [`screw_sweep_radial`], its B-spline walls laid out
/// as `walls` says.
///
/// # Errors
///
/// Those of [`screw_sweep`], or of [`screw_sweep_radial`] with a `law`.
#[allow(clippy::too_many_arguments)]
pub fn screw_sweep_with(
    k: &mut Kernel,
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    law: Option<&[(f64, f64)]>,
    tolerance: f64,
    walls: Walls,
) -> Result<Brep> {
    solid(screw_sweep_with_body(
        k, profile, origin, axis, pitch, turns, law, tolerance, walls,
    )?)
}

/// [`screw_sweep_with`] up to the fork's `finish`, as [`screw_sweep_body`].
///
/// # Errors
///
/// Those of [`screw_sweep_with`] but the closed-solid check.
#[allow(clippy::too_many_arguments)]
pub fn screw_sweep_with_body(
    k: &mut Kernel,
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    law: Option<&[(f64, f64)]>,
    tolerance: f64,
    walls: Walls,
) -> Result<Brep> {
    screw_sweep_with_walls(
        k, profile, origin, axis, pitch, turns, law, tolerance, walls,
    )
    .map(|swept| swept.brep)
}

/// [`screw_sweep_with_body`] with the wall faces it made, each with the index of its profile
/// curve (see [`ScrewSweep`]).
///
/// # Errors
///
/// Those of [`screw_sweep_with_body`].
pub fn screw_sweep_with_walls(
    k: &mut Kernel,
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    law: Option<&[(f64, f64)]>,
    tolerance: f64,
    walls: Walls,
) -> Result<ScrewSweep> {
    let mut m = screw_of(origin, axis, pitch, turns, tolerance)?;
    let Some(law) = law else {
        return sweep(k, profile, &mut m, tolerance, walls);
    };
    if law.is_empty() || law.len() > MAX_LAW {
        return Err(bad("radial law size out of range"));
    }
    let mut prev: Option<f64> = None;
    for &(turn, offset) in law {
        if !(turn.is_finite() && offset.is_finite()) {
            return Err(bad("radial law is not finite"));
        }
        if !(0.0..=turns).contains(&turn)
            || prev.is_some_and(|p| !(turn > p))
            || !(offset.abs() < MAX_COORD)
        {
            return Err(bad("radial law out of range"));
        }
        prev = Some(turn);
    }
    for &(turn, offset) in law {
        m.angles.push(TAU * turn);
        m.offsets.push(offset);
    }
    sweep(k, profile, &mut m, tolerance, walls)
}

/// The first `i`-th item of a section's list; a position outside it is an error.
fn at<T>(items: &[T], i: usize) -> Result<&T> {
    items
        .get(i)
        .ok_or_else(|| bad("an index is outside the section"))
}

/// The farthest control point of `walls` from the axis (`o`, unit `k`): its distance, and its
/// offset from the axis (zero when every point is on it).
fn axis_reach(walls: &[Nurbs], o: Point3, k: Vec3) -> (f64, Vec3) {
    let mut reach = 0.0;
    let mut farthest = Vec3::ZERO;
    for w in walls {
        for &p in &w.points {
            let mut v = p - o;
            v -= k * v.dot(k);
            if v.length() > reach {
                reach = v.length();
                farthest = v;
            }
        }
    }
    (reach, farthest)
}

/// Whether the section's curves lie in one half-plane through the axis (through `origin` along
/// `axis`): the sweep's own test, every control point within `1e-9 (1 + reach)` of the
/// half-plane along the farthest point's direction. An error for a curve or axis the sweep refuses.
///
/// # Errors
/// [`SolidError::InvalidInput`] for an axis without a usable length, a curve the sweep cannot
/// read, a profile on the axis, or one that crosses the axis on a plane through it (the sweep
/// refuses it: its two sides' coils meet along the axis alone, #23808);
/// [`SweepFailure::AxisSideUndecided`] when the crossing search's bound runs out first.
pub fn holds_axis(profile: &[Curve], origin: Point3, axis: Vec3) -> Result<bool> {
    let dir = unit_axis(axis)?;
    let walls = profile.iter().map(nurbs_of).collect::<Result<Vec<_>>>()?;
    let (reach, farthest) = axis_reach(&walls, origin, dir);
    if !(reach > 1e-6) {
        return Err(bad("the profile lies on the axis"));
    }
    let e = farthest * (1.0 / reach);
    refuse_crossing(&walls, origin, dir, e, reach)?;
    Ok(plane_nearest(&walls, origin, dir, e, reach).is_some())
}

/// The most halvings of one Bézier piece of a profile curve [`refuse_crossing`] takes.
const CROSSING_HALVINGS: usize = 40;
/// The most Bézier pieces [`refuse_crossing`] looks at in all (a resource bound).
const CROSSING_PIECES: usize = 1 << 12;

/// Refuses a profile that crosses the axis on a plane through it (#23808, not the fork's): every
/// control point within [`holds_axis`]' bound, `1e-9 (1 + reach)`, of the plane through the axis
/// (`o`, unit `dir`) along `e`, and the curves reaching beyond that bound on both sides of the
/// axis. Each side sweeps a coil that reaches the axis, the two half a turn apart. A point of
/// the axis inside the section at the start has been carried only a little way round when the
/// section has risen past it, so square to the axis there the two coils are thin wedges on
/// opposite sides of it that meet at the axis alone: the sweep is pinched to a line along the
/// axis, which no closed manifold solid holds, at any pitch, turns or section. The port built
/// the walls regardless, a body whose volume could not be measured.
///
/// Each side is decided on the curves' Bézier pieces ([`reaches_past`]), never on control points
/// alone: a section whose control points cross the axis while its curves keep clear (an arc
/// bulging towards it) is not refused, and one that crosses between any points one might sample
/// is.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a profile that crosses the axis;
/// [`SweepFailure::AxisSideUndecided`] when the search's bound runs out first; the Bézier
/// decomposition's.
fn refuse_crossing(walls: &[Nurbs], o: Point3, dir: Vec3, e: Vec3, reach: f64) -> Result<()> {
    if crosses_axis(walls, o, dir, e, reach)? {
        return Err(bad(
            "the profile crosses the axis on a plane through it: each side of the axis sweeps a coil reaching the axis, and where the sweep starts and ends the two meet along the axis alone, so the result would not be a solid; keep the profile to one side of the axis (an edge on the axis is fine)",
        ));
    }
    Ok(())
}

/// A whole revolution must not turn both sides of an axial section into overlapping
/// sheets (#25645). Reuse the screw sweep's certified curve-side test, including for open
/// wires, on the part of each curve the revolution sweeps: its natural interval (the
/// primitive's `natural_interval`), which for every curve kind is its NURBS's own, since a
/// trim rebuilds the NURBS. The search reads only that interval in any case, so an arc whose
/// whole circle would cross the axis is decided on the arc alone.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a profile that crosses the axis or a curve the sweep
/// cannot read; [`SweepFailure::AxisSideUndecided`] when the search's bound runs out first.
pub(crate) fn refuse_overlapping_revolution(
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
) -> Result<()> {
    let dir = unit_axis(axis)?;
    let walls = profile
        .iter()
        .map(|c| {
            let mut w = nurbs_of(c)?;
            let ivl = c.natural_interval();
            w.active = Some((ivl.min(), ivl.max()));
            Ok(w)
        })
        .collect::<Result<Vec<_>>>()?;
    let (reach, farthest) = axis_reach(&walls, origin, dir);
    if reach > 1e-6 && crosses_axis(&walls, origin, dir, farthest * (1.0 / reach), reach)? {
        return Err(SolidError::invalid_input(
            "sweep::rotational",
            "the profile crosses the revolution axis: a full turn would overlap itself; keep the profile to one side of the axis (touching the axis is fine)",
        ));
    }
    Ok(())
}

/// Whether the curves `walls`, on the plane through the axis (`o`, unit `dir`) along `e`,
/// reach beyond `1e-9 (1 + reach)` on both sides of it ([`refuse_crossing`]). A curve off that
/// plane crosses nothing. Each side is proved or ruled out piece by piece ([`reaches_past`]);
/// one side ruled out on every curve decides "no" whatever the other, both proved decide
/// "yes", and anything else leaves a piece undecided, which is never taken as proof.
///
/// # Errors
/// [`SweepFailure::AxisSideUndecided`] when the search's [`CROSSING_PIECES`] run out before
/// the answer is decided; the Bézier decomposition's.
fn crosses_axis(walls: &[Nurbs], o: Point3, dir: Vec3, e: Vec3, reach: f64) -> Result<bool> {
    let bound = 1e-9 * (1.0 + reach);
    let n = dir.cross(e);
    if walls
        .iter()
        .flat_map(|w| &w.points)
        .any(|&p| !((p - o).dot(n).abs() <= bound))
    {
        return Ok(false);
    }
    let mut budget = CROSSING_PIECES;
    let (mut near, mut far) = (Reach::No, Reach::No);
    for w in walls {
        if near != Reach::Yes {
            near = near.or(reaches_past(w, o, e * -1.0, bound, &mut budget)?);
        }
        if far != Reach::Yes {
            far = far.or(reaches_past(w, o, e, bound, &mut budget)?);
        }
    }
    match (near, far) {
        (Reach::No, _) | (_, Reach::No) => Ok(false),
        (Reach::Yes, Reach::Yes) => Ok(true),
        _ => Err(SolidError::sweep(
            OP,
            SweepFailure::AxisSideUndecided {
                pieces: CROSSING_PIECES,
            },
        )),
    }
}

/// What [`reaches_past`] decided for a curve's side of the axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// A piece reaches past the bound (proved).
    Yes,
    /// No piece reaches past the bound beyond its rounding (proved).
    No,
    /// Neither: the search's piece bound ran out with a piece undecided.
    Undecided,
}

impl Reach {
    /// The side over two curves: proved past by either, ruled out only by both.
    fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Yes, _) | (_, Self::Yes) => Self::Yes,
            (Self::No, Self::No) => Self::No,
            _ => Self::Undecided,
        }
    }
}

/// Whether the curve `w` reaches more than `bound` past the axis's point `o` along the unit `e`.
/// On each Bézier piece of `w` (its knots inserted to full multiplicity, `decompose_bez`) the
/// distance along `e` past the bound is `h / W`, with `h = e . (X - o W) - bound W` over the
/// homogeneous coefficients `(X, W)`, `W > 0`: `h` is a polynomial whose Bernstein coefficients
/// enclose it (the convex hull). A piece whose end coefficient (a value of `h`) exceeds the
/// rounding `err` proves the reach; one whose coefficients are all at most `err` has none
/// beyond its rounding; any other is halved (de Casteljau, whose coefficients close on `h`).
/// A piece halved [`CROSSING_HALVINGS`] times is `2^-40` of its span wide, so its coefficients
/// are within `2^-80` of its second difference of its values, its ends among them at most
/// `err`: it has no reach beyond the rounding. A piece still undecided when the shared
/// `budget` of [`CROSSING_PIECES`] halvings is spent leaves the answer [`Reach::Undecided`],
/// unless another piece proves the reach. With `w.active` the pieces are first cut to that
/// interval (the two splits' rounding is charged, `8 (p + 1)` more; their ends are within
/// an ulp of the interval's); pieces outside it are dropped. `err` charges
/// `gamma_(16 p + 2 CROSSING_HALVINGS + 8)` of the largest coefficient's terms: the knot
/// insertion, the products and each halving's averaging.
fn reaches_past(w: &Nurbs, o: Point3, e: Vec3, bound: f64, budget: &mut usize) -> Result<Reach> {
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{gamma, CPoint};
    let mut net = Vec::new();
    for (i, p) in w.points.iter().enumerate() {
        let wt = w.weights.get(i).copied().unwrap_or(1.0);
        if !(wt > 0.0) {
            return Err(bad("a profile weight is not positive"));
        }
        net.push(CPoint {
            x: p.x * wt,
            y: p.y * wt,
            z: p.z * wt,
            w: wt,
        });
    }
    let knots: Vec<f64> = w
        .unique
        .iter()
        .zip(&w.mult)
        .flat_map(|(&u, &m)| std::iter::repeat_n(u, m))
        .collect();
    let eo = e.dot(o - Point3::ZERO);
    let terms = |c: &CPoint| c.x.abs() + c.y.abs() + c.z.abs() + (eo.abs() + bound) * c.w;
    let size = net.iter().map(terms).fold(0.0, max2);
    let beziers = NurbCurve::new(net, w.degree, knots)?.decompose_bez()?;
    // Each Bézier piece of a clamped curve spans the next two unique knots (all of positive
    // length). A curve whose pieces do not pair up so is read whole, the NURBS the screw sweep
    // reads, which its natural interval spans.
    let spans: Vec<(f64, f64)> = w
        .unique
        .iter()
        .zip(w.unique.iter().skip(1))
        .map(|(&a, &b)| (a, b))
        .collect();
    let active = w.active.filter(|_| spans.len() == beziers.len());
    let cut = if active.is_some() {
        8 * (w.degree + 1)
    } else {
        0
    };
    let err = gamma(16 * w.degree + 2 * CROSSING_HALVINGS + 8 + cut) * size;
    let mut pieces: Vec<(Vec<f64>, usize)> = Vec::new();
    for (i, piece) in beziers.iter().enumerate() {
        let h: Vec<f64> = piece
            .cpts()
            .iter()
            .map(|c| e.x * c.x + e.y * c.y + e.z * c.z - (eo + bound) * c.w)
            .collect();
        let h = match (active, spans.get(i)) {
            (Some((lo, hi)), Some(&(a, b))) => match clip(h, a, b, lo, hi) {
                Some(h) => h,
                None => continue,
            },
            _ => h,
        };
        pieces.push((h, 0));
    }
    let mut undecided = false;
    while let Some((h, halvings)) = pieces.pop() {
        let (Some(&first), Some(&last)) = (h.first(), h.last()) else {
            continue;
        };
        if first > err || last > err {
            return Ok(Reach::Yes);
        }
        if h.iter().all(|&c| c <= err) || halvings >= CROSSING_HALVINGS {
            continue;
        }
        if *budget == 0 {
            undecided = true;
            continue;
        }
        *budget -= 1;
        let (left, right) = split(&h, 0.5);
        pieces.push((left, halvings + 1));
        pieces.push((right, halvings + 1));
    }
    Ok(if undecided {
        Reach::Undecided
    } else {
        Reach::No
    })
}

/// The Bernstein coefficients `h` of a piece spanning `[a, b]` cut to `[lo, hi]`: `None`
/// when the two meet in no more than a point, the piece itself when it lies inside.
fn clip(h: Vec<f64>, a: f64, b: f64, lo: f64, hi: f64) -> Option<Vec<f64>> {
    if !(b > lo && a < hi && b > a) {
        return None;
    }
    let mut h = h;
    let (mut from, to) = (a, b);
    if lo > a {
        let (_, right) = split(&h, (lo - a) / (b - a));
        h = right;
        from = lo;
    }
    if hi < to {
        let (left, _) = split(&h, (hi - from) / (to - from));
        h = left;
    }
    Some(h)
}

/// The Bernstein coefficients `c` of a polynomial on `[0, 1]` split at `t` (de Casteljau):
/// those of its two parts, each on `[0, 1]`. At `t = 1/2` each average is `(a + b) / 2`
/// rounded once.
fn split(c: &[f64], t: f64) -> (Vec<f64>, Vec<f64>) {
    let mut row = c.to_vec();
    let mut left = Vec::new();
    let mut right = Vec::new();
    while let Some(&head) = row.first() {
        left.push(head);
        if let Some(&tail) = row.last() {
            right.push(tail);
        }
        row = row
            .iter()
            .zip(row.iter().skip(1))
            .map(|(a, b)| (1.0 - t) * a + t * b)
            .collect();
    }
    right.reverse();
    (left, right)
}

/// Whether the wall `w` lies on the axis: every control point's distance from it no more than
/// the rounding of its coordinates and the origin's, `16 eps (|p| + |o|)` (a point placed on the
/// axis, `o + t k`, is off it by a few ulps of those). With no radial law such a profile curve
/// sweeps only a stretch of the axis, no face: the walls and caps on either side of it meet along
/// the axis, and the stitch splits their edges there where the others' end (#23809). A curve
/// any further off sweeps a wall of its own, however near.
fn on_axis(w: &Nurbs, o: Point3, k: Vec3) -> bool {
    let at_o = (o - Point3::ZERO).length();
    w.points.iter().all(|&p| {
        let mut v = p - o;
        v -= k * v.dot(k);
        v.length() <= 16.0 * f64::EPSILON * ((p - Point3::ZERO).length() + at_o)
    })
}

/// The plane's nearest point to the axis along `e`, when every control point of `walls` lies
/// in the half-plane through the axis along `e` (`None` otherwise). The bound is [`holds_axis`]'s.
fn plane_nearest(walls: &[Nurbs], o: Point3, k: Vec3, e: Vec3, reach: f64) -> Option<f64> {
    let mut nearest = reach;
    for w in walls {
        for &p in &w.points {
            let mut v = p - o;
            v -= k * v.dot(k);
            let along = v.dot(e);
            if !((v - e * along).length() <= 1e-9 * (1.0 + reach) && along >= -1e-9 * (1.0 + reach))
            {
                return None;
            }
            nearest = min2(nearest, along);
        }
    }
    Some(nearest)
}

/// The widest span width whose rational lift keeps within `tolerance` for a screw of `rise`
/// (the pitch over a turn): an eighth of a turn at most, narrowed until the lift error fits.
fn span_width(rise: f64, tolerance: f64) -> Result<f64> {
    let mut h = min2(TAU / 8.0, det::cbrt(tolerance / (0.008 * rise)));
    let mut shrink = 0;
    while rise * lift_error(0.5 * h) > tolerance {
        h *= 0.99;
        shrink += 1;
        if shrink > MAX_SHRINK {
            return Err(bad("no span width meets the tolerance"));
        }
    }
    Ok(h)
}

/// The B-spline wall one profile curve sweeps over the consecutive pieces `group`, as a face
/// of `brep`, its definition the screw motion over the curve.
fn wall_face(
    k: &mut Kernel,
    brep: &mut Brep,
    m: &Screw,
    wall: &Nurbs,
    curve: &BSplineCurve,
    group: &[Stations],
    motion: &ScrewMotion,
) -> Result<FaceId> {
    let net = screw_wall(m, wall, group)?;
    let domain: Extent2d = net.natural_uv_domain();
    let (stations, _) = joined_knots(group);
    let halves: Vec<f64> = group
        .iter()
        .flat_map(|st| std::iter::repeat_n(st.half, st.spans()))
        .collect();
    let mut surface = Surface::from(net);
    surface.set_sweep_definition(ProceduralSweep::create(
        curve,
        motion.clone(),
        &stations,
        &halves,
    )?);
    with_face_env(k, brep, |k, brep, fenv| {
        p8::create_face_from_surface(k, brep, Some(surface), &domain, fenv)
    })
}

/// The stretch `[from, to]` of a profile curve's B-spline form `form`, as a curve of its own.
/// The whole curve is the form itself; any other stretch must come out of the trim at its
/// own ends, or it is an error.
fn arc_curve(k: &Kernel, form: &Curve, from: f64, to: f64) -> Result<Curve> {
    let natural = form.natural_interval();
    let slack = 4.0 * f64::EPSILON * (1.0 + natural.max().abs() + natural.min().abs());
    let mut sub = form
        .copy(k)
        .map_err(|cause| profile_step_failed(ProfileCurveStep::Copy, cause))?;
    if (from - natural.min()).abs() <= slack && (to - natural.max()).abs() <= slack {
        return Ok(sub);
    }
    let mut interval = Extent1d::from_min_max(from, to);
    sub.trim(k, &mut interval, TrimMode::Silent)?;
    if (interval.min() - from).abs() > slack || (interval.max() - to).abs() > slack {
        return Err(bad("trimming a profile stretch moved its ends"));
    }
    Ok(sub)
}

/// The profile stretch `base` moved `shift` along the axis `axis`: the section of turn `n` is the
/// first turn's section moved `n` pitches, since a whole turn of the motion is the identity.
fn moved_copy(k: &Kernel, base: &Curve, shift: f64, axis: Vec3) -> Result<Curve> {
    let mut moved = base
        .copy(k)
        .map_err(|cause| profile_step_failed(ProfileCurveStep::Copy, cause))?;
    let placement = Axis2Placement::new(Point3::ZERO + axis * shift, Vec3::X, Vec3::Y);
    moved
        .transform(k, &placement, None)
        .map_err(|cause| profile_step_failed(ProfileCurveStep::Place, cause))?;
    Ok(moved)
}

/// The faces of a sweep whose turns meet (see `overlap`). Each slab lies within one turn: the
/// breaks of one turn are the same in every turn (a whole turn is the identity), so the slabs of
/// turn `n` are the slabs of the first turn with the profile moved `n` pitches along the axis.
/// Slabs a whole number of turns apart therefore share their helix edges as the same curve over
/// the same interval, which the stitch keeps as exact trims. Each exposed arc is one face (a
/// cylinder piece for an axial arc). The caps are the arcs that bound the union at each end.
/// Returns each wall face with the index of the profile curve its arc comes from.
#[allow(clippy::too_many_arguments)]
fn sweep_meeting_turns(
    k: &mut Kernel,
    m: &Screw,
    curves: &[BSplineCurve],
    radius: &[f64],
    axial: &[bool],
    section: &overlap::Section,
    reach: f64,
    tol_b: f64,
    tolerance: f64,
    motion: &ScrewMotion,
    brep: &mut Brep,
) -> Result<Vec<(FaceId, usize)>> {
    let total = m.total;
    let eps = 4.0 * f64::EPSILON * total;
    // The turns the sweep makes whole, and the part of the last turn it makes (`frac`, in [0, TAU)).
    let whole = m.turns.floor() as usize;
    let last = whole as f64 * TAU;
    let frac = total - last;
    // The breaks within one turn: the cap half-plane of the last part turn, and the half turns
    // of the cylinders.
    let mut breaks = vec![0.0, TAU];
    if frac > eps && frac < TAU - eps {
        breaks.push(frac);
    }
    // A half turn within a sliver of `frac` is the same break: the cylinders stop at `frac`.
    if radius.iter().any(|&r| r > 0.0) && (0.5 * TAU - frac).abs() * reach > tol_b {
        breaks.push(0.5 * TAU);
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|later, kept| (*later - *kept).abs() <= eps);
    let h = span_width(m.pitch.abs() / TAU, tolerance)?;
    let mut intervals: Vec<(f64, f64, Stations)> = Vec::new();
    let mut spans_per_turn = 0.0;
    for pair in breaks.windows(2) {
        let [b0, b1] = *pair else {
            continue;
        };
        if (b1 - b0) * reach <= tol_b {
            return Err(bad(
                "the turns meet and the last turn ends within the tolerance of a whole turn: give a whole number of turns or a clearly different one",
            ));
        }
        let count = ((b1 - b0) / h).ceil();
        spans_per_turn += count;
        intervals.push((b0, b1, Stations::new(b0, b1, count as usize)));
    }
    // The spans of every turn: the whole turns, then the intervals up to `frac` of the last.
    let partial: f64 = intervals
        .iter()
        .filter(|(_, b1, _)| *b1 <= frac + eps)
        .map(|(_, _, st)| st.spans() as f64)
        .sum();
    let spans = whole as f64 * spans_per_turn + if frac > eps { partial } else { 0.0 };
    if !(spans <= MAX_STATIONS) {
        return Err(bad(
            "too many turns for the tolerance: more spans than a screw sweep takes",
        ));
    }
    let arcs = section.arcs();
    let mut subs: Vec<Curve> = Vec::new();
    for arc in arcs {
        let form = Curve::from(at(curves, arc.curve)?.clone());
        subs.push(arc_curve(k, &form, arc.from, arc.to)?);
    }
    let mut walls = Vec::new();
    let mut checked: Vec<(usize, usize)> = Vec::new();
    for n in 0..=whole {
        let shift = n as f64 * m.pitch;
        for (b0, b1, st) in &intervals {
            // the last turn stops at its own part
            if n == whole && (*b1 > frac + eps || frac <= eps) {
                continue;
            }
            let mid = n as f64 * TAU + 0.5 * (b0 + b1);
            let earlier = (mid / TAU).floor() as usize;
            let later = ((total - mid) / TAU).floor() as usize;
            if !checked.contains(&(earlier, later)) {
                section.closes(earlier, later)?;
                checked.push((earlier, later));
            }
            for (a, arc) in arcs.iter().enumerate() {
                if !section.exposed(a, earlier, later)? || *at(axial, arc.curve)? {
                    continue;
                }
                k.check_cancelled(OP)?;
                let r = *at(radius, arc.curve)?;
                let piece = moved_copy(k, at(&subs, a)?, shift, m.k)?;
                let face = if r > 0.0 {
                    let ends = piece.ends(k)?;
                    cylinder_piece(k, brep, m, ends.start, ends.end, r, st)?
                } else {
                    let bs = bspline_of(&piece)?;
                    let nurbs = nurbs_of(&piece)?;
                    wall_face(k, brep, m, &nurbs, &bs, std::slice::from_ref(st), motion)?
                };
                walls.push((face, arc.curve));
            }
        }
    }
    // The caps: the start cap is the first turn's section, and the end cap is the section of the
    // last part turn, moved as its own turn is: `m.placement(frac)` after the `whole` pitches.
    for (start, sheet, angle) in [(true, 0, 0.0), (false, whole, frac)] {
        let placement = m.placement(angle);
        let mut cap = Vec::new();
        for (a, n) in section.cap(start, whole)? {
            let shift = (sheet as i64 + n) as f64 * m.pitch;
            let mut copy = moved_copy(k, at(&subs, a)?, shift, m.k)?;
            copy.transform(k, &placement, None)
                .map_err(|cause| profile_step_failed(ProfileCurveStep::Place, cause))?;
            cap.push(copy);
        }
        with_face_env(k, brep, |k, brep, fenv| {
            let tol = brep.tolerance();
            let region = brep.infinite_region();
            p8::create_planar_faces_with_3d_curves(k, brep, region, &cap, tol, fenv)
        })?;
    }
    Ok(walls)
}

/// The faces of a sweep whose turns do not meet: each profile curve's wall in pieces (one per
/// piece of [`sweep`]'s breaks, joined across the half turns when `walls_layout` says so), and
/// the caps, the whole profile at each end.
#[allow(clippy::too_many_arguments)]
fn sweep_pieces(
    k: &mut Kernel,
    profile: &[Curve],
    m: &Screw,
    walls: &[Nurbs],
    curves: &[BSplineCurve],
    radius: &[f64],
    axial: &[bool],
    motion: &ScrewMotion,
    walls_layout: Walls,
    tolerance: f64,
    brep: &mut Brep,
) -> Result<Vec<(FaceId, usize)>> {
    // Walls of lines parallel to the axis are exact cylinders, which cannot turn on
    // themselves: then every wall comes in pieces of half a turn (the last one up to an
    // eighth longer), each its own face, so the walls on both sides of an edge share
    // its vertices.
    let cylinders = radius.iter().any(|&r| r > 0.0);
    // The offset changes slope only at its own angles: they bound pieces too, and a
    // half turn within a sixteenth of a turn of one is left out.
    let total = m.total;
    let mut breaks = vec![0.0];
    for &a in &m.angles {
        if a > 0.0 && a < total {
            breaks.push(a);
        }
    }
    let mut half = 0.5 * TAU;
    while cylinders && half < total - TAU / 16.0 {
        let near = m.angles.iter().any(|&a| (a - half).abs() < TAU / 16.0);
        if !near {
            breaks.push(half);
        }
        half += 0.5 * TAU;
    }
    breaks.push(total);
    breaks.sort_by(f64::total_cmp);
    let rise = m.pitch.abs() / TAU;
    let h = span_width(rise, tolerance)?;
    let mut pieces = Vec::new();
    let mut spans = 0.0;
    for pair in breaks.windows(2) {
        let [b0, b1] = *pair else {
            continue;
        };
        // Where the offset changes, its spans are narrower still.
        let rate = (m.offset(b1) - m.offset(b0)).abs() / (b1 - b0);
        let mut piece = h;
        while rise * lift_error(0.5 * piece) + rate * piece * offset_error(0.5 * piece) > tolerance
            && piece > 1e-4
        {
            piece *= 0.99;
        }
        let n = ((b1 - b0) / piece).ceil();
        spans += n;
        if !(spans <= MAX_STATIONS) {
            return Err(bad(
                "too many turns for the tolerance: more spans than a screw sweep takes",
            ));
        }
        pieces.push(Stations::new(b0, b1, n as usize));
    }
    // Joined walls run on across the pieces' breaks that are only half turns (the
    // cylinders' seams); a law's angle, where the wall's tangent may turn, still ends a
    // face. A cylinder wall keeps its half-turn faces either way.
    let joined = walls_layout == Walls::Joined;
    let mut faces = Vec::new();
    for group in pieces.chunk_by(|a, _| joined && !m.angles.contains(&a.end)) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let (t0, t1) = (first.start, last.end);
        for (c, ((((wall, curve), nurbs), &r), &on)) in walls
            .iter()
            .zip(profile)
            .zip(curves)
            .zip(radius)
            .zip(axial)
            .enumerate()
        {
            // A long thread is thousands of faces: a cancelled call stops between them.
            k.check_cancelled(OP)?;
            if on {
                continue;
            }
            if r > 0.0 && m.offset(t0) == m.offset(t1) {
                let ends = curve.ends(k)?;
                for st in group {
                    k.check_cancelled(OP)?;
                    let offset_at = r + m.offset(st.start);
                    let face = cylinder_piece(k, brep, m, ends.start, ends.end, offset_at, st)?;
                    faces.push((face, c));
                }
                continue;
            }
            let face = wall_face(k, brep, m, wall, nurbs, group, motion)?;
            faces.push((face, c));
        }
    }
    // The caps: the profile where the motion starts and where it ends, placed exactly.
    for a in [0.0, total] {
        let placement = m.placement(a);
        let mut cap = Vec::new();
        for src in profile {
            let mut copy = src
                .copy(k)
                .map_err(|cause| profile_step_failed(ProfileCurveStep::Copy, cause))?;
            copy.transform(k, &placement, None)
                .map_err(|cause| profile_step_failed(ProfileCurveStep::Place, cause))?;
            cap.push(copy);
        }
        with_face_env(k, brep, |k, brep, fenv| {
            let tol = brep.tolerance();
            let region = brep.infinite_region();
            p8::create_planar_faces_with_3d_curves(k, brep, region, &cap, tol, fenv)
        })?;
    }
    Ok(faces)
}

/// A closed circular section square to the axis has a free seam. If its original
/// corner is flat under the surface validity check, put it on the
/// tangential side of the circle: its profile tangent is radial relative to the centre,
/// transverse to the screw velocity. At the radial extrema the angle is only atan(pitch / TAU r),
/// which can fail the surface corner check even though the wall is regular.
/// Rephase before constructing caps, nets and definitions so they share the seam.
fn section_seam(k: &Kernel, profile: &[Curve], m: &Screw) -> Result<Vec<Curve>> {
    let mut section = profile.to_vec();
    let [curve] = profile else {
        return Ok(section);
    };
    let spline = bspline_of(curve)?;
    if spline.degree()? != 2 || !curve.is_closed(k, &curve.natural_interval(), 0.0)? {
        return Ok(section);
    }
    // Control data chooses which sections benefit from a seam rotation. The
    // original poles are retained even within the recognition rounding band.
    let (points, weights) = spline.control_polygon()?;
    let (_, multiplicities) = spline.knots(None)?;
    if points.len() < 5
        || points.len() % 2 != 1
        || weights.len() != points.len()
        || multiplicities.first() != Some(&3)
        || multiplicities.last() != Some(&3)
        || multiplicities
            .iter()
            .skip(1)
            .take(multiplicities.len().saturating_sub(2))
            .any(|&n| n != 2)
        || points
            .iter()
            .any(|p| !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite())
        || weights.iter().any(|w| !w.is_finite())
    {
        return Ok(section);
    }
    let (Some(&a), Some(&b), Some(&c)) = (points.first(), points.get(2), points.get(4)) else {
        return Ok(section);
    };
    let u = b - a;
    let v = c - a;
    let n = u.cross(v);
    let n2 = n.dot(n);
    if !(n2 > 0.0 && n2.is_finite()) {
        return Ok(section);
    }
    let centre = a + (n.cross(u) * v.dot(v) + v.cross(n) * u.dot(u)) * (0.5 / n2);
    let radius = (a - centre).length();
    if !(radius > 0.0 && radius.is_finite()) {
        return Ok(section);
    }
    let normal = n * (1.0 / n.length());
    let tol = crate::math::EFF_ZERO;
    // Lengths carry the rounding of the coordinates they come from: scale by the
    // section's own size and position, so a far or large circle still certifies.
    let length_tol = tol * (1.0 + radius + centre.length());
    let mut angle = 0.0;
    for (p, w) in points
        .windows(3)
        .step_by(2)
        .zip(weights.windows(3).step_by(2))
    {
        let ([a, b, c], [wa, wb, wc]) = (p, w) else {
            return Ok(section);
        };
        let u = *a - centre;
        let v = *c - centre;
        let cos2 = (1.0 + u.dot(v) / (radius * radius)) * 0.5;
        // Rational quadratic arc: endpoint weights agree, middle weight is
        // cos(half-angle), and its pole is the intersection of endpoint tangents.
        let sine = u.cross(v).dot(normal);
        if !(cos2 > 0.0 && sine > 0.0 && *wa > 0.0 && *wb > 0.0 && *wc > 0.0)
            || (wc / wa - 1.0).abs() > tol
            || (wb / wa - cos2.sqrt()).abs() > tol
            || (u.length() - radius).abs() > length_tol
            || (v.length() - radius).abs() > length_tol
            || u.dot(normal).abs() > length_tol
            || v.dot(normal).abs() > length_tol
            || (*b - (centre + (u + v) * (0.5 / cos2))).length() > length_tol / cos2
        {
            return Ok(section);
        }
        angle += det::atan2(sine, u.dot(v));
    }
    if (angle - TAU).abs() > tol {
        return Ok(section);
    }
    // Exact parallelism only: no new angular tolerance or change of plane.
    if !crate::surface::procedural_sweep::section_plane_is_square_to_axis(n, m.k) {
        return Ok(section);
    }
    let offset = centre - m.o;
    let radial = offset - m.k * offset.dot(m.k);
    let reach = radial.length();
    if !(reach > 0.0) {
        return Ok(section);
    }
    // A radial law has a different velocity. Leave its chart alone here.
    if !m.offsets.is_empty() {
        return Ok(section);
    }
    // At the seam the quadratic's first pole gives the profile tangent. The
    // other surface derivative is the screw velocity per radian. Use the same
    // angular criterion as Surface's flat-corner validity check; a regular
    // original corner keeps its parameterisation (and its Boolean contacts).
    let Some(&pole) = points.get(1) else {
        return Ok(section);
    };
    let tangent = pole - a;
    let velocity = m.k.cross(a - m.o) + m.k * (m.pitch / TAU);
    if !tangent.is_parallel_to(velocity, crate::geom::tol::ANG_TOL_DEG) {
        return Ok(section);
    }
    let x = normal.cross(radial * (1.0 / reach));
    // Rotate whole Bezier spans, including their original homogeneous poles and
    // knot widths. Recognition only chooses a seam; it never defines the shape.
    let (knots, _) = spline.knots(None)?;
    let spans = points.len().saturating_sub(1) / 2;
    if knots.len() != spans + 1 || points.first() != points.last() {
        return Ok(section);
    }
    let mut start = 0;
    let mut best = f64::NEG_INFINITY;
    for (i, p) in points.iter().step_by(2).take(spans).enumerate() {
        let score = (*p - centre).dot(x);
        if score > best {
            best = score;
            start = i;
        }
    }
    let poles = spline.control_points()?;
    let mut rotated = Vec::new();
    let mut widths = Vec::new();
    for i in (start..spans).chain(0..start) {
        if let (Some(a), Some(b), Some(lo), Some(hi)) = (
            poles.get(2 * i),
            poles.get(2 * i + 1),
            knots.get(i),
            knots.get(i + 1),
        ) {
            rotated.push(*a);
            rotated.push(*b);
            widths.push(hi - lo);
        }
    }
    let Some(first) = rotated.first().copied() else {
        return Ok(section);
    };
    rotated.push(first);
    let mut u = vec![0.0; 3];
    let mut t = 0.0;
    for (i, width) in widths.iter().enumerate() {
        t += width;
        u.extend(core::iter::repeat_n(t, if i + 1 == spans { 3 } else { 2 }));
    }
    let rebased = BSplineCurve::from_data(
        3,
        rotated.len().saturating_sub(1),
        u.len().saturating_sub(1),
        2,
        &rotated,
        &u,
    )?;
    section = vec![Curve::from(rebased)];
    Ok(section)
}

/// The profile with each spline that has a straight side along the axis cut into its pieces
/// between knots of full multiplicity, and each curve's index in `profile` (#37418, not the
/// fork's). Such a side is a wall of its own on a cylinder, as a profile line draws it: left in
/// one wall with the curved rest, the wall lies on a rod's cylinder over a strip only, which the
/// intersection does not find, so a join or a cut left the coil out. The side becomes a line;
/// every other piece keeps its own control points.
fn split_axial_sides(
    k: &Kernel,
    profile: Vec<Curve>,
    m: &Screw,
    tolerance: f64,
) -> Result<(Vec<Curve>, Vec<usize>)> {
    let mut curves = Vec::new();
    let mut sources = Vec::new();
    for (source, curve) in profile.into_iter().enumerate() {
        if let Some(pieces) = axial_side_pieces(k, &curve, m, tolerance)? {
            sources.extend(std::iter::repeat_n(source, pieces.len()));
            curves.extend(pieces);
        } else {
            sources.push(source);
            curves.push(curve);
        }
    }
    Ok((curves, sources))
}

/// `curve`'s pieces between its knots of full multiplicity (where it may turn a corner), its
/// straight sides along the axis as lines; `None` for a curve that is not a spline of several
/// such pieces, has no such side, or has a piece no longer than `tolerance`.
fn axial_side_pieces(
    k: &Kernel,
    curve: &Curve,
    m: &Screw,
    tolerance: f64,
) -> Result<Option<Vec<Curve>>> {
    if !matches!(curve.kind(), CurveKind::BSpline(_)) {
        return Ok(None);
    }
    let spline = bspline_of(curve)?;
    let degree = spline.degree()?;
    let (knots, multiplicities) = spline.knots(None)?;
    let interval = curve.natural_interval();
    let mut breaks = vec![interval.min()];
    breaks.extend(
        knots
            .iter()
            .zip(&multiplicities)
            .filter(|&(&t, &n)| n >= degree && t > interval.min() && t < interval.max())
            .map(|(&t, _)| t),
    );
    if breaks.len() < 2 {
        return Ok(None);
    }
    breaks.push(interval.max());
    let mut pieces = Vec::new();
    let mut found = false;
    for pair in breaks.windows(2) {
        let [from, to] = *pair else {
            continue;
        };
        let piece = arc_curve(k, curve, from, to)?;
        let nurbs = nurbs_of(&piece)?;
        let Some(&start) = nurbs.points.first() else {
            return Ok(None);
        };
        if !nurbs
            .points
            .iter()
            .any(|&p| (p - start).length() > tolerance)
        {
            return Ok(None);
        }
        match axial_side(k, &nurbs, m, tolerance)? {
            Some(line) => {
                found = true;
                pieces.push(line);
            }
            None => pieces.push(piece),
        }
    }
    Ok(found.then_some(pieces))
}

/// The line `piece` runs along when it is straight and sweeps a cylinder ([`axial_radius`]):
/// every control point within a thousandth of `tolerance` of the segment between its ends, none
/// behind the one before it, and every weight above zero.
fn axial_side(k: &Kernel, piece: &Nurbs, m: &Screw, tolerance: f64) -> Result<Option<Curve>> {
    let (Some(&a), Some(&b)) = (piece.points.first(), piece.points.last()) else {
        return Ok(None);
    };
    let along = b - a;
    let length2 = along.dot(along);
    if !(length2 > tolerance * tolerance) || piece.weights.iter().any(|&w| !(w > 0.0)) {
        return Ok(None);
    }
    let mut last = 0.0;
    for &p in &piece.points {
        let t = (p - a).dot(along) / length2;
        if !(t >= last && t <= 1.0 && (p - a - along * t).length() <= 1e-3 * tolerance) {
            return Ok(None);
        }
        last = t;
    }
    let line = Curve::from(Line::create_line_segment(3, a, b, None)?);
    Ok((axial_radius(k, m, &line, tolerance)? > 0.0).then_some(line))
}

/// `screw_sweep` of the fork: both entry points, the motion `m` set but for its radial
/// direction. Where the turns of the section meet ([`overlap`]), the union is built by
/// [`sweep_meeting_turns`]; otherwise each wall is built as it always was.
fn sweep(
    k: &mut Kernel,
    profile: &[Curve],
    m: &mut Screw,
    tolerance: f64,
    walls_layout: Walls,
) -> Result<ScrewSweep> {
    if profile.is_empty() {
        return Err(bad("empty profile"));
    }
    let section = section_seam(k, profile, m)?;
    let (section, sources) = split_axial_sides(k, section, m, tolerance)?;
    let profile = section.as_slice();
    // Each profile curve's wall is built from the motion itself (Stations, screw_wall):
    // turned exactly, lifted within |pitch| / (2 pi) * lift_error(h) of the screw
    // surface, the spans h no wider than that keeps within `tolerance`, nor than an
    // eighth of a turn.
    let walls = profile.iter().map(nurbs_of).collect::<Result<Vec<_>>>()?;
    let (reach, farthest) = axis_reach(&walls, m.o, m.k);
    if !(reach > 1e-6) {
        return Err(bad("the profile lies on the axis"));
    }
    refuse_crossing(&walls, m.o, m.k, farthest * (1.0 / reach), reach)?;
    // An offset moves the profile within its half-plane: every control point must lie
    // in the one the farthest of them spans with the axis, and stay off the axis moved.
    if !m.offsets.is_empty() {
        m.e = farthest * (1.0 / reach);
        let nearest = plane_nearest(&walls, m.o, m.k, m.e, reach)
            .ok_or_else(|| bad("the profile is not within one half-plane of the axis"))?;
        for &d in &m.offsets {
            if !(nearest + d > 1e-6) {
                return Err(bad("an offset moves the profile onto the axis"));
            }
        }
    }
    let mut radius = Vec::new();
    for curve in profile {
        radius.push(axial_radius(k, m, curve, tolerance)?);
    }
    // A radial law moves the whole profile off the axis (the check above), so a curve on the
    // axis sweeps a wall then.
    let axial: Vec<bool> = walls
        .iter()
        .map(|w| m.offsets.is_empty() && on_axis(w, m.o, m.k))
        .collect();
    let mut brep = crate::topology::brep::p3::new_brep(
        k,
        crate::geom::tol::USE_DEFAULT,
        crate::geom::tol::USE_DEFAULT,
    )?;
    let tol_b = brep.tolerance();
    // The walls' definition: the motion, and each profile curve as the NURBS its wall
    // runs on across.
    let law = if m.offsets.is_empty() {
        None
    } else {
        Some(RadialLaw::new(m.e, m.angles.clone(), m.offsets.clone())?)
    };
    let motion = ScrewMotion::new(m.o, m.k, m.pitch, law)?;
    let curves = profile.iter().map(bspline_of).collect::<Result<Vec<_>>>()?;
    // The section's turns meet only with no radial law, in one half-plane of the axis.
    let meeting = if m.offsets.is_empty() {
        let e = farthest * (1.0 / reach);
        if plane_nearest(&walls, m.o, m.k, e, reach).is_some() {
            overlap::arrange(k, profile, m.o, m.k, e, m.pitch, m.turns, tol_b)?
        } else {
            None
        }
    } else {
        overlap::arrange(k, profile, m.o, m.k, m.e, m.pitch, m.turns, tol_b)?
    };
    // Turns that overlap share stretches of wall. Where the sweep makes fewer turns than the
    // section's height spans, those stretches are cut at different points, and the stitch joins
    // them only by splitting each edge at the other's vertices.
    let split_edges_with_vertices = match &meeting {
        None => walls_layout == Walls::Joined,
        Some(section) => section.needs_edge_splits(),
    } || axial.iter().any(|&a| a);
    // Well-separated non-meeting turns keep the standard stitch. Near-meeting turns (within a few
    // tolerances of touching) stitch strictly within `0.5 * tol_b` so separate turns never fuse
    // across `tol_a + tol_b`. Meeting turns with dropped cuts (`<= tol_b`) can leave up to
    // `tol_b + O(n eps)` between fused turns, so allow `1.25 * tol_b` when every arc spans well
    // past `2 * tol_b`, and stay below half the shortest kept arc span otherwise so thin exposed
    // walls are never collapsed.
    let (z_min, z_max) = walls.iter().flat_map(|w| w.points.iter()).fold(
        (f64::INFINITY, f64::NEG_INFINITY),
        |(lo, hi), &p| {
            let z = (p - m.o).dot(m.k);
            (min2(lo, z), max2(hi, z))
        },
    );
    let turns_near = m.turns > 1.0 && m.pitch.abs() - (z_max - z_min) <= 4.0 * tol_b;
    let stitch_tol = match &meeting {
        None if turns_near => Some(0.5 * tol_b),
        None => None,
        Some(section) => {
            let min_span = section.min_arc_span();
            Some(if min_span > 2.5 * tol_b {
                1.25 * tol_b
            } else {
                (0.5 * min_span).max(0.1 * tol_b).min(1.25 * tol_b)
            })
        }
    };
    let faces = match meeting {
        None => sweep_pieces(
            k,
            profile,
            m,
            &walls,
            &curves,
            &radius,
            &axial,
            &motion,
            walls_layout,
            tolerance,
            &mut brep,
        )?,
        Some(section) => {
            if !m.offsets.is_empty() {
                return Err(bad(
                    "the turns meet and the section follows a radial law: such a sweep is not built",
                ));
            }
            sweep_meeting_turns(
                k, m, &curves, &radius, &axial, &section, reach, tol_b, tolerance, &motion,
                &mut brep,
            )?
        }
    };
    stitch(k, &mut brep, stitch_tol, split_edges_with_vertices)?;
    brep.refresh_cached_topology();
    // each wall's curve as the caller numbered them, not as the profile was cut
    let walls = faces
        .into_iter()
        .map(|(face, c)| Ok((face, *at(&sources, c)?)))
        .collect::<Result<Vec<_>>>()?;
    Ok(ScrewSweep { brep, walls })
}

/// A screw sweep's solid and the wall faces it was built from, each with the index in the
/// profile of the curve its wall comes from: a trimmed wall keeps the index of the wall it
/// comes from. Caps are not listed.
pub struct ScrewSweep {
    /// The closed solid.
    pub brep: Brep,
    /// Each wall face and its profile curve's index.
    pub walls: Vec<(FaceId, usize)>,
}

/// [`screw_sweep`] with the wall faces listed by profile curve (no radial law: the layout is
/// [`Walls::Pieces`]).
///
/// # Errors
///
/// Those of [`screw_sweep`].
pub fn screw_sweep_walls(
    k: &mut Kernel,
    profile: &[Curve],
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    tolerance: f64,
) -> Result<ScrewSweep> {
    let mut m = screw_of(origin, axis, pitch, turns, tolerance)?;
    let swept = sweep(k, profile, &mut m, tolerance, Walls::Pieces)?;
    Ok(ScrewSweep {
        brep: solid(swept.brep)?,
        walls: swept.walls,
    })
}

/// The fork's `finish` for a solid: the body must have faces and be a closed manifold
/// solid (`SM_ERR` otherwise).
fn solid(brep: Brep) -> Result<Brep> {
    if crate::topology::brep::p1::faces(&brep, None)?.is_empty()
        || !crate::topology::brep::p2::is_manifold_solid(&brep)?
    {
        return Err(SolidError::sweep(
            OP,
            SweepFailure::SweptBodyNotManifoldSolid,
        ));
    }
    Ok(brep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transverse_disc_keeps_its_seam_when_the_corner_is_valid() {
        use crate::nurbs::b_spline_curve::NurbCircleParam;

        let k = Kernel::default();
        let circle = BSplineCurve::create_circle_segment(
            3,
            &Axis2Placement::new(Point3::new(10.0, 0.0, 0.0), Vec3::X, Vec3::Y),
            1.0,
            0.0,
            360.0,
            NurbCircleParam::Quadratic,
        )
        .unwrap();
        let original = circle.control_points().unwrap().to_vec();
        for lead in [4.0, -4.0] {
            let m = screw_of(Point3::ZERO, Vec3::Z, lead, 0.75, 1e-4).unwrap();
            let section = section_seam(&k, &[Curve::from(circle.clone())], &m).unwrap();
            assert_eq!(
                bspline_of(&section[0]).unwrap().control_points().unwrap(),
                original
            );
        }
        let m = screw_of(Point3::ZERO, Vec3::Z, 0.5, 0.75, 1e-4).unwrap();
        let section = section_seam(&k, &[Curve::from(circle)], &m).unwrap();
        assert_ne!(
            bspline_of(&section[0]).unwrap().control_points().unwrap()[0],
            original[0]
        );
    }

    /// An ellipse has area pi*a*b, hence screw volume pi*a*b*lead*turns.
    /// Even below recognition tolerance its poles must survive exactly: the
    /// non-circular point (10, b, 0) must never become (10, 1, 0).
    #[test]
    fn a_closed_non_circular_rational_section_keeps_its_shape() {
        use crate::nurbs::b_spline_curve::NurbCircleParam;

        let k = Kernel::default();
        let m = screw_of(Point3::ZERO, Vec3::Z, 0.5, 280.0 / 360.0, 1e-4).unwrap();
        let circle = BSplineCurve::create_circle_segment(
            3,
            &Axis2Placement::new(Point3::new(10.0, 0.0, 0.0), Vec3::X, Vec3::Y),
            1.0,
            0.0,
            360.0,
            NurbCircleParam::Quadratic,
        )
        .unwrap();
        for b in [1.25, 1.0 + 1e-14] {
            let mut poles = circle.control_points().unwrap().to_vec();
            for p in &mut poles {
                p.y *= b;
            }
            let knots = circle.nurb_ref().unwrap().knots();
            let ellipse =
                BSplineCurve::from_data(3, poles.len() - 1, knots.len() - 1, 2, &poles, knots)
                    .unwrap();
            let section = section_seam(&k, &[Curve::from(ellipse)], &m).unwrap();
            let result = bspline_of(&section[0]).unwrap();
            let actual = result.control_points().unwrap();
            // Seam rotation can only permute original poles. Exact equality,
            // rather than a geometric tolerance, detects even the tiny ellipse.
            assert_eq!(actual.len(), poles.len());
            for p in &poles {
                assert!(actual.contains(p), "lost original pole {p:?}");
            }
            let (points, _) = result.control_polygon().unwrap();
            assert!(points.iter().any(|p| p.y.abs() > 1.0));
        }
    }

    #[test]
    fn screw_section_follows_the_cylinder_extension_in_both_orders() {
        use crate::math::Point2;
        use crate::surface::cone::Cone;
        use crate::surface::extend::Continuity;
        use crate::surface::side::BoxSide;

        let k = Kernel::default();
        let tolerance = 2.5e-6;
        let points = [Vec3::new(4.0, 0.0, -0.5), Vec3::new(6.0, 0.0, 0.5)];
        let profile = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 2.5, None).unwrap();
        let definition = ProceduralSweep::create(&profile, motion, &[0.0, 0.25], &[0.125]).unwrap();
        let wall = offset_screw_support(&k, &definition, -0.2, tolerance).unwrap();
        let wall_domain = wall.natural_uv_domain_with_nurb(&k).unwrap();

        let cylinder = |radius| {
            Surface::from(Cone::new_cylinder_bounded(
                Vec3::new(0.0, 0.0, -0.1),
                -Vec3::X,
                -Vec3::Y,
                radius,
                0.0,
                360.0,
                2.0,
                false,
                false,
                false,
            ))
        };
        let source = cylinder(5.0);
        let extension = source
            .extended_sides_keeping_parameters(&k, &BoxSide::ALL, Continuity::Natural, 0.5)
            .unwrap()
            .surface;
        assert!(matches!(extension.kind(), SurfaceKind::BSpline(_)));
        let cylinder_domain = extension.natural_uv_domain_with_nurb(&k).unwrap();

        for wall_first in [true, false] {
            let section = wall
                .offset_screw_cylinder_section(
                    &k,
                    &wall_domain,
                    &source,
                    &extension,
                    &cylinder_domain,
                    tolerance,
                    wall_first,
                )
                .unwrap()
                .unwrap();
            let [curve] = section.curves_3d.as_slice() else {
                panic!("expected one section inside the cylinder's seam and ends");
            };
            let [deviation] = section.deviations.as_slice() else {
                panic!("expected a deviation bound for the section");
            };
            assert!(*deviation <= tolerance);
            let (surfaces, trims) = if wall_first {
                (
                    [&wall, &extension],
                    [section.surface1_uv_curves, section.surface2_uv_curves],
                )
            } else {
                (
                    [&extension, &wall],
                    [section.surface1_uv_curves, section.surface2_uv_curves],
                )
            };
            let interval = curve.natural_interval();
            for (surface, trims) in surfaces.into_iter().zip(trims) {
                let [Some(trim)] = trims.as_slice() else {
                    panic!("expected a trim on each surface");
                };
                assert_eq!(trim.natural_interval(), interval);
                for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let t = interval.evaluate(fraction);
                    let p = curve.evaluate_point(&k, t).unwrap();
                    let uv = trim.evaluate_point(&k, t).unwrap();
                    let q = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    assert!(p.distance(q) <= *deviation + 1e-12);
                    assert!((det::hypot(p.x, p.y) - 5.0).abs() <= tolerance);
                }
            }
        }

        assert!(wall
            .offset_screw_cylinder_section(
                &k,
                &wall_domain,
                &cylinder(5.1),
                &extension,
                &cylinder_domain,
                tolerance,
                true,
            )
            .unwrap()
            .is_none());
    }

    /// Whatever the width of a thread's spans, its continued flank meets a land in one explicit
    /// section within the mate's quarter of the body's tolerance, so no land edge is marched. The
    /// helix is the one the coarser net gives, within the two enclosed deviations.
    #[test]
    fn a_continued_flank_meets_its_land_explicitly_at_every_span_width() {
        use crate::surface::cone::Cone;
        use crate::surface::extend::Continuity;
        use crate::surface::side::BoxSide;

        let k = Kernel::default();
        let body_tolerance = 1e-5;
        let approximation = 0.5 * body_tolerance;
        let allowance = 0.25 * body_tolerance;
        let points = [Vec3::new(4.0, 0.0, -0.5), Vec3::new(6.0, 0.0, 0.5)];
        let profile = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let pitch = 1.5;
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, pitch, None).unwrap();
        let source = Surface::from(Cone::new_cylinder_bounded(
            Vec3::new(0.0, 0.0, -1.0),
            -Vec3::X,
            -Vec3::Y,
            5.0,
            0.0,
            360.0,
            2.0,
            false,
            false,
            false,
        ));
        let extension = source
            .extended_sides_keeping_parameters(&k, &BoxSide::ALL, Continuity::Natural, 0.5)
            .unwrap()
            .surface;
        let cylinder_domain = extension.natural_uv_domain_with_nurb(&k).unwrap();

        // two radians in equal spans, away from the cylinder's seam
        let counts = [6_u32, 8, 9, 10, 14, 19];
        let mut explicit = 0;
        for count in counts {
            let width = 2.0 / f64::from(count);
            let stations: Vec<f64> = (0..=count).map(|i| f64::from(i) * width - 1.0).collect();
            let halves = vec![0.5 * width; count as usize];
            let definition =
                ProceduralSweep::create(&profile, motion.clone(), &stations, &halves).unwrap();
            let offset = offset_screw_support(&k, &definition, -0.05, approximation).unwrap();
            // each section's helix as its height at angle zero, with its deviation
            let helix = |tolerance: f64| {
                let wall =
                    continue_screw_support(&k, offset.kept_sweep().unwrap(), 0.2, 0.02, tolerance)
                        .unwrap();
                let domain = wall.natural_uv_domain_with_nurb(&k).unwrap();
                let section = wall
                    .offset_screw_cylinder_section(
                        &k,
                        &domain,
                        &source,
                        &extension,
                        &cylinder_domain,
                        allowance,
                        true,
                    )
                    .unwrap()?;
                let ([curve], [deviation]) =
                    (section.curves_3d.as_slice(), section.deviations.as_slice())
                else {
                    panic!("expected one section inside the cylinder's seam and ends");
                };
                assert!(*deviation <= allowance);
                let interval = curve.natural_interval();
                let heights = [0.0, 0.3, 0.5, 0.8, 1.0].map(|fraction| {
                    let p = curve
                        .evaluate_point(&k, interval.evaluate(fraction))
                        .unwrap();
                    p.z - pitch / TAU * det::atan2(p.y, p.x)
                });
                Some((heights, *deviation))
            };
            let Some((fine, fine_deviation)) = helix(approximation * SECTION_NET_SHARE) else {
                continue;
            };
            explicit += 1;
            let coarse = helix(approximation);
            let (reference, slack) = coarse.map_or((fine[0], fine_deviation), |(h, d)| (h[0], d));
            for height in fine {
                // a point moved by d changes its height at angle zero by less than 1.1 d here
                assert!((height - reference).abs() <= 1.1 * (fine_deviation + slack) + 1e-12);
            }
        }
        assert_eq!(explicit, counts.len(), "every land edge is explicit");
    }

    /// A flank meets a cone or plane at its end in one explicit curve. Its stored spans lie on
    /// both surfaces, and each trim lifts onto it at its own parameter, within the enclosed
    /// deviation, on the flank's net and on its definition; a curve moved two tolerances off its
    /// trim fails the bound. Where the net's own error uses the whole allowance up there is none.
    #[test]
    fn a_screw_meets_its_end_within_the_bound_of_both_trims() {
        use crate::geom::vector2d::Vec2;
        use crate::math::Point2;
        use crate::surface::plane::Plane;
        use crate::surface::surface::exact_pieces::certified_lift;

        let k = Kernel::default();
        let tolerance = 2.5e-6;
        let points = [Vec3::new(4.0, 0.0, -0.5), Vec3::new(6.0, 0.0, 0.5)];
        let profile = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 2.5, None).unwrap();
        // 32 equal spans over 8 radians, so the curve crosses many of the net's knot lines
        let stations: Vec<f64> = (0..=32).map(|i| f64::from(i) * 0.25 - 4.0).collect();
        let definition =
            ProceduralSweep::create(&profile, motion, &stations, &[0.125; 32]).unwrap();
        let wall = offset_screw_support(&k, &definition, -0.2, tolerance).unwrap();
        let wall_domain = wall.natural_uv_domain_with_nurb(&k).unwrap();
        let SurfaceKind::BSpline(net) = wall.kind() else {
            panic!("the wall is a net");
        };
        let chart = Surface::from(net.copy());
        let sweep = wall.kept_sweep().unwrap();
        let (origin, rate, swapped) = sweep.definition_map();
        let within = [tolerance, 2.0 * tolerance];

        // the cone r = 5 - z over |z| <= 2, its seam opposite the screw's start, and z = 0
        let cone = Surface::from(Cone::new_bounded(
            Vec3::new(0.0, 0.0, -2.0),
            -Vec3::X,
            -Vec3::Y,
            7.0,
            3.0,
            0.0,
            360.0,
            4.0,
            false,
            false,
            false,
        ));
        let plane = Surface::from(Plane::new(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-9.0, -9.0, 9.0, 9.0),
        ));
        let radius_of = |p: Vec3| det::hypot(p.x, p.y);
        let off_cone = |p: Vec3| (radius_of(p) + p.z - 5.0).abs();
        let off_plane = |p: Vec3| p.z.abs();
        let ends: [(&Surface, &dyn Fn(Vec3) -> f64); 2] =
            [(&cone, &off_cone), (&plane, &off_plane)];
        for (end, off) in ends {
            let end_domain = end.natural_uv_domain_with_nurb(&k).unwrap();
            for wall_first in [true, false] {
                let section = wall
                    .offset_screw_end_section(
                        &k,
                        &wall_domain,
                        end,
                        end,
                        &end_domain,
                        within,
                        wall_first,
                    )
                    .unwrap()
                    .unwrap();
                let (on_wall, on_end) = if wall_first {
                    (&section.surface1_uv_curves, &section.surface2_uv_curves)
                } else {
                    (&section.surface2_uv_curves, &section.surface1_uv_curves)
                };
                let (mut least, mut most) = (f64::INFINITY, 0.0_f64);
                assert_eq!(section.deviations.len(), section.curves_3d.len());
                for (((curve, wall_trim), end_trim), &deviation) in section
                    .curves_3d
                    .iter()
                    .zip(on_wall)
                    .zip(on_end)
                    .zip(&section.deviations)
                {
                    assert!(sweep.bound() < deviation && deviation <= within[1]);
                    let trims = [
                        (&chart, wall_trim.as_ref().unwrap()),
                        (end, end_trim.as_ref().unwrap()),
                    ];
                    let interval = curve.natural_interval();
                    for (_, trim) in trims {
                        assert_eq!(trim.natural_interval(), interval);
                    }
                    for i in 0..=1000 {
                        let t = interval.evaluate(f64::from(i) / 1000.0);
                        let p = curve.evaluate_point(&k, t).unwrap();
                        assert!(off(p) <= 2.0 * deviation + 1e-12, "{p:?}");
                        for (surface, trim) in trims {
                            let uv = trim.evaluate_point(&k, t).unwrap();
                            let q = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                            assert!(p.distance(q) <= deviation + 1e-12, "{p:?} is not {q:?}");
                        }
                        // the flank itself, not its net, at the same parameter
                        let uv = trims[0].1.evaluate_point(&k, t).unwrap();
                        let (p0, q0) = if swapped { (uv.y, uv.x) } else { (uv.x, uv.y) };
                        let at = Point2::new(origin[0] + rate[0] * p0, origin[1] + rate[1] * q0);
                        let q = sweep.evaluate_definition_point(at).unwrap();
                        assert!(p.distance(q) <= deviation + 1e-12, "{p:?} is not {q:?}");
                        least = least.min(radius_of(p));
                        most = most.max(radius_of(p));
                    }
                    // its trims are no trims of the same curve two tolerances off
                    let mut moved = curve.clone();
                    let shift = Vec3::Z * (2.0 * tolerance);
                    moved
                        .transform(&k, &Axis2Placement::new(shift, Vec3::X, Vec3::Y), None)
                        .unwrap();
                    for (surface, trim) in trims {
                        assert!(
                            certified_lift(&k, surface, trim, &moved, interval, tolerance).is_err()
                        );
                    }
                }
                // it runs the whole way between the profile's ends
                assert!(least < 4.3 && most > 5.7, "{least} to {most}");
            }
            let used_up = [tolerance, sweep.bound()];
            assert!(wall
                .offset_screw_end_section(&k, &wall_domain, end, end, &end_domain, used_up, true)
                .unwrap()
                .is_none());
        }

        // a seam the curve crosses between two stations cuts it in two, and loses none of it
        let mut cut = 0;
        for i in 0..24 {
            let turn = f64::from(i) * std::f64::consts::PI / 12.0;
            let (across, along) = (
                Vec3::new(det::cos(turn), det::sin(turn), 0.0),
                Vec3::new(-det::sin(turn), det::cos(turn), 0.0),
            );
            let turned = Surface::from(Cone::new_bounded(
                Vec3::new(0.0, 0.0, -2.0),
                across,
                along,
                7.0,
                3.0,
                0.0,
                360.0,
                4.0,
                false,
                false,
                false,
            ));
            let domain = turned.natural_uv_domain_with_nurb(&k).unwrap();
            let section = wall
                .offset_screw_end_section(&k, &wall_domain, &turned, &turned, &domain, within, true)
                .unwrap()
                .unwrap();
            let mut pieces: Vec<_> = section
                .curves_3d
                .iter()
                .map(Curve::natural_interval)
                .collect();
            pieces.sort_by(|a, b| a.min().total_cmp(&b.min()));
            for pair in pieces.windows(2) {
                assert!(
                    (pair[0].max() - pair[1].min()).abs() < 1e-9,
                    "seam at {turn}: {pieces:?}"
                );
            }
            let radii = [
                section
                    .curves_3d
                    .iter()
                    .map(|c| radius_of(c.evaluate_point(&k, c.natural_interval().min()).unwrap()))
                    .fold(f64::INFINITY, f64::min),
                section
                    .curves_3d
                    .iter()
                    .map(|c| radius_of(c.evaluate_point(&k, c.natural_interval().max()).unwrap()))
                    .fold(0.0, f64::max),
            ];
            assert!(
                radii[0] < 4.3 && radii[1] > 5.7,
                "seam at {turn}: {radii:?}"
            );
            cut += usize::from(pieces.len() > 1);
        }
        assert!(cut > 0, "no seam crossed the curve");

        // a cone beside the axis is left to the general intersection
        let beside = Surface::from(Cone::new_bounded(
            Vec3::new(0.01, 0.0, -2.0),
            -Vec3::X,
            -Vec3::Y,
            7.0,
            3.0,
            0.0,
            360.0,
            4.0,
            false,
            false,
            false,
        ));
        let domain = beside.natural_uv_domain_with_nurb(&k).unwrap();
        assert!(wall
            .offset_screw_end_section(&k, &wall_domain, &beside, &beside, &domain, within, true)
            .unwrap()
            .is_none());
    }

    #[test]
    fn stored_screw_offset_rebuilds_both_axial_lift_degrees() {
        use crate::surface::procedural_sweep::record::{face_sweep, sweep_of};

        let kernel = Kernel::default();
        let points = [Vec3::new(4.0, 0.0, -0.5), Vec3::new(6.0, 0.0, 0.5)];
        let profile = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 2.5, None).unwrap();
        let definition =
            ProceduralSweep::create(&profile, motion, &[0.0, 0.25, 0.5], &[0.125, 0.125]).unwrap();
        let tolerance = 2.5e-6;
        for lift in [ScrewAxialLift::Quadratic, ScrewAxialLift::Cubic] {
            let wall = offset_screw_support_with_lift(&kernel, &definition, -0.2, tolerance, lift)
                .unwrap();
            let record = face_sweep(&kernel, &wall).unwrap().unwrap();
            assert!(record.bound <= tolerance);
            let mut reopened = wall.clone_for_evaluation().unwrap();
            reopened.set_sweep_definition(sweep_of(&record).unwrap());
            let checked = verified_screw_definition(&kernel, &reopened)
                .unwrap()
                .unwrap();
            assert!(checked.is_label());
            assert_eq!(retained_screw_lift(&reopened, checked), lift);
            // The read-back label conservatively widens the original bound.
            // Matching every stored control against the rebuilt chart is the check above.
            assert!(checked.bound() >= record.bound);
        }
    }

    #[test]
    fn neighboring_offset_flanks_keep_their_shared_physical_meridian() {
        use crate::math::Point2;
        use solidcore_kernel::surface::procedural_sweep::meridian_separator::build_meridian_separator;

        let origin = Vec3::new(-1.0, -64.0, 0.0);
        let points = [
            origin + Vec3::new(8.5, 0.0, -2.8),
            origin + Vec3::new(10.2, 0.0, -3.7),
        ];
        let profile = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let k = Kernel::default();
        let motion = ScrewMotion::new(origin, Vec3::Z, 2.5, None).unwrap();
        let station = 0.125;
        let radial = Vec3::new(det::cos(station), det::sin(station), 0.0);
        let normal = Vec3::Z.cross(radial);
        for distance in [0.1, -0.1] {
            let continued = |stations: [f64; 2]| {
                let half = (stations[1] - stations[0]) * 0.5;
                let source =
                    ProceduralSweep::create(&profile, motion.clone(), &stations, &[half]).unwrap();
                let offset = offset_screw_support(&k, &source, distance, 1e-5).unwrap();
                continue_screw_support(&k, offset.kept_sweep().unwrap(), 0.2, 0.02, 1e-5).unwrap()
            };
            let [a, b] = [continued([0.0, station]), continued([station, 0.25])];
            let [rail, trim_a, trim_b] = build_meridian_separator(
                &k,
                [a.kept_sweep().unwrap(), b.kept_sweep().unwrap()],
                Vec3::X,
                station,
                [Ivl::from(8.7), Ivl::from(9.9)],
                1e-5,
            )
            .unwrap()
            .unwrap();
            let interval = rail.natural_interval();
            assert_eq!(trim_a.natural_interval(), interval);
            assert_eq!(trim_b.natural_interval(), interval);
            for index in 0..=32 {
                let t = interval.evaluate(f64::from(index) / 32.0);
                let p = rail.evaluate_point(&k, t).unwrap();
                assert!((p - origin).dot(normal).abs() <= 1e-12, "{p:?}");
                for (wall, trim) in [(&a, &trim_a), (&b, &trim_b)] {
                    let uv = trim.evaluate_point(&k, t).unwrap();
                    let q = wall.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    assert!(q.distance(p) <= 1e-5, "{p:?} {q:?}");
                }
            }
            for (parameter, radius) in [(interval.min(), 8.7), (interval.max(), 9.9)] {
                let p = rail.evaluate_point(&k, parameter).unwrap() - origin;
                assert!((p.dot(radial) - radius).abs() < 1e-10, "{p:?}");
            }
            // The stored cap may be slightly tilted after a design round trip.
            // A cylinder and that cap meet the wall at the meridian's first end
            // when the cap is anchored there.
            let target = rail.evaluate_point(&k, interval.min()).unwrap();
            let cap = Axis2Placement::new(
                target,
                Vec3::new(1.0, 0.0, 4.6e-16),
                Vec3::new(0.0, 1.0, 2.3e-16),
            );
            let mut cap_kernel = Kernel::default();
            let cylinder = crate::primitive::api_primitives::create_cylinder(
                &mut cap_kernel,
                origin,
                8.7,
                1.0,
            )
            .unwrap();
            let cylinder = cylinder
                .faces()
                .iter()
                .find_map(|(_, face)| {
                    let SurfaceKind::Cone(cone) = face.surface.as_ref()?.kind() else {
                        return None;
                    };
                    cone.is_cylinder().then_some(cone)
                })
                .unwrap();
            let corner =
                solidcore_kernel::surface::procedural_sweep::section_order::thread_cap_corner(
                    &k,
                    a.kept_sweep().unwrap(),
                    cylinder,
                    &cap,
                    1e-8,
                )
                .unwrap()
                .unwrap();
            assert!(corner.distance(target) <= 1e-8, "{corner:?} {target:?}");
        }
    }

    #[test]
    fn a_screw_support_keeps_the_exact_normal_and_original_source_after_two_moves() {
        let points = [Vec3::new(4.0, 0.0, -0.3), Vec3::new(5.0, 0.0, 0.25)];
        let profile = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[2.0, 4.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let original = ProceduralSweep::create(&profile, motion, &[0.0, 0.02], &[0.01]).unwrap();
        let k = Kernel::default();
        let first = offset_screw_support(&k, &original, 0.05, 1e-5).unwrap();
        let first = first.kept_sweep().unwrap();
        let second = offset_screw_support(&k, first, 0.01, 1e-5).unwrap();
        let second = second.kept_sweep().unwrap();
        let source = second.normal_offset_source().unwrap();
        assert_eq!(source.points, points);
        assert_eq!(source.parameters, [2.0, 4.0]);
        assert!((source.distance - 0.06).abs() < 1e-15);
        let at = crate::math::Point2::new(2.71, 0.016);
        let original = original.evaluate_definition(at, 1, 1).unwrap();
        let normal = original[1][0].cross(original[0][1]);
        let expected = original[0][0] + normal * (0.06 / normal.length());
        let actual = second.evaluate_definition_point(at).unwrap();
        assert!((expected - actual).length() < 1e-13);
        assert!(second.bound() <= 1e-5);
        let continued = continue_screw_support(&k, second, 0.02, 0.01, 1e-5).unwrap();
        let continued = continued.kept_sweep().unwrap();
        assert!(continued.profile().natural_interval().min() < 2.0);
        assert!(continued.profile().natural_interval().max() > 4.0);
        assert!(continued.stations().first().is_some_and(|a| *a < 0.0));
        assert!(continued.stations().last().is_some_and(|b| *b > 0.02));
        assert!((continued.evaluate_definition_point(at).unwrap() - actual).length() < 1e-13);
    }

    /// A square section off the axis, with the screw's origin off zero (so `o + (p - o)` is not
    /// `p` in floating point for some of its corners).
    fn screw_off_zero() -> (Screw, Vec<Point3>) {
        let o = Point3::new(0.1, 0.7, 0.3);
        let m = screw_of(o, Vec3::new(0.0, 0.0, 1.0), 1.5, 2.0, 1e-4).unwrap();
        let corners = vec![
            Point3::new(5.3, 0.7, 0.1),
            Point3::new(6.1, 0.7, 0.1),
            Point3::new(6.1, 0.7, 0.9),
            Point3::new(5.3, 0.7, 0.9),
        ];
        (m, corners)
    }

    #[test]
    fn the_start_cap_and_the_walls_first_station_are_the_same_points() {
        let k = Kernel::default();
        let (mut m, corners) = screw_off_zero();
        // Some corner must be one where o + (p - o) is not p, or the test proves nothing.
        assert!(corners.iter().any(|&p| m.o + (p - m.o) != p));
        for law in [None, Some(0.25)] {
            if let Some(offset) = law {
                m.e = Vec3::new(1.0, 0.0, 0.0);
                m.angles = vec![0.0];
                m.offsets = vec![offset];
            }
            let st = Stations::new(0.0, 1.0, 4);
            let cap = m.placement(0.0);
            for &p in &corners {
                let first = path(&m, p, &st).first().copied().unwrap();
                assert_eq!(first, p + m.shift(0.0), "the wall's first station");
                let mut edge = Curve::from(
                    Line::create_line_segment(3, p, p + Vec3::new(0.0, 0.0, 1.0), None).unwrap(),
                );
                edge.transform(&k, &cap, None).unwrap();
                assert_eq!(edge.ends(&k).unwrap().start, first, "the start cap's point");
            }
        }
    }

    #[test]
    fn the_end_cap_and_the_walls_last_station_are_the_same_points() {
        let k = Kernel::default();
        let (mut m, corners) = screw_off_zero();
        // Some corner must be one where the motion's own formula is not the cap's, or the
        // test proves nothing.
        let end = m.placement(m.total);
        let formula = |m: &Screw, p: Point3| {
            m.o + m.turn(p - m.o + m.shift(m.total), m.total) + m.k * m.lift(m.total)
        };
        assert!(corners
            .iter()
            .any(|&p| formula(&m, p) != end.transform_point(p)));
        for law in [None, Some(0.25)] {
            if let Some(offset) = law {
                m.e = Vec3::new(1.0, 0.0, 0.0);
                m.angles = vec![0.0, m.total];
                m.offsets = vec![0.0, offset];
            }
            let st = Stations::new(0.5 * m.total, m.total, 4);
            let cap = m.placement(m.total);
            for &p in &corners {
                let last = path(&m, p, &st).last().copied().unwrap();
                let mut edge = Curve::from(
                    Line::create_line_segment(3, p, p + Vec3::new(0.0, 0.0, 1.0), None).unwrap(),
                );
                edge.transform(&k, &cap, None).unwrap();
                assert_eq!(edge.ends(&k).unwrap().start, last, "the end cap's point");
            }
        }
    }
}
