//! A curve made from a record's numbers and an interval: the one constructor that turns the
//! plain data of an edge's curve (a line's ends, a conic's frame and radii, a spline's knots and
//! points) and the interval it is wanted over into the kernel's [`Curve`] and that interval in
//! the kernel's parameter, and a pcurve's numbers into the kernel's UV trim over its edge.
//! Beside [`crate::surface::from_parameters`], for every layer that holds records (the
//! conversion of a body's edges).
//!
//! Not upstream: SolidCraft's flat-array import (its edge curves and UV trims), moved into the
//! kernel so the record and conversion layers compute no geometry (docs/layers.md §1). Every
//! geometric step of it is here: a line's direction, a conic's interval from the record's
//! radians to the kernel's degrees (snapped onto a quarter turn within rounding, and moved by
//! whole turns into one turn either way), a polyline's knots, and a trim's knots mapped onto
//! its edge's interval.
//!
//! **Exact classes at bound 0** (owner rule 13564): a circle or ellipse is made as that conic,
//! and is returned only once its NURBS form is proved to lie on the plane and the quadric
//! (sphere or elliptic cylinder) of the record's own numbers
//! ([`curve_on_quadrics_with_constants`], to the rounding of checking it). A conic given with
//! its NURBS form keeps that NURBS, proved on the record's conic the same way. A line is the
//! record's two points; a spline its own definition.
//!
//! The record's numbers are taken as they are: a frame's axes are the record's (not rebuilt by
//! cross products), a rational spline's homogeneous points are copied (not divided by their
//! weights and multiplied again).
//!
//! Deviations: none (no upstream counterpart). No recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::math::det;
use std::borrow::Cow;

use crate::curve::curve::Curve;
use crate::curve::ellipse::p2::foot_angle;
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::curve::line::Line;
use crate::error::{ignored, Result, SolidError};
use crate::eval::{Curve as Record, Curve2 as Record2, Frame};
use crate::geom::axis2_placement::{axes_are_orthonormal, Axis2Placement};
use crate::geom::extent1d::{Extent1d, ExtentPointType};
use crate::geom::tol::scaled_zero2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::nurbs_crv::drop_empty_basis;
#[cfg(test)]
use crate::surface::implicit::curve_on_quadrics;
use crate::surface::implicit::{conic_turn, curve_on_quadrics_with_constants, QuadricEquation};

const OP: &str = "curve::from_parameters::from_parameters";
const OP_TRIM: &str = "curve::from_parameters::uv_trim";
const OP_BACK: &str = "curve::from_parameters::record_of";

/// A conic's angle within this many degrees of a quarter turn is that quarter turn
/// (`SnapSMLibAngularBoundaryDeg`): the kernel's conics and their faces meet on the quarter
/// grid, and a record's radians converted to degrees round off it.
const QUARTER_SNAP_DEG: f64 = 1.0e-9;

/// The largest edge or vertex tolerance a body may carry, mm (the flat B-rep import's limit).
pub const MAX_TOLERANCE: f64 = 1.0;

/// The kernel's zone tolerance of an entity whose intersection tolerance is `tolerance`: half
/// of it (`XSectTol3d / 2`, as `SmBrepData` holds it).
#[must_use]
pub fn zone_tolerance(tolerance: f64) -> f64 {
    tolerance / 2.0
}

/// The kernel's approximation tolerance of a body whose intersection tolerance is
/// `tolerance`: a quarter of it.
#[must_use]
pub fn approx_tolerance(tolerance: f64) -> f64 {
    tolerance / 4.0
}

/// An edge's curve in the kernel and its interval in the kernel's parameter.
#[derive(Debug, Clone)]
pub struct EdgeCurve {
    /// The kernel's curve.
    pub curve: Curve,
    /// The edge's interval in the kernel's parameter (degrees on a circle or ellipse).
    pub interval: Extent1d,
}

/// The curve the record's numbers `record` describe, over `interval` (in the record's
/// parameter: radians on a circle or ellipse), and that interval in the kernel's parameter.
///
/// - **Line:** through its start along `end - start` (unbounded; the interval as given).
/// - **Circle, ellipse:** on the record's frame, the interval in degrees, a whole number of
///   turns moved into `[-360, 360]` (the record lets an arc run past a full turn; the kernel's
///   conics take one turn either way), its NURBS parameter set to that interval. Proved on the
///   record's conic.
/// - **Polyline:** the degree-1 B-spline with segment `i` on `[i, i + 1]`.
/// - **Spline, rational spline:** the record's points (homogeneous ones copied); a knot vector
///   not clamped is clamped to its domain by the kernel's canonical constructor.
///
/// # Errors
///
/// `InvalidInput` for numbers not finite, an interval not increasing, a radius not positive, a
/// spline whose knots do not fit its points, or a conic whose NURBS is not proved on the
/// record's conic; `Unsupported` for a traced intersection curve; those of the constructors.
pub fn from_parameters(k: &Kernel, record: &Record, interval: [f64; 2]) -> Result<EdgeCurve> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let [lo, hi] = interval;
    if !(lo <= hi) {
        return Err(bad("the interval is not increasing"));
    }
    match record {
        Record::Line { start, end } => {
            let (a, b) = (p3(*start), p3(*end));
            Ok(EdgeCurve {
                curve: Curve::from(Line::create_canonical(a, b - a)),
                interval: Extent1d::from_raw(lo, hi),
            })
        }
        Record::Circle { frame, radius } => conic(k, frame, *radius, *radius, interval, true),
        Record::Ellipse { frame, radii } => conic(k, frame, radii[0], radii[1], interval, false),
        Record::Polyline { points } => {
            // segment i spans [i, i + 1]: a degree-1 B-spline with those knots
            let n = points.len();
            let mut knots = vec![0.0];
            knots.extend((0..n).map(|i| i as f64));
            knots.push(n.saturating_sub(1) as f64);
            let rows: Vec<[f64; 4]> = points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect();
            Ok(EdgeCurve {
                curve: Curve::from(spline(&knots, &rows, 3, false, OP)?),
                interval: Extent1d::from_raw(lo, hi),
            })
        }
        Record::Spline { knots, points } => {
            let rows: Vec<[f64; 4]> = points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect();
            Ok(EdgeCurve {
                curve: Curve::from(spline(knots, &rows, 3, false, OP)?),
                interval: Extent1d::from_raw(lo, hi),
            })
        }
        Record::RationalSpline { knots, homogeneous } => Ok(EdgeCurve {
            curve: Curve::from(spline(knots, homogeneous, 3, true, OP)?),
            interval: Extent1d::from_raw(lo, hi),
        }),
        Record::SurfaceIntersection { .. } => Err(SolidError::Unsupported {
            operation: OP,
            reason: "a traced intersection curve has no constructor from its numbers yet",
        }),
    }
}

/// The record's parameter of the kernel's parameter `t` on the curve [`from_parameters`] makes
/// of `record` over `interval`, where `at` is the kernel curve's point at `t`: the inverse of its
/// map. On a circle or ellipse the kernel's conic is a rational quadratic, whose parameter in
/// degrees is not the angle, so the record's parameter is the angle of `at` on the record's frame
/// (on a circle `atan2(y / r, x / r)`, the angle the record evaluates `at` at; on an ellipse the
/// angle of `at`'s nearest point, [`foot_angle`], which is that angle for a point of the curve
/// and does not move it along the curve for a point a rounding off it), taken in the turn of the
/// interval: the whole turn nearest `t` in radians, moved back by the turns [`from_parameters`]
/// moved the interval by (the two differ by less than a quarter turn). On the other kinds `t`
/// itself.
#[must_use]
pub fn record_parameter(record: &Record, interval: [f64; 2], t: f64, at: Point3) -> f64 {
    use core::f64::consts::TAU;
    let (frame, rx, ry) = match record {
        Record::Circle { frame, radius } => (frame, *radius, *radius),
        Record::Ellipse { frame, radii } => (frame, radii[0], radii[1]),
        _ => return t,
    };
    let [lo, _] = interval;
    let [moved, _] = turned(interval);
    let near = t.to_radians() + (lo - moved);
    let d = at - p3(frame.origin);
    let (dx, dy) = (d.dot(p3(frame.x_axis)), d.dot(p3(frame.y_axis)));
    let angle = foot_angle(dx, dy, rx, ry, det::atan2(dy / ry, dx / rx));
    angle + TAU * ((near - angle) / TAU).round()
}

/// The record parameter `t` on `interval`, as the kernel classifies a parameter against an
/// interval (`SmExtent1d::ClassifyPoint` at its default tolerance, `EFF_ZERO`): inside as it is,
/// on an end moved onto that end (a solve's rounding past it), outside `None`.
#[must_use]
pub fn on_interval(interval: [f64; 2], t: f64) -> Option<f64> {
    match Extent1d::from_min_max(interval[0], interval[1]).classify_point(t, EFF_ZERO) {
        ExtentPointType::Start | ExtentPointType::Both => Some(interval[0]),
        ExtentPointType::End => Some(interval[1]),
        ExtentPointType::Inside => Some(t),
        ExtentPointType::Outside | ExtentPointType::Unknown => None,
    }
}

/// A circle or ellipse edge on its NURBS form `form` (a spline or rational spline, the
/// parameter the edge's interval and trims are in): the conic of the record's numbers
/// (`conic`), keeping `form` as its NURBS, over the form's interval. The form must lie on the
/// record's conic (proved, [`curve_on_quadrics_with_constants`]) and turn anticlockwise about
/// the frame's z, at most once round (certified per Bézier segment, [`conic_turn`]); the
/// kernel's conic is over the angles from the form's start through the angle it turns.
///
/// # Errors
///
/// `InvalidInput` where `conic` is no circle or ellipse, `form` no spline, the form is not
/// proved on the conic, or it is not proved to turn anticlockwise at most once round; those
/// of the constructors.
pub fn conic_on_form(k: &Kernel, conic: &Record, form: &Record) -> Result<Curve> {
    conic_on_form_if_proved(k, conic, form)?.ok_or_else(|| {
        SolidError::invalid_input(OP, "a conic's NURBS form is off the record's conic")
    })
}

/// [`conic_on_form`], with `None` where the form is not proved on the record's conic: a label
/// its form does not prove, which a reader drops so the edge is its exact NURBS, as a face's
/// analytic label is dropped ([`face_surface`](crate::surface::face_surface::face_surface)).
///
/// # Errors
///
/// Those of [`conic_on_form`] but the form being off the conic.
pub fn conic_on_form_if_proved(k: &Kernel, conic: &Record, form: &Record) -> Result<Option<Curve>> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let (frame, rx, ry, circle) = match conic {
        Record::Circle { frame, radius } => (frame, *radius, *radius, true),
        Record::Ellipse { frame, radii } => (frame, radii[0], radii[1], false),
        _ => return Err(bad("a NURBS form is given for a circle or ellipse only")),
    };
    let nurbs = match form {
        Record::Spline { knots, points } => {
            let rows: Vec<[f64; 4]> = points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect();
            spline(knots, &rows, 3, false, OP)?
        }
        Record::RationalSpline { knots, homogeneous } => spline(knots, homogeneous, 3, true, OP)?,
        _ => return Err(bad("a conic's NURBS form is not a spline")),
    };
    if !(rx > 0.0 && ry > 0.0 && rx.is_finite() && ry.is_finite()) {
        return Err(bad("a radius is not finite and positive"));
    }
    let (o, x, y) = axes(frame)?;
    if !on_conic(&nurbs, o, x, y, rx, ry, circle)? {
        return Ok(None);
    }
    let domain = form_angles(&nurbs, o, x, y, rx, ry)?.ok_or_else(|| {
        bad("a conic's NURBS form does not run anticlockwise round it at most once")
    })?;
    let opts = EllipseOptions {
        dim: 3,
        nurb: Some(&nurbs),
        inside_out: false,
    };
    let e = if circle {
        Ellipse::new_circle(k, o, x, y, domain, rx, &opts)?
    } else {
        Ellipse::new(k, o, x, y, domain, rx, ry, &opts)?
    };
    Ok(Some(Curve::from(e)))
}

/// Map a pcurve's entire natural support onto `interval` and scale its UV
/// coordinates. This is for callers that intend to remap the whole support.
/// A B-rep edge may occupy only part of that support: its importer must use
/// [`uv_trim_on_edge`] with the record edge's actual interval instead.
///
/// # Errors
///
/// `InvalidInput` for a spline whose knots do not fit its points or a pcurve or interval of no
/// length; those of the constructors.
pub fn uv_trim(c: &Record2, interval: &Extent1d, scale: [f64; 2]) -> Result<Curve> {
    let source = c
        .interval()
        .ok_or_else(|| SolidError::invalid_input(OP_TRIM, "invalid pcurve interval"))?;
    uv_trim_on_edge(c, source, interval, scale)
}

/// Rebuild a pcurve while mapping the record edge parameter to the kernel edge
/// parameter. The pcurve's own support may extend beyond either edge endpoint.
///
/// # Errors
/// Refuses invalid edge intervals or malformed UV spline data.
pub fn uv_trim_on_edge(
    c: &Record2,
    source: [f64; 2],
    interval: &Extent1d,
    scale: [f64; 2],
) -> Result<Curve> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_TRIM, reason);
    let [su, sv] = scale;
    let same = su == 1.0 && sv == 1.0;
    let at = |x: f64, y: f64| if same { (x, y) } else { (su * x, sv * y) };
    let (knots, rows, rational): (&[f64], Vec<[f64; 4]>, bool) = match c {
        Record2::Spline { knots, points } => (
            knots,
            points
                .iter()
                .map(|p| {
                    let (x, y) = at(p[0], p[1]);
                    [x, y, NOZ, 1.0]
                })
                .collect(),
            false,
        ),
        Record2::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous
                .iter()
                .map(|h| {
                    let (x, y) = at(h[0], h[1]);
                    [x, y, NOZ, h[2]]
                })
                .collect(),
            true,
        ),
    };
    let n = rows.len();
    let degree = knots
        .len()
        .checked_sub(n + 1)
        .ok_or_else(|| bad("too few knots"))?;
    let (Some(&s_lo), Some(&s_hi)) = (knots.get(degree), knots.get(n)) else {
        return Err(bad("too few knots"));
    };
    let (lo, hi) = (interval.min(), interval.max());
    let [from_lo, from_hi] = source;
    if !(s_lo.is_finite()
        && s_hi.is_finite()
        && s_hi > s_lo
        && from_lo.is_finite()
        && from_hi.is_finite()
        && from_hi > from_lo
        && lo.is_finite()
        && hi.is_finite()
        && hi > lo)
    {
        return Err(bad("the pcurve's domain has no length"));
    }
    let mapped: Vec<f64> = if (from_lo, from_hi) == (lo, hi) {
        knots.to_vec()
    } else {
        let by = (hi - lo) / (from_hi - from_lo);
        knots
            .iter()
            .map(|s| {
                if *s == from_lo {
                    lo
                } else if *s == from_hi {
                    hi
                } else {
                    lo + (s - from_lo) * by
                }
            })
            .collect()
    };
    Ok(Curve::from(spline(&mapped, &rows, 2, rational, OP_TRIM)?))
}

/// The intersection tolerance of an entity whose zone tolerance is `zone`: twice it, the
/// inverse of [`zone_tolerance`].
#[must_use]
pub fn intersection_tolerance(zone: f64) -> f64 {
    2.0 * zone
}

/// An edge's curve as the record holds it: what it is (`curve`), the NURBS form its parameter
/// is on when that differs from `curve`'s own (`nurbs`), and the edge's interval in the
/// record's parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordCurve {
    /// What the edge is: a line, circle or ellipse label, or the spline itself.
    pub curve: Record,
    /// The NURBS form of a circle or ellipse, the parameter `interval` and the pcurves are on.
    pub nurbs: Option<Record>,
    /// The edge's interval in the record's parameter.
    pub interval: [f64; 2],
}

/// The record of the kernel's edge curve `c` over `interval` (its kernel parameter), the
/// inverse of [`from_parameters`] and [`conic_on_form`]:
///
/// - **Line:** the line as the kernel holds it, its point and its point plus its vector, over
///   the STEP parameters of the interval's ends (`ConvertTFromNURBSToSTEP`); where those run
///   down, the vector and the parameters are negated so the interval increases. This is what
///   SolidCraft's flat export wrote (`FlatFromBrep`'s line origin and direction, its range in
///   STEP parameters), so a line comes back as it went in, not reparameterised onto `[0, 1]`.
/// - **Circle, ellipse:** the label on the conic's own frame (copied, not rebuilt by a cross
///   product), its y axis reversed where the conic's NURBS runs against its angle (its own
///   `inside_out`, no sampling), with that NURBS as its form, over the kernel's interval.
///   Exact class at bound 0: returned only once the form is proved on the label's plane and
///   sphere or elliptic cylinder ([`curve_on_quadrics_with_constants`]).
/// - **B-spline, hyperbola, parabola:** its NURBS as a spline or rational spline, homogeneous
///   points copied, over the kernel's interval; an interval past the knots by the rounding of
///   the kernel's parameter (10⁻¹² of its size) ends on them.
///
/// A NURBS (a conic's form or the spline) is written without the control points whose basis
/// function has no support ([`spline_record`]), the same curve on its domain.
///
/// # Errors
///
/// `InvalidInput` for an interval not finite and increasing, a curve without its NURBS, or a
/// conic's form not proved on its label; `Unsupported` for a curve with no B-spline form (an
/// offset, projected or surface curve), which the record cannot carry exactly.
pub fn record_of(k: &Kernel, c: &Curve, interval: &Extent1d) -> Result<RecordCurve> {
    use crate::curve::curve::CurveKind;
    let bad = |reason: &'static str| SolidError::invalid_input(OP_BACK, reason);
    let (lo, hi) = (interval.min(), interval.max());
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Err(bad("the interval is not finite and increasing"));
    }
    match c.kind() {
        CurveKind::Line(l) => {
            let can = l.canonical();
            let ([s0, s1], down) = line_record_interval(k, c, lo, hi)?;
            let v = if down { -can.vector } else { can.vector };
            if !(s0.is_finite() && s1.is_finite() && s1 > s0) {
                return Err(bad("a line's parameters over the edge are not increasing"));
            }
            let p = can.point;
            return Ok(RecordCurve {
                curve: Record::Line {
                    start: [p.x, p.y, p.z],
                    end: [p.x + v.x, p.y + v.y, p.z + v.z],
                },
                nurbs: None,
                interval: [s0, s1],
            });
        }
        CurveKind::Ellipse(e) => {
            let can = e.canonical();
            let (o, x, y0) = can.position.canonical();
            let y = if can.inside_out { -y0 } else { y0 };
            let circle = e.is_circle_class();
            let (rx, ry) = (
                can.radius_x,
                if circle { can.radius_x } else { can.radius_y },
            );
            let made;
            let nurbs = if e.base().gw_nurb().is_some() {
                e.base()
            } else {
                let mut copy = e.clone();
                copy.make_nurb(k)?;
                made = copy;
                made.base()
            };
            if !on_conic(nurbs, o, x, y, rx, ry, circle)? {
                return Err(bad("a conic's NURBS is off its own frame and radii"));
            }
            let frame = Frame {
                origin: [o.x, o.y, o.z],
                x_axis: [x.x, x.y, x.z],
                y_axis: [y.x, y.y, y.z],
            };
            let curve = if circle {
                Record::Circle { frame, radius: rx }
            } else {
                Record::Ellipse {
                    frame,
                    radii: [rx, ry],
                }
            };
            return Ok(RecordCurve {
                curve,
                nurbs: Some(spline_record(nurbs)?),
                interval: [lo, hi],
            });
        }
        _ => (),
    }
    let base = b_spline_part(k, c)?.ok_or(SolidError::Unsupported {
        operation: OP_BACK,
        reason: "an edge curve with no B-spline form has no exact record",
    })?;
    let knots = base.natural_interval();
    let slack = 1e-12 * (1.0 + lo.abs().max(hi.abs()));
    let onto = |t: f64| {
        if t < knots.min() && t >= knots.min() - slack {
            knots.min()
        } else if t > knots.max() && t <= knots.max() + slack {
            knots.max()
        } else {
            t
        }
    };
    Ok(RecordCurve {
        curve: spline_record(&base)?,
        nurbs: None,
        interval: [onto(lo), onto(hi)],
    })
}

/// A line's interval in the record over its kernel interval `[lo, hi]` ([`record_of`]): the
/// STEP parameters of the ends (`ConvertTFromNURBSToSTEP`), negated where they run down (a line
/// whose parameter runs against its vector over the edge, `true`), so the interval increases.
fn line_record_interval(k: &Kernel, c: &Curve, lo: f64, hi: f64) -> Result<([f64; 2], bool)> {
    let (s0, s1) = (
        c.convert_t_from_nurbs_to_step(k, lo)?,
        c.convert_t_from_nurbs_to_step(k, hi)?,
    );
    Ok(if s0 > s1 {
        ([-s0, -s1], true)
    } else {
        ([s0, s1], false)
    })
}

/// An edge's parameter as the record holds it ([`record_of`]) against the kernel's: the
/// record's interval and the map from a record parameter to the kernel's.
///
/// Only a line's two differ: the record's is its STEP parameter (negated where it runs down the
/// edge), the kernel's its NURB parameter, an affine map of it. A conic's record parameter is
/// the kernel's (its NURBS form's), and a spline's is too, its interval's ends moved onto the
/// knots within their rounding as [`record_of`] moves them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecordParameters {
    /// The edge's interval in the record's parameter, as [`record_of`] writes it.
    pub interval: [f64; 2],
    /// On a line, whether the record's parameter is its STEP parameter negated; `None` on
    /// every other curve.
    line_down: Option<bool>,
}

impl RecordParameters {
    /// The record's parameters of the edge curve `c` over `interval` (its kernel parameter).
    ///
    /// # Errors
    /// Those of [`record_of`].
    pub fn of(k: &Kernel, c: &Curve, interval: &Extent1d) -> Result<Self> {
        let record = record_of(k, c, interval)?;
        let line_down = match c.kind() {
            crate::curve::curve::CurveKind::Line(_) => {
                Some(line_record_interval(k, c, interval.min(), interval.max())?.1)
            }
            _ => None,
        };
        Ok(Self {
            interval: record.interval,
            line_down,
        })
    }

    /// The kernel parameter of record parameter `s` on `c` (the curve [`Self::of`] read): on a
    /// line its NURB parameter (`ConvertTFromSTEPToNURBS` of `s`, or of `-s` where the record
    /// negates it), elsewhere `s`. A line's map is affine and rounds: taken back to the record
    /// (`ConvertTFromNURBSToSTEP`) it gives `s` to a few ulps of the interval, exactly where the
    /// interval's ends and lengths are powers of two.
    ///
    /// # Errors
    /// Those of the line's conversion.
    pub fn kernel(&self, k: &Kernel, c: &Curve, s: f64) -> Result<f64> {
        match self.line_down {
            Some(down) => c.convert_t_from_step_to_nurbs(k, if down { -s } else { s }),
            None => Ok(s),
        }
    }
}

/// The B-spline a curve is (every kernel line, conic and spline is one, its NURB made on a
/// copy where it has none yet); `None` for the curves that are not.
pub(crate) fn b_spline_part<'c>(k: &Kernel, c: &'c Curve) -> Result<Option<Cow<'c, BSplineCurve>>> {
    use crate::curve::curve::CurveKind;
    Ok(Some(match c.kind() {
        CurveKind::BSpline(b) => Cow::Borrowed(b),
        CurveKind::Line(l) => l.base_with_nurb()?,
        CurveKind::Ellipse(e) if e.base().gw_nurb().is_none() => {
            let mut made = e.clone();
            made.make_nurb(k)?;
            Cow::Owned(made.base().clone_exact())
        }
        CurveKind::Ellipse(e) => Cow::Borrowed(e.base()),
        CurveKind::Hyperbola(h) if h.base().gw_nurb().is_none() => {
            let mut made = h.clone();
            made.make_nurb(None)?;
            Cow::Owned(made.base().clone_exact())
        }
        CurveKind::Hyperbola(h) => Cow::Borrowed(h.base()),
        CurveKind::Parabola(p) if p.base().gw_nurb().is_none() => {
            let mut made = p.clone();
            made.make_nurb(None)?;
            Cow::Owned(made.base().clone_exact())
        }
        CurveKind::Parabola(p) => Cow::Borrowed(p.base()),
        _ => return Ok(None),
    }))
}

/// A B-spline curve's NURBS as the record's spline (every weight 1) or rational spline
/// (homogeneous points copied as NLib holds them), without the control points whose basis
/// function has no support ([`drop_empty_basis`]): the kernel's knot fix-up can leave a knot
/// more than degree + 1 times, which no B-spline has and the record refuses; the curve is
/// the same on its domain.
fn spline_record(c: &BSplineCurve) -> Result<Record> {
    let mut nurb = c
        .gw_nurb()
        .ok_or_else(|| SolidError::invalid_input(OP_BACK, "a B-spline without its NURB"))?
        .clone();
    drop_empty_basis(&mut nurb);
    let knots = nurb.knots().to_vec();
    let polynomial = nurb.cpts().iter().all(|p| p.w == NOW || p.w == 1.0);
    Ok(if polynomial {
        Record::Spline {
            knots,
            points: nurb.cpts().iter().map(|p| [p.x, p.y, p.z]).collect(),
        }
    } else {
        Record::RationalSpline {
            knots,
            homogeneous: nurb
                .cpts()
                .iter()
                .map(|p| {
                    let w = if p.w == NOW { 1.0 } else { p.w };
                    [p.x, p.y, p.z, w]
                })
                .collect(),
        }
    })
}

/// The record's pcurve of the kernel's UV trim `trim`, the inverse of [`uv_trim`]: the trim
/// runs along its edge over `from` (the edge's kernel interval), the pcurve over `to` (the
/// edge's record interval), so the knots are mapped affinely from one onto the other (copied
/// as they are where the two are the same, the knots at the trim's ends set to `to`'s where
/// they are `from`'s), without the control points whose basis function has no support (as
/// [`spline_record`]). Leaving those out can end the trim a hair inside its edge (a last span
/// shorter than the scaled zero of its end knots is one knot to the kernel's fix-up): an end
/// that close to the edge's is the edge's, so the pcurve covers the edge's whole interval, its
/// points the same. The points are scaled by `scale` in u and v (the record's parameters
/// of a plane face, distances along its unit axes, are its kernel parameters times its
/// scales; `[1, 1]` elsewhere, copied).
///
/// # Errors
///
/// `InvalidInput` for a trim that is no 2D B-spline or has no NURB, or an interval of no
/// length.
pub fn record_trim(
    k: &Kernel,
    trim: &Curve,
    from: &Extent1d,
    to: [f64; 2],
    scale: [f64; 2],
) -> Result<Record2> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP_BACK, reason);
    let b = b_spline_part(k, trim)?.ok_or_else(|| bad("a UV trim with no B-spline form"))?;
    let mut nurb = b
        .gw_nurb()
        .ok_or_else(|| bad("a UV trim without its NURB"))?
        .clone();
    drop_empty_basis(&mut nurb);
    let (f0, f1) = (from.min(), from.max());
    let [t0, t1] = to;
    if !(f1 > f0 && t1 > t0) {
        return Err(bad("an interval has no length"));
    }
    let mut knots = nurb.knots().to_vec();
    let one = scaled_zero2(&f0, &f1);
    let (p, n) = (nurb.degree(), nurb.cpts().len());
    if let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(n)) {
        if lo > f0 && lo - f0 < one {
            knots.iter_mut().take(p + 1).for_each(|t| *t = t.min(f0));
        }
        if hi < f1 && f1 - hi < one {
            knots.iter_mut().skip(n).for_each(|t| *t = t.max(f1));
        }
    }
    if (f0, f1) != (t0, t1) {
        let s = (t1 - t0) / (f1 - f0);
        knots = knots
            .into_iter()
            .map(|t| {
                if t == f0 {
                    t0
                } else if t == f1 {
                    t1
                } else {
                    t0 + (t - f0) * s
                }
            })
            .collect();
    }
    let [su, sv] = scale;
    let same = su == 1.0 && sv == 1.0;
    let polynomial = nurb.cpts().iter().all(|p| p.w == NOW || p.w == 1.0);
    Ok(if polynomial {
        Record2::Spline {
            knots,
            points: nurb
                .cpts()
                .iter()
                .map(|p| {
                    if same {
                        [p.x, p.y]
                    } else {
                        [su * p.x, sv * p.y]
                    }
                })
                .collect(),
        }
    } else {
        Record2::RationalSpline {
            knots,
            homogeneous: nurb
                .cpts()
                .iter()
                .map(|p| {
                    let w = if p.w == NOW { 1.0 } else { p.w };
                    if same {
                        [p.x, p.y, w]
                    } else {
                        [su * p.x, sv * p.y, w]
                    }
                })
                .collect(),
        }
    })
}

fn p3(a: [f64; 3]) -> Point3 {
    Point3::new(a[0], a[1], a[2])
}

/// A record frame's origin and axes, the axes checked unit and square to rounding.
fn axes(f: &Frame) -> Result<(Point3, Vec3, Vec3)> {
    let (x, y) = (p3(f.x_axis), p3(f.y_axis));
    if !axes_are_orthonormal(x, y) {
        return Err(SolidError::invalid_input(
            OP,
            "the frame's axes are not unit and square",
        ));
    }
    Ok((p3(f.origin), x, y))
}

/// Check an ellipse's attached rational form against its analytic support using
/// the same exact-class certificate as record construction. Public curve
/// parameters remain the attached form's parameters.
pub(crate) fn ellipse_form_is_exact(e: &Ellipse) -> Result<bool> {
    let placement = e.position();
    let (o, x, y) = (placement.origin(), placement.x_axis(), placement.y_axis());
    let (rx, ry) = (e.x_radius(), e.y_radius());
    if !(rx > 0.0
        && ry > 0.0
        && rx.is_finite()
        && ry.is_finite()
        && [o.x, o.y, o.z].iter().all(|x| x.is_finite())
        && axes_are_orthonormal(x, y))
    {
        return Ok(false);
    }
    let mut form = e.base().clone_exact();
    for point in form.get_or_create_gw_nurb()?.cpts_mut() {
        if point.z == NOZ {
            point.z = 0.0;
        }
    }
    on_conic(&form, o, x, y, rx, ry, false)
}

/// Whether `nurbs` lies on the plane and the sphere or elliptic cylinder of a conic
/// ([`quadrics`]), to the rounding of checking it ([`curve_on_quadrics_with_constants`]). Each
/// quadric's constant counts at the size of the terms it is computed from (`|n_i o_i|` summed;
/// `|o|^2 + r^2`, or `|o_i a_ij o_j|` summed and 1): the constant cancels to far below that
/// rounding, and that of the form's points built from the centre, when the conic passes near
/// the world origin (#3384).
///
/// # Errors
///
/// Those of [`curve_on_quadrics_with_constants`].
fn on_conic(
    nurbs: &BSplineCurve,
    o: Point3,
    x: Vec3,
    y: Vec3,
    rx: f64,
    ry: f64,
    circle: bool,
) -> Result<bool> {
    let q = quadrics(o, x, y, rx, ry, circle);
    let oa = [o.x, o.y, o.z];
    let plane = q[0]
        .1
        .iter()
        .zip(oa)
        .map(|(b, p)| 2.0 * (b * p).abs())
        .sum::<f64>();
    let (a, _, _) = q[1];
    let form = a
        .iter()
        .zip(oa)
        .map(|(row, p)| {
            row.iter()
                .zip(oa)
                .map(|(aij, q)| (p * aij * q).abs())
                .sum::<f64>()
        })
        .sum::<f64>();
    let shape = form + if circle { rx * rx } else { 1.0 };
    curve_on_quadrics_with_constants(nurbs, &q, [plane, shape])
}

/// The NURBS form `nurbs` of an arc of the circle of `radius` about `centre` in the plane of
/// `x_axis`, `y_axis`, its control points moved onto that circle, where the form is not proved
/// on it ([`on_conic`]) and the moved one is; `None` where the form is proved as it is, and
/// where it cannot be moved so: it is then kept.
///
/// A row of a surface's net carries the rounding of the net's size, not the circle's: a round
/// swept along a 40 mm edge that ends at the world origin has its last row about 4e-15 off the
/// circle there, whose own coordinates, 0.1, are rounded 100 times finer, and a circle fitted to
/// that row holds it no better than that. The record of the edge was refused
/// (tangency-labs/solidcraft#39665). Moved, the form is the circle's own to its own rounding.
///
/// The knots and the end weights stay, so the parameter does. In each Bezier segment the ends
/// go to the circle along their radii, and the middle point to where the end tangents meet,
/// with the weight of the arc between them. A form is moved only where no control point goes
/// further than `within` (asked for only then), nor a weight by more than that over the radius.
///
/// # Errors
///
/// Those of `within`; an unported or cancelled call of the proof.
pub(crate) fn circle_form(
    nurbs: &BSplineCurve,
    centre: Point3,
    [x_axis, y_axis]: [Vec3; 2],
    radius: f64,
    within: impl FnOnce() -> Result<f64>,
) -> Result<Option<BSplineCurve>> {
    // the frame as the conic holds it
    let (o, x, y) = Axis2Placement::new(centre, x_axis, y_axis).canonical();
    if ignored(on_conic(nurbs, o, x, y, radius, radius, true))? != Some(false) {
        return Ok(None);
    }
    let Some(curve) = nurbs.gw_nurb() else {
        return Ok(None);
    };
    let Some(moved) = points_on_circle(curve, o, x, y, radius) else {
        return Ok(None);
    };
    let within = within()?;
    let near = moved.iter().zip(curve.cpts()).all(|(new, old)| {
        new.to_euclid().distance(old.to_euclid()) <= within
            && (new.w / old.w - 1.0).abs() * radius <= within
    });
    if !near {
        return Ok(None);
    }
    let mut form = nurbs.clone_exact();
    for (point, new) in form
        .get_or_create_gw_nurb()?
        .cpts_mut()
        .iter_mut()
        .zip(moved)
    {
        *point = new;
    }
    let proved = ignored(on_conic(&form, o, x, y, radius, radius, true))? == Some(true);
    Ok(proved.then_some(form))
}

/// The control points of [`circle_form`]: those of `curve` moved onto the circle. `None` for a
/// curve that is not a rational quadratic of whole Bezier segments (every interior knot double)
/// with positive weights.
fn points_on_circle(
    curve: &NurbCurve,
    o: Point3,
    x: Vec3,
    y: Vec3,
    radius: f64,
) -> Option<Vec<CPoint>> {
    let (points, knots) = (curve.cpts(), curve.knots());
    let interior = knots.get(3..knots.len().checked_sub(3)?)?;
    if curve.degree() != 2
        || points.len() < 3
        || knots.len() != points.len() + 3
        || interior.chunks(2).any(|pair| pair.first() != pair.get(1))
        // (a point without a weight has `NOW`, which is negative)
        || !points.iter().all(|p| p.w > 0.0)
    {
        return None;
    }
    // the directions of the segments' ends from the centre, in the frame
    let ends: Vec<(f64, f64)> = points
        .iter()
        .step_by(2)
        .map(|p| {
            let d = p.to_euclid() - o;
            let (u, v) = (d.dot(x), d.dot(y));
            let length = det::hypot(u, v);
            (u / length, v / length)
        })
        .collect();
    let at = |u: f64, v: f64, w: f64| CPoint::weighted(o + x * u + y * v, w);
    let mut moved = Vec::with_capacity(points.len());
    for (i, point) in points.iter().enumerate() {
        let &(u, v) = ends.get(i / 2)?;
        if i % 2 == 0 {
            moved.push(at(radius * u, radius * v, point.w));
            continue;
        }
        let &(next_u, next_v) = ends.get(i / 2 + 1)?;
        // the sum of the two unit directions: along their bisector, 2 cos(half the sweep) long
        let (su, sv) = (u + next_u, v + next_v);
        let squared = su * su + sv * sv;
        let reach = 2.0 * radius / squared;
        let weights = points.get(i - 1)?.w * points.get(i + 1)?.w;
        moved.push(at(reach * su, reach * sv, 0.5 * (weights * squared).sqrt()));
    }
    Some(moved)
}

/// The plane of a conic and its sphere (a circle) or elliptic cylinder (an ellipse), as
/// quadrics `X.A.X + 2 b.X + c = 0`.
fn quadrics(o: Point3, x: Vec3, y: Vec3, rx: f64, ry: f64, circle: bool) -> [QuadricEquation; 2] {
    let n = x.cross(y);
    let oa = [o.x, o.y, o.z];
    let plane: QuadricEquation = ([[0.0; 3]; 3], [0.5 * n.x, 0.5 * n.y, 0.5 * n.z], -n.dot(o));
    if circle {
        let a = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let c = o.dot(o) - rx * rx;
        return [plane, (a, [-o.x, -o.y, -o.z], c)];
    }
    let (xa, ya) = ([x.x, x.y, x.z], [y.x, y.y, y.z]);
    let (sx, sy) = (1.0 / (rx * rx), 1.0 / (ry * ry));
    let mut a = [[0.0; 3]; 3];
    for ((row, xi), yi) in a.iter_mut().zip(xa).zip(ya) {
        for ((aij, xj), yj) in row.iter_mut().zip(xa).zip(ya) {
            *aij = sx * xi * xj + sy * yi * yj;
        }
    }
    let ao = a.map(|row| row.iter().zip(oa).map(|(p, q)| p * q).sum::<f64>());
    let c = oa.iter().zip(ao).map(|(p, q)| p * q).sum::<f64>() - 1.0;
    [plane, (a, [-ao[0], -ao[1], -ao[2]], c)]
}

/// The angles, degrees, of a conic's NURBS form from its start to its end about the frame's z
/// (`ConicDomainOfNurbs`): its start's angle and the angle it turns, certified anticlockwise
/// segment by segment from its Bernstein coefficients ([`conic_turn`]). The start is its nearest
/// point's angle ([`foot_angle`]); the turn is read in the affine frame, so on a very eccentric
/// ellipse the end keeps that reading's rounding along the curve (`Ellipse::new` re-derives the
/// ends from the form). A form turning back
/// anywhere, or more than a whole turn (past [`QUARTER_SNAP_DEG`]), is `None`; a form turning
/// a whole turn to that snap is the whole turn.
///
/// # Errors
///
/// Those of [`conic_turn`] and of evaluating the form's start.
fn form_angles(
    nurbs: &BSplineCurve,
    o: Point3,
    x: Vec3,
    y: Vec3,
    rx: f64,
    ry: f64,
) -> Result<Option<Extent1d>> {
    let d = nurbs.evaluate_point(nurbs.natural_interval().min())? - o;
    let (dx, dy) = (d.dot(x), d.dot(y));
    let a0 = foot_angle(dx, dy, rx, ry, det::atan2(dy / ry, dx / rx)).to_degrees();
    let Some(mut sweep) = conic_turn(nurbs, o, x, y, rx, ry)? else {
        return Ok(None);
    };
    if (sweep - 360.0).abs() <= QUARTER_SNAP_DEG {
        sweep = 360.0;
    }
    if !(sweep > 0.0 && sweep <= 360.0) {
        return Ok(None);
    }
    Ok(Some(if a0 + sweep > 360.0 {
        Extent1d::from_raw(a0 - 360.0, a0 - 360.0 + sweep)
    } else {
        Extent1d::from_raw(a0, a0 + sweep)
    }))
}

/// Radians to the kernel's degrees, snapped onto a quarter turn within [`QUARTER_SNAP_DEG`].
fn degrees(radians: f64) -> f64 {
    let d = radians.to_degrees();
    for quarter in -4..=4 {
        let boundary = 90.0 * f64::from(quarter);
        if (d - boundary).abs() <= QUARTER_SNAP_DEG {
            return boundary;
        }
    }
    d
}

/// An arc's interval (radians) a whole number of turns moved into `[-2 pi, 2 pi]`.
fn turned([lo, hi]: [f64; 2]) -> [f64; 2] {
    use core::f64::consts::TAU;
    let shift = if hi > TAU {
        -TAU * ((hi - TAU) / TAU).ceil()
    } else if lo < -TAU {
        TAU * ((-TAU - lo) / TAU).ceil()
    } else {
        0.0
    };
    [lo + shift, hi + shift]
}

/// A circle or ellipse on the record's frame over `interval` (radians), proved on its conic.
fn conic(
    k: &Kernel,
    frame: &Frame,
    rx: f64,
    ry: f64,
    interval: [f64; 2],
    circle: bool,
) -> Result<EdgeCurve> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    if !(rx > 0.0 && ry > 0.0 && rx.is_finite() && ry.is_finite()) {
        return Err(bad("a radius is not finite and positive"));
    }
    if !(interval[0].is_finite() && interval[1].is_finite()) {
        return Err(bad("a conic's interval is not finite"));
    }
    let (o, x, y) = axes(frame)?;
    let [lo, hi] = turned(interval);
    let deg = Extent1d::from_min_max(degrees(lo), degrees(hi));
    let placement = Axis2Placement::new(o, x, y);
    let mut e = if circle {
        Ellipse::create_canonical_circle(k, &placement, rx, Some(&deg), None)?
    } else {
        Ellipse::create_canonical(k, &placement, rx, ry, Some(&deg), None)?
    };
    e.edit_parameterization(k, &deg, true, None)?;
    if !on_conic(e.base(), o, x, y, rx, ry, circle)? {
        return Err(bad("the conic's NURBS is off the record's conic"));
    }
    Ok(EdgeCurve {
        curve: Curve::from(e),
        interval: deg,
    })
}

/// A B-spline of `dim` 2 or 3 from its knots and homogeneous rows `(w x, w y, w z, w)` (`z`
/// [`NOZ`] in 2D): polynomial (`w = NOW`, matching `BSplineCurve::create_canonical`) when
/// `rational` is `false`, rational with the given weights when `true`. Filled directly when its
/// knots are clamped, else clamped to its domain by the kernel's canonical constructor.
fn spline(
    knots: &[f64],
    rows: &[[f64; 4]],
    dim: u64,
    rational: bool,
    op: &'static str,
) -> Result<BSplineCurve> {
    let bad = |reason: &'static str| SolidError::invalid_input(op, reason);
    let n = rows.len();
    let degree = knots
        .len()
        .checked_sub(n + 1)
        .filter(|d| *d >= 1)
        .ok_or_else(|| bad("the knots do not fit the points"))?;
    if rows.iter().any(|&[x, y, z, w]| {
        !(x.is_finite() && y.is_finite() && (z.is_finite() || z == NOZ) && w.is_finite() && w > 0.0)
    }) {
        return Err(bad("a point is not finite or a weight not positive"));
    }
    if !knots.iter().all(|t| t.is_finite()) {
        return Err(bad("a knot is not finite"));
    }
    if is_clamped(knots, degree) {
        let pw: Vec<CPoint> = rows
            .iter()
            .map(|&[x, y, z, w]| CPoint::new(x, y, z, if rational { w } else { NOW }))
            .collect();
        let nurb = NurbCurve::new(pw, degree, knots.to_vec())?;
        let mut c = BSplineCurve::new(dim);
        c.set_from_gw_nurb(Some(&nurb))?;
        return Ok(c);
    }
    let (unique, mults) = compress_knots(knots);
    let points: Vec<Point3> = rows
        .iter()
        .map(|&[x, y, z, w]| {
            if dim == 3 {
                Point3::new(x / w, y / w, z / w)
            } else {
                Point3::new(x / w, y / w, 0.0)
            }
        })
        .collect();
    let weights: Vec<f64> = rows.iter().map(|r| r[3]).collect();
    let data = CanonicalData {
        dim,
        degree,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &mults,
        knots: &unique,
        knot_type: KnotType::Unspecified,
        weights: rational.then_some(weights.as_slice()),
        trim: None,
    };
    BSplineCurve::create_canonical(&data)
}

/// The first and last knots each repeat `degree + 1` times.
fn is_clamped(knots: &[f64], degree: usize) -> bool {
    let n = knots.len();
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return false;
    };
    n >= 2 * (degree + 1)
        && (1..=degree).all(|i| {
            knots.get(i) == Some(&first)
                && n.checked_sub(1 + i).and_then(|j| knots.get(j)) == Some(&last)
        })
}

/// The distinct knots and their multiplicities.
fn compress_knots(knots: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let (mut unique, mut mults): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
    for &t in knots {
        match (unique.last(), mults.last_mut()) {
            (Some(&u), Some(m)) if u == t => *m += 1,
            _ => {
                unique.push(t);
                mults.push(1);
            }
        }
    }
    (unique, mults)
}

#[cfg(test)]
mod tests;
