// Written for solidcorex. Apache-2.0.
//! A record's curves and surfaces as the kernel's, by the kernels' own checked constructors.
//!
//! What a record says and what is built:
//!
//! - A **line** is `start + t (end - start)`, as [`Line::through`]. A **polyline** is the
//!   degree-1 spline with segment `i` on `[i, i + 1]`; a **spline** its own knots and points
//!   (homogeneous ones copied, not divided and multiplied again).
//! - A **circle or ellipse** (and a **line** that carries one) has a NURBS form, the curve SMLib
//!   holds the edge as, with the edge's interval and every pcurve in the form's parameter. The
//!   label is the exact conic: it is built as [`Circle`] or [`Ellipse`] on the record's frame, in
//!   radians, and the interval is recovered from the form: the angle of the form at the
//!   interval's start, and the turn it makes by the end, found by sampling and refused
//!   ([`BuildCause::FormDirection`]) unless counter-clockwise and at most once round. The form
//!   must lie on the label: sampled, within the allowance ([`BuildCause::FormOffLabel`]).
//!   Sampling is not a proof; the certificate is [`Open`](crate) work.
//! - A **plane** is the frame at its origin with `z` the unit cross of its axes and `x` the
//!   part of `u_axis` square to it (a plane's own uv is not the record's; the writer gives each
//!   use its pcurve in the kernel's). A **cylinder, cone, sphere, torus** is its exact kind on
//!   the record's frame; its form must lie on it (sampled, as above) and is then dropped. A
//!   label the kind's constructor refuses (a cone narrower than 1e-12, a torus whose tube
//!   reaches its axis) is a name for its form: the form is the face's geometry
//!   ([`Kept::Form`]).
//! - An **offset** by its definition is the kernel's [`Offset`] of the definition's base, the
//!   form its net, which must be within the bound the record states for it (certified, not
//!   sampled; [`Offset::from_net`]). The pin certifies it again on reading too.
//! - A **ball patch, placed revolution, other blend (an offset of a blend among them) and
//!   sweep** have no kernel kind of their own that a record maps onto yet: the form is the
//!   geometry ([`Kept::Form`]), and the definition is kept by the caller as data (86 Q13). A
//!   **spline** surface is its NURBS surface.
//!
//! The record's own uv (a plane's `origin + u a + v b`, a form's knots) is not used for faces:
//! the kernel's exact pcurve writer gives every use its pcurve on the surface built here.

use scx_curve::{Circle, Curve, Ellipse, Line};
use scx_num::budget::{Budget, Stop};
use scx_num::cert::Owed;
use scx_num::extent1d::Extent1d;
use scx_num::extent2d::Extent2d;
use scx_num::frame::{Frame, Sense};
use scx_num::units::Length;
use scx_num::vector3d::{Point3, Vec3};
use scx_nurbs::{Approach, KnotVector, NurbsCurve};
use scx_nurbs_surface::{Boundary, Net, NurbsSurface, NurbsSurfaceError, ParamAxis};
use scx_surface::{Cone, Cylinder, NormalSide, Offset, Plane, Procedural, Sphere, Surface, Torus};

use super::BuildCause as B;
use crate::record;
use crate::record::blend::{NurbsSurfaceRecord, OffsetDefinitionRecord, ParameterMapRecord};

/// Samples per knot span along a form, at least, and the most along one parameter.
const PER_SPAN: usize = 16;
const MOST_SAMPLES: usize = 4096;
/// The turn of a conic form within this of a whole turn is a whole turn.
const WHOLE_TURN: f64 = 1e-9;

fn p3(a: [f64; 3]) -> Point3 {
    Point3::new(a[0], a[1], a[2])
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// The record's frame: `z` is the cross of the axes it gives, and its `y` must be the one the
/// frame then has. The axes are kept exactly as given.
pub(crate) fn frame(f: &record::Frame) -> Result<Frame, B> {
    let (x, y) = (v3(f.x_axis), v3(f.y_axis));
    let z = x.cross(y);
    let made = Frame::from_axes(p3(f.origin), x, z).map_err(B::Frame)?;
    // The record's y is z x x: right handed.
    let got = made.y().as_vec();
    if (got - y).length() > 1e-12 {
        return Err(B::NotRightHanded);
    }
    Ok(made)
}

fn knot_vector(knots: &[f64], count: usize) -> Result<KnotVector, B> {
    let degree = knots.len().saturating_sub(count + 1);
    KnotVector::new(degree, knots.to_vec()).map_err(B::Nurbs)
}

/// A spline curve record as a NURBS curve, points and weights as written.
pub(crate) fn nurbs_curve(c: &record::Curve) -> Option<Result<NurbsCurve<3>, B>> {
    Some(match c {
        record::Curve::Spline { knots, points } => knot_vector(knots, points.len())
            .and_then(|kv| NurbsCurve::new(kv, points.clone(), None).map_err(B::Nurbs)),
        record::Curve::RationalSpline { knots, homogeneous } => {
            knot_vector(knots, homogeneous.len()).and_then(|kv| {
                let weights = homogeneous.iter().map(|h| h[3]).collect();
                let weighted = homogeneous.iter().map(|h| [h[0], h[1], h[2]]).collect();
                NurbsCurve::from_homogeneous(kv, weighted, weights).map_err(B::Nurbs)
            })
        }
        record::Curve::Polyline { points } => {
            let n = points.len();
            let mut all = Vec::with_capacity(n + 2);
            all.push(0.0);
            all.extend((0..n).map(|i| i as f64));
            all.push(n.saturating_sub(1) as f64);
            KnotVector::new(1, all)
                .and_then(|kv| NurbsCurve::new(kv, points.clone(), None))
                .map_err(B::Nurbs)
        }
        _ => return None,
    })
}

fn extent(a: f64, b: f64) -> Result<Extent1d, B> {
    Extent1d::new(a, b).ok_or(B::Structure(record::StructureCause::EmptyInterval))
}

/// The samples of `[lo, hi]`: `PER_SPAN` per knot span inside it, at most `MOST_SAMPLES`.
fn sample_params(knots: &[f64], lo: f64, hi: f64) -> Vec<f64> {
    let mut breaks = vec![lo];
    breaks.extend(knots.iter().copied().filter(|&k| k > lo && k < hi));
    breaks.dedup();
    breaks.push(hi);
    let spans = breaks.len().saturating_sub(1);
    let per = (MOST_SAMPLES / spans.max(1)).clamp(2, PER_SPAN);
    let mut out = Vec::with_capacity(spans * per + 1);
    for w in breaks.windows(2) {
        if let &[a, b] = w {
            for k in 0..per {
                out.push(a + (b - a) * k as f64 / per as f64);
            }
        }
    }
    out.push(hi);
    out
}

/// What a curve built from a record is, and the interval it is wanted over.
#[derive(Debug, Clone)]
pub struct EdgeCurve {
    /// The kernel's curve.
    pub curve: Curve,
    /// The interval in the kernel's parameter (radians on a circle or ellipse).
    pub interval: Extent1d,
}

/// The distance from `p` to the nearest point of an analytic curve.
fn distance_to(curve: &Curve, p: Point3) -> Result<f64, B> {
    use scx_curve::Closest;
    Ok(match curve.closest(p).map_err(B::Curve)? {
        Closest::One(f) => f.distance,
        Closest::Two([a, b]) => a.distance.min(b.distance),
        Closest::Every { distance } => distance,
    })
}

/// An edge's curve and interval (`record_interval` in the parameter of the form where there is
/// one) as the kernel's, the form proved on the label by sampling within `allowance` mm.
///
/// # Errors
///
/// [`B::IntersectionCurve`] for a traced curve, [`B::FormOffLabel`], [`B::FormDirection`] or
/// [`B::FormBackward`] for a form that is not its label, the kernel's errors for numbers its
/// constructors refuse.
pub(crate) fn edge_curve(e: &record::Edge, allowance: f64) -> Result<EdgeCurve, B> {
    let [lo, hi] = e.interval;
    if let record::Curve::SurfaceIntersection { .. } = e.curve {
        return Err(B::IntersectionCurve);
    }
    let Some(form) = &e.nurbs else {
        // The record's parameter is the curve's own.
        let curve = match &e.curve {
            record::Curve::Line { start, end } => {
                Curve::Line(Line::through(p3(*start), p3(*end)).map_err(B::Curve)?)
            }
            other => {
                let n = nurbs_curve(other).ok_or(B::IntersectionCurve)??;
                Curve::Nurbs(std::sync::Arc::new(n))
            }
        };
        return Ok(EdgeCurve {
            curve,
            interval: extent(lo, hi)?,
        });
    };
    let nurbs = nurbs_curve(form).ok_or(B::IntersectionCurve)??;
    let at =
        |t: f64| -> Result<Point3, B> { nurbs.point(t, Approach::Above).map(p3).map_err(B::Nurbs) };
    let knots = nurbs.knots();
    let params = sample_params(knots, lo, hi);
    let points = params
        .iter()
        .map(|&t| at(t))
        .collect::<Result<Vec<_>, _>>()?;
    let sampled_off = |label: &Curve| -> Result<(), B> {
        let mut worst = 0.0f64;
        for &p in &points {
            worst = worst.max(distance_to(label, p)?);
        }
        if worst <= allowance {
            Ok(())
        } else {
            Err(B::FormOffLabel {
                distance: worst,
                allowance,
            })
        }
    };
    match &e.curve {
        record::Curve::Line { start, end } => {
            let line = Line::through(p3(*start), p3(*end)).map_err(B::Curve)?;
            let curve = Curve::Line(line);
            sampled_off(&curve)?;
            let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
                return Err(B::FormBackward);
            };
            let (t0, t1) = (line.closest(first).at, line.closest(last).at);
            if t1 <= t0 {
                return Err(B::FormBackward);
            }
            Ok(EdgeCurve {
                curve,
                interval: extent(t0, t1)?,
            })
        }
        record::Curve::Circle { frame: f, radius } => {
            let fr = frame(f)?;
            let curve = Curve::Circle(
                Circle::new(fr, Length::from_mm(*radius), Sense::Forward).map_err(B::Curve)?,
            );
            sampled_off(&curve)?;
            let interval = turn(&points, &fr, *radius, *radius)?;
            Ok(EdgeCurve { curve, interval })
        }
        record::Curve::Ellipse { frame: f, radii } => {
            let fr = frame(f)?;
            let curve = Curve::Ellipse(
                Ellipse::new(
                    fr,
                    Length::from_mm(radii[0]),
                    Length::from_mm(radii[1]),
                    Sense::Forward,
                )
                .map_err(B::Curve)?,
            );
            sampled_off(&curve)?;
            let interval = turn(&points, &fr, radii[0], radii[1])?;
            Ok(EdgeCurve { curve, interval })
        }
        // A form on any other label is refused by the structure check.
        _ => Err(B::Structure(record::StructureCause::FormOnWrongKind)),
    }
}

/// The angles of the samples about `fr` (`atan2(y / ry, x / rx)`), unwrapped; the interval from
/// the first to the first plus the turn they make. Counter-clockwise, at most once round.
fn turn(points: &[Point3], fr: &Frame, rx: f64, ry: f64) -> Result<Extent1d, B> {
    use core::f64::consts::{PI, TAU};
    let (x, y) = (fr.x().as_vec(), fr.y().as_vec());
    let angle = |p: Point3| {
        let d = p - fr.origin();
        scx_num::fmath::atan2(d.dot(y) / ry, d.dot(x) / rx)
    };
    let Some((&start, rest)) = points.split_first() else {
        return Err(B::FormDirection);
    };
    let first = angle(start);
    let mut prev = first;
    let mut sweep = 0.0;
    for &p in rest {
        let a = angle(p);
        let mut d = a - prev;
        // Into (-pi, pi]: the samples are close enough that a step is under a half turn.
        if d > PI {
            d -= TAU;
        } else if d <= -PI {
            d += TAU;
        }
        // A step back is a form that turns the wrong way (rounding aside).
        if d < -1e-9 {
            return Err(B::FormDirection);
        }
        sweep += d.max(0.0);
        prev = a;
    }
    if sweep <= 0.0 || sweep > TAU + WHOLE_TURN {
        return Err(B::FormDirection);
    }
    if (sweep - TAU).abs() <= WHOLE_TURN {
        sweep = TAU;
    }
    extent(first, first + sweep)
}

/// A grid of a spline surface's samples: `PER_SPAN` per knot span each way, at most
/// `MOST_SAMPLES` per direction.
fn grid(form: &record::Surface) -> Option<(NurbsSurface<3>, Vec<f64>, Vec<f64>)> {
    let n = nurbs_surface(form)?.ok()?;
    let d = n.domain();
    let us = sample_params(n.knots(ParamAxis::U), d.x_min(), d.x_max());
    let vs = sample_params(n.knots(ParamAxis::V), d.y_min(), d.y_max());
    Some((n, us, vs))
}

/// A spline surface record as a NURBS surface, points and weights as written. A net whose
/// rows differ in length is refused ([`record::StructureCause::RaggedNet`]) even where its
/// points would fill the first row's shape: a net given outside a validated record
/// ([`offset_bound`]) is not read as another (the pin's `solidcore_convert::blend::net`).
pub(crate) fn nurbs_surface(s: &record::Surface) -> Option<Result<NurbsSurface<3>, B>> {
    fn ragged<T>(cols: usize, rows: &[Vec<T>]) -> Option<B> {
        rows.iter()
            .any(|r| r.len() != cols)
            .then_some(B::Structure(record::StructureCause::RaggedNet))
    }
    let err = B::NurbsSurface;
    let make =
        |u: &[f64], v: &[f64], rows: usize, cols: usize| -> Result<(KnotVector, KnotVector), B> {
            let kv = |axis, k: &[f64], count: usize| {
                KnotVector::new(k.len().saturating_sub(count + 1), k.to_vec())
                    .map_err(|cause| err(NurbsSurfaceError::BadKnots { axis, cause }))
            };
            Ok((kv(ParamAxis::U, u, rows)?, kv(ParamAxis::V, v, cols)?))
        };
    Some(match s {
        record::Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (|| {
            let (rows, cols) = (points.len(), points.first().map_or(0, Vec::len));
            if let Some(e) = ragged(cols, points) {
                return Err(e);
            }
            let (u, v) = make(u_knots, v_knots, rows, cols)?;
            let net =
                Net::new(rows, cols, points.iter().flatten().copied().collect()).map_err(err)?;
            NurbsSurface::new(u, v, net, None).map_err(err)
        })(),
        record::Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (|| {
            let (rows, cols) = (homogeneous.len(), homogeneous.first().map_or(0, Vec::len));
            if let Some(e) = ragged(cols, homogeneous) {
                return Err(e);
            }
            let (u, v) = make(u_knots, v_knots, rows, cols)?;
            let flat = || homogeneous.iter().flatten();
            let weighted =
                Net::new(rows, cols, flat().map(|h| [h[0], h[1], h[2]]).collect()).map_err(err)?;
            let weights = Net::new(rows, cols, flat().map(|h| h[3]).collect()).map_err(err)?;
            NurbsSurface::from_homogeneous(u, v, weighted, weights).map_err(err)
        })(),
        _ => return None,
    })
}

/// How a face's surface came to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kept {
    /// The record's own kind, built exactly. A form, where it had one, was compared with it at a
    /// grid of points within the allowance (a sample, not a proof of the distance), its side against
    /// the kind's proved but for what is owed, and dropped.
    Exact {
        /// What the proof of the kind's side against the form's normals left unread
        /// ([`Owed::SingularPiece`], [`Owed::UnreadSpan`], [`Owed::RoundedPole`];
        /// [`scx_surface::NormalSide`]): empty unless one of its stated exceptions applied (row
        /// `PF2537`). `RoundedPole` where the face reaches a strip beside a pole of the form that
        /// is one point by rounding only (row `PF6775`): the kind is the record's own word, the
        /// form's side on the strip is not proved to be its.
        owed: Vec<Owed>,
    },
    /// The face's form is its geometry, for this reason.
    Form(Why),
    /// The record's definition is the face's geometry, its form the definition's net, proved
    /// within the bound the record states for it.
    Defined {
        /// Whether the surface's uv is the form's, so the record's pcurves are on it.
        same_uv: bool,
    },
}

/// Why a face keeps its form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The label's constructor refuses its numbers (a cone narrower than 1e-12, a torus whose
    /// tube reaches its axis).
    Degenerate,
    /// A ball patch: a rational patch on a sphere with no uv of its own.
    BallPatch,
    /// A revolution held as its profile, axis and placement.
    PlacedRevolution,
    /// A blend held as its definition.
    Blend,
    /// A screw-swept wall held as its definition: the pin builds the face on its net too and
    /// keeps the definition as a label no evaluation reads (`convert::brep::to_kernel`,
    /// `adopt_sweeps`). Building the face on the definition instead (PF1270, 12-06) was
    /// measured and not taken: SolidCraft's threads are made within a ten-thousandth of the
    /// pitch, so their nets stand up to 1.2e-4 (M10x1.5) off the definition with the edges
    /// on the nets, past the zone; and where the net is fine enough, opening and Booleans
    /// on the definition cost 16 to 44 times the net's for the same volumes (88, "PF1270").
    Sweep,
    /// The record has only a spline.
    Spline,
}

/// A net as a face's surface: periodic where its ends are proved one curve and join smoothly,
/// as an analytic kind is, so a seam or a rim run on across the cut is on it.
///
/// A rational net's record keeps its homogeneous points alone, so a pole comes back as points a
/// rounding apart, and the record does not say whether such a side is a point or a very short edge.
/// It is marked so ([`NurbsSurface::with_older_sides`], row `PF8525`), every number as written: an
/// offset reads it as a pole by estimate, and owes `Owed::LegacyPole` for it.
fn net(n: NurbsSurface<3>) -> Surface {
    Surface::Nurbs(std::sync::Arc::new(n.with_older_sides()).with_smooth_periods())
}

/// A face's surface as the kernel's, and how.
///
/// # Errors
///
/// As [`edge_curve`] for the surface: [`B::FormOffLabel`] for a form off its label, the kernel's
/// errors for numbers its constructors refuse.
///
/// An offset's definition is [`B::Offset`] where its net is not the offset it says.
pub(crate) fn surface(
    f: &record::Face,
    allowance: f64,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<(Surface, Kept), B> {
    use record::Surface as S;
    use record::blend::BlendDefinition;
    let form = || -> Result<Surface, B> {
        let n = f
            .nurbs
            .as_ref()
            .and_then(nurbs_surface)
            .ok_or(B::Structure(record::StructureCause::LabelWithoutForm))??;
        Ok(net(n))
    };
    let mm = Length::from_mm;
    let exact = |(s, owed): (Surface, Vec<Owed>)| -> Result<(Surface, Kept), B> {
        sampled_on(f, &s, allowance)?;
        Ok((s, Kept::Exact { owed }))
    };
    match &f.surface {
        S::Plane {
            origin,
            u_axis,
            v_axis,
        } => exact((plane(*origin, v3(*u_axis), v3(*v_axis))?, Vec::new())),
        S::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => exact((
            plane(
                *origin,
                p3(*u_point) - p3(*origin),
                p3(*v_point) - p3(*origin),
            )?,
            Vec::new(),
        )),
        S::Cylinder { frame: fr, radius } => {
            let fr = frame(fr)?;
            let make =
                |sense| Cylinder::new(on(fr, sense), mm(*radius), sense).map(Surface::Cylinder);
            exact(natural(f, make, allowance, budget, stop)?.map_err(B::Surface)?)
        }
        S::Cone {
            frame: fr,
            radius_at_origin,
            half_angle,
        } => {
            let fr = frame(fr)?;
            // A cone of no angle is the cylinder of its radius about the same frame, exactly
            // (PF1247): the kernel's cone refuses the angle, its cylinder takes the numbers.
            if *half_angle == 0.0 {
                let make = |sense| {
                    Cylinder::new(on(fr, sense), mm(*radius_at_origin), sense)
                        .map(Surface::Cylinder)
                };
                return match natural(f, make, allowance, budget, stop)? {
                    Ok(c) => exact(c),
                    Err(_) => Ok((form()?, Kept::Form(Why::Degenerate))),
                };
            }
            let make = |sense| {
                Cone::new(on(fr, sense), mm(*radius_at_origin), *half_angle, sense)
                    .map(Surface::Cone)
            };
            match natural(f, make, allowance, budget, stop)? {
                Ok(c) => exact(c),
                Err(_) => Ok((form()?, Kept::Form(Why::Degenerate))),
            }
        }
        S::Sphere { frame: fr, radius } => {
            let fr = frame(fr)?;
            let make = |sense| Sphere::new(on(fr, sense), mm(*radius), sense).map(Surface::Sphere);
            exact(natural(f, make, allowance, budget, stop)?.map_err(B::Surface)?)
        }
        S::Torus {
            frame: fr,
            major_radius,
            minor_radius,
            ..
        } => {
            let fr = frame(fr)?;
            let make = |sense| {
                Torus::new(on(fr, sense), mm(*major_radius), mm(*minor_radius), sense)
                    .map(Surface::Torus)
            };
            match natural(f, make, allowance, budget, stop)? {
                Ok(t) => exact(t),
                Err(_) => Ok((form()?, Kept::Form(Why::Degenerate))),
            }
        }
        S::BallPatch { .. } => Ok((form()?, Kept::Form(Why::BallPatch))),
        S::PlacedRevolution {
            profile,
            origin,
            axis,
            matrix,
            forward,
        } => {
            let placed = Placed {
                profile,
                origin: *origin,
                axis: *axis,
                matrix,
                forward: *forward,
            };
            match placed_quadric(f, &placed, allowance, budget, stop) {
                Some(s) => exact(s?),
                None => Ok((form()?, Kept::Form(Why::PlacedRevolution))),
            }
        }
        S::Blend { definition } => match &**definition {
            BlendDefinition::Offset(o) => {
                let n = f
                    .nurbs
                    .as_ref()
                    .and_then(nurbs_surface)
                    .ok_or(B::Structure(record::StructureCause::LabelWithoutForm))??;
                offset(o, n, budget, stop)
            }
            BlendDefinition::ExactRound(r) => Ok((canal_on(form()?, r), Kept::Form(Why::Blend))),
            BlendDefinition::Procedural(_) | BlendDefinition::BlendOffset(_) => {
                Ok((form()?, Kept::Form(Why::Blend)))
            }
        },
        S::Sweep { .. } => Ok((form()?, Kept::Form(Why::Sweep))),
        s @ (S::Spline { .. } | S::RationalSpline { .. }) => {
            let n =
                nurbs_surface(s).ok_or(B::Structure(record::StructureCause::FormOnWrongKind))??;
            Ok((net(n), Kept::Form(Why::Spline)))
        }
    }
}

/// An exact round's net with its canal kept on it (the pin's `ExactRound` leader, row
/// PF4452): where the round has a leader and the net is proved on the canal surface of the
/// round's radius about it ([`NurbsSurface::with_proved_canal`], the pin's `lies_on_canal`),
/// so that its offset is the moved canal, exactly, as the pin's `create_offset_surface`
/// takes it. A net the proof refuses, or a round without a leader, stays the plain net.
fn canal_on(s: Surface, r: &record::blend::ExactRoundDefinition) -> Surface {
    let (Surface::Nurbs(n), Some(leader)) = (&s, &r.leader) else {
        return s;
    };
    let Some(spine) = leader_curve(leader) else {
        return s;
    };
    let map = scx_nurbs_surface::SpineMap {
        a: r.leader_map.a,
        b: r.leader_map.b,
        along_v: r.leader_map.along_v,
    };
    match NurbsSurface::clone(n).with_proved_canal(spine, map, r.radius.abs()) {
        Ok(tagged) => Surface::Nurbs(std::sync::Arc::new(tagged)),
        Err(_) => s,
    }
}

/// A leader record (points weighted where rational) as a curve in space.
fn leader_curve(c: &record::blend::NurbsCurveRecord) -> Option<NurbsCurve<3>> {
    if c.dim != 3 || !c.points_3d {
        return None;
    }
    let kv = KnotVector::new(c.degree as usize, c.knots.clone()).ok()?;
    match &c.weights {
        Some(w) => NurbsCurve::from_homogeneous(kv, c.points.clone(), w.clone()).ok(),
        None => NurbsCurve::new(kv, c.points.clone(), None).ok(),
    }
}

/// A definition's NURBS surface, points (weighted where rational) and weights as written.
fn definition_surface(s: &NurbsSurfaceRecord) -> Result<NurbsSurface<3>, B> {
    let err = B::NurbsSurface;
    let kv = |axis, degree: u32, k: &[f64]| {
        KnotVector::new(degree as usize, k.to_vec())
            .map_err(|cause| err(NurbsSurfaceError::BadKnots { axis, cause }))
    };
    let u = kv(ParamAxis::U, s.u_degree, &s.u_knots)?;
    let v = kv(ParamAxis::V, s.v_degree, &s.v_knots)?;
    let (rows, cols) = (s.u_count as usize, s.v_count as usize);
    let net = Net::new(rows, cols, s.points.clone()).map_err(err)?;
    match &s.weights {
        None => NurbsSurface::new(u, v, net, None),
        Some(w) => {
            let w = Net::new(rows, cols, w.clone()).map_err(err)?;
            NurbsSurface::from_homogeneous(u, v, net, w)
        }
    }
    .map_err(err)
}

/// An offset by its definition, `net` its form. The kernel's offset has its base's uv, so the
/// net is brought to it: its rows and columns exchanged where the map swaps, a direction the map
/// reverses reversed, and its knots mapped. The certificate is the moved net's, so the rounding
/// of moving a knot is in it. Each direction reversed is then turned back on the offset, and a
/// swap, which turns the normal, is undone in the normal by reversing `u`.
fn offset(
    o: &OffsetDefinitionRecord,
    net: NurbsSurface<3>,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<(Surface, Kept), B> {
    let (made, same_uv) = defined_offset(o, net, budget, stop)?;
    Ok((
        Surface::Procedural(std::sync::Arc::new(made)),
        Kept::Defined { same_uv },
    ))
}

/// [`offset`]'s procedural surface, and whether it has the net's uv.
fn defined_offset(
    o: &OffsetDefinitionRecord,
    net: NurbsSurface<3>,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<(Procedural, bool), B> {
    let ParameterMapRecord { a, b, swapped } = o.map;
    let mut n = if swapped { net.swapped() } else { net };
    let mut turned = Vec::new();
    for ((axis, a), b) in [ParamAxis::U, ParamAxis::V].into_iter().zip(a).zip(b) {
        if b < 0.0 {
            n = n.reversed(axis);
            turned.push(axis);
        }
        if (a, b.abs()) != (0.0, 1.0) {
            n = mapped(&n, axis, a, b.abs())?;
        }
    }
    let base = Surface::Nurbs(std::sync::Arc::new(
        definition_surface(&o.base)?.with_older_sides(),
    ));
    let made = Offset::from_net(base, Length::from_mm(o.distance), n, o.bound, budget, stop)
        .and_then(Procedural::new)
        .map_err(B::Offset)?;
    if swapped {
        turned.push(ParamAxis::U);
    }
    let made = turned.into_iter().fold(made, |p, axis| p.reversed(axis).0);
    let same_uv = !swapped && a == [0.0; 2] && b.iter().all(|b| b.abs() == 1.0);
    Ok((made, same_uv))
}

/// The bound [`offset`] proves for the definition `o` and the net record `net`
/// ([`crate::build::offset_bound`]).
pub(crate) fn offset_bound(
    o: &OffsetDefinitionRecord,
    net: &record::Surface,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<f64, B> {
    let n = nurbs_surface(net).ok_or(B::Structure(record::StructureCause::FormOnWrongKind))??;
    Ok(defined_offset(o, n, budget, stop)?.0.bound())
}

/// `n` with each knot `t` along `axis` at `a + b t`, `b > 0`.
fn mapped(n: &NurbsSurface<3>, axis: ParamAxis, a: f64, b: f64) -> Result<NurbsSurface<3>, B> {
    let moved = |of: ParamAxis| -> Result<KnotVector, B> {
        let k = n.knot_vector(of);
        if of != axis {
            return Ok(k.clone());
        }
        let knots = k.knots().iter().map(|t| a + b * t).collect();
        KnotVector::new(k.degree(), knots)
            .map_err(|cause| B::NurbsSurface(NurbsSurfaceError::BadKnots { axis, cause }))
    };
    let (u, v) = (moved(ParamAxis::U)?, moved(ParamAxis::V)?);
    let sides = *n.side_origins();
    match n.weighted_points().zip(n.weights()) {
        Some((p, w)) => NurbsSurface::remade_homogeneous(u, v, p.clone(), w.clone(), sides),
        None => NurbsSurface::remade(u, v, n.points().clone(), None, sides),
    }
    .map_err(B::NurbsSurface)
}

/// The frame an axial kind in `sense` is built on so its points are the record's: in
/// [`Sense::Reversed`] the kernel runs the kind's axis along `-z` (a mirror's sense, research
/// 63 D14), so the frame is turned half a turn about its `x` axis and the axis stays put; the
/// angle then runs the other way round and the normal points the other way.
/// A placed revolution's record: a profile turned about an axis, then placed by a matrix.
struct Placed<'a> {
    profile: &'a record::Curve,
    origin: [f64; 3],
    axis: [f64; 3],
    matrix: &'a [[f64; 4]; 4],
    forward: bool,
}

/// How far a placing matrix's columns may be from unit and square to each other and still be a
/// rigid motion (the pin SolidCraft's `smlib` import, `analytic::Revolution::new`).
const RIGID: f64 = 1e-9;

/// The plane, cylinder, cone, sphere or torus a placed revolution is, where it is one
/// ([`scx_surface::revolved`] within the record's `allowance`, the pin SolidCraft's `smlib`
/// import `analytic`), in the sense whose normal is the face's form's. `None` keeps the face
/// on its form as before: a matrix that is no rigid motion (a mirror is one, the turning then
/// runs about the placed axis reversed), a profile that is not a line, circle or spline, or a
/// revolution that sweeps no quadric, or a form whose normals are not proved to take one side
/// against it ([`form_opposes`]). The record's form is then checked on it ([`sampled_on`])
/// as on any analytic label; the surface comes with what the side proof left unread.
/// `Some(Err)` is the side proof's budget or stop.
fn placed_quadric(
    f: &record::Face,
    r: &Placed<'_>,
    allowance: f64,
    budget: &mut Budget,
    stop: &Stop,
) -> Option<Result<(Surface, Vec<Owed>), B>> {
    // Column-major: m[column][row].
    let [k0, k1, k2, k3] = *r.matrix;
    let col = |k: [f64; 4]| Vec3::new(k[0], k[1], k[2]);
    let (c0, c1, c2, t) = (col(k0), col(k1), col(k2), col(k3));
    let unit = |v: Vec3| (v.length() - 1.0).abs() <= RIGID;
    let affine = k0[3] == 0.0 && k1[3] == 0.0 && k2[3] == 0.0 && k3[3] == 1.0;
    if !(affine
        && unit(c0)
        && unit(c1)
        && unit(c2)
        && c0.dot(c1).abs() <= RIGID
        && c0.dot(c2).abs() <= RIGID
        && c1.dot(c2).abs() <= RIGID
        && t.is_finite())
    {
        return None;
    }
    let det = c0.dot(c1.cross(c2));
    let turn = |d: Vec3| c0 * d.x + c1 * d.y + c2 * d.z;
    let place = |p: [f64; 3]| Point3::ORIGIN + turn(v3(p)) + t;
    let arr = |p: Point3| [p.x, p.y, p.z];
    let curve = match r.profile {
        record::Curve::Line { start, end } => {
            Curve::Line(Line::through(place(*start), place(*end)).ok()?)
        }
        record::Curve::Circle { frame: fr, radius } => {
            let placed = record::Frame {
                origin: arr(place(fr.origin)),
                x_axis: {
                    let v = turn(v3(fr.x_axis));
                    [v.x, v.y, v.z]
                },
                y_axis: {
                    let v = turn(v3(fr.y_axis));
                    [v.x, v.y, v.z]
                },
            };
            let fr = frame(&placed).ok()?;
            Curve::Circle(Circle::new(fr, Length::from_mm(*radius), Sense::Forward).ok()?)
        }
        record::Curve::Spline { knots, points } => {
            let points = points.iter().map(|q| arr(place(*q))).collect();
            let c = record::Curve::Spline {
                knots: knots.clone(),
                points,
            };
            Curve::Nurbs(std::sync::Arc::new(nurbs_curve(&c)?.ok()?))
        }
        record::Curve::RationalSpline { knots, homogeneous } => {
            let mut placed = Vec::with_capacity(homogeneous.len());
            for h in homogeneous {
                let w = h[3];
                let q = place([h[0] / w, h[1] / w, h[2] / w]);
                placed.push([q.x * w, q.y * w, q.z * w, w]);
            }
            let c = record::Curve::RationalSpline {
                knots: knots.clone(),
                homogeneous: placed,
            };
            Curve::Nurbs(std::sync::Arc::new(nurbs_curve(&c)?.ok()?))
        }
        _ => return None,
    };
    let o = place(r.origin);
    let z = turn(v3(r.axis)) * det.signum();
    // The record's (u, v) is (profile, angle) when `forward`: the profile's piece of the face.
    let [a, b] = if r.forward { f.domain[0] } else { f.domain[1] };
    let mid = 0.5 * (a + b);
    let generator = |reversed: bool| scx_surface::SweptCurve {
        curve: if reversed {
            curve.reversed()
        } else {
            curve.clone()
        },
        mid: mid.is_finite().then_some(if reversed { -mid } else { mid }),
        ends: None,
    };
    let allow = Length::from_mm(allowance);
    let made = |g: &scx_surface::SweptCurve, budget: &mut Budget| -> Option<Surface> {
        let (s, dev) = scx_surface::revolved(g, o, z, allow, None, &[], budget, stop).ok()?;
        dev.is_none_or(|d| d.mm() <= allowance).then_some(s)
    };
    // The record's normal is `S_u x S_v` of its own (u, v): the standard's (`S_angle x
    // S_profile`) where `v` is the profile's, the other way round where `forward`, which the
    // generator run backwards gives. A form, where the face has one, has the last word.
    let s = made(&generator(r.forward), budget)?;
    // A side not proved keeps the form, as a revolution that is no quadric does.
    match form_opposes(f, &s, allow, budget, stop) {
        Ok(Some(side)) if side.opposed => {
            made(&generator(!r.forward), budget).map(|t| Ok((t, side.owed)))
        }
        Ok(Some(side)) => Some(Ok((s, side.owed))),
        Ok(None) => None,
        Err(e) => Some(Err(e)),
    }
}

fn on(fr: Frame, sense: Sense) -> Frame {
    match sense {
        Sense::Forward => fr,
        Sense::Reversed => Frame::new(fr.origin(), -fr.z().as_vec(), fr.x().as_vec()).unwrap_or(fr),
    }
}

/// The analytic surface `make` gives, in the sense whose natural normal is the face's: the
/// normal of the form the record parameterises the face on (its loops are written about it).
/// A record's form may run its parameters the other way round from the kernel's analytic uv
/// (a cylinder's form with `u` along the axis and `v` around it has the inward normal), and
/// there the kernel's surface takes [`Sense::Reversed`], so the loops as written bound the
/// face and its sides stay on the record's. The side is proved over the face's extent
/// ([`form_opposes`]); a face with no form keeps [`Sense::Forward`].
///
/// The surface comes with what the side proof left unread; `Ok(Err(e))` where `make`
/// refuses the label's numbers (the caller's to map).
///
/// # Errors
///
/// [`B::FormSide`] for a form whose normals are not proved to take one side against the
/// label's, unless it is off the label past `allowance` ([`B::FormOffLabel`], the cause the
/// caller's check would name); the proof's [`B::Surface`] for budget and stop.
fn natural<E>(
    f: &record::Face,
    make: impl Fn(Sense) -> Result<Surface, E>,
    allowance: f64,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<Result<(Surface, Vec<Owed>), E>, B> {
    let forward = match make(Sense::Forward) {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    match form_opposes(f, &forward, Length::from_mm(allowance), budget, stop)? {
        Some(side) if side.opposed => Ok(make(Sense::Reversed).map(|s| (s, side.owed))),
        Some(side) => Ok(Ok((forward, side.owed))),
        None => {
            sampled_on(f, &forward, allowance)?;
            Err(B::FormSide)
        }
    }
}

/// Whether the face's form's normals point against `exact`'s natural normal or with it
/// ([`NormalSide::opposed`]) over the face's extent (its domain within the form's), proved
/// over the whole extent, not read at one point ([`scx_surface::normals_oppose`], row
/// `PF2537`), with what the proof left unread; `None` where they are not proved to take one
/// side: a form folded over its label, or one shorter than the allowance across and turned
/// from it (the band `PF2065` met). Beside a pole that is a point by rounding alone the side is proved
/// off a strip no longer across than `within` (row `PF6775`): [`Owed::RoundedPole`] is owed, and
/// cleared only where the box the side is proved over holds the whole of the face's own extent. A face with
/// no form, or a form that is no NURBS surface,
/// takes `exact` as it is: the record's parameters are then the label's own.
fn form_opposes(
    f: &record::Face,
    exact: &Surface,
    within: Length,
    budget: &mut Budget,
    stop: &Stop,
) -> Result<Option<NormalSide>, B> {
    let Some(Ok(n)) = f.nurbs.as_ref().and_then(nurbs_surface) else {
        return Ok(Some(NormalSide {
            opposed: false,
            owed: Vec::new(),
            short: None,
        }));
    };
    let d = n.domain();
    let poles = Boundary::ALL.map(|b| n.boundary_collapsed(b, 0.0).unwrap_or(false));
    let [[u0, u1], [v0, v1]] = f.domain;
    let over = Extent2d::from_bounds(
        u0.max(d.x_min()),
        v0.max(d.y_min()),
        u1.min(d.x_max()),
        v1.min(d.y_max()),
    )
    .unwrap_or(d);
    let form = Surface::Nurbs(std::sync::Arc::new(n));
    let (trim, over) = (over, to_poles(over, d, poles));
    let Some(mut side) = scx_surface::normals_oppose(exact, &form, &over, within, budget, stop)
        .map_err(B::Surface)?
    else {
        return Ok(None);
    };
    // the strip left out matters where the face reaches it, not where only the run on to the pole does
    if side.short.is_some_and(|b| b.union(trim) == b) {
        side.short = None;
        side.owed.retain(|k| *k != Owed::RoundedPole);
    }
    Ok(Some(side))
}

/// `over` (the face's extent within the form's domain `d`) run on to each side of `d` that
/// is a pole of the form (`poles`, in [`Boundary::ALL`]'s order). The side proof then reads
/// the pole's mean-value form along that side, where the face's own side, a hair off the
/// pole, has a normal too short to enclose (the pin's rim round tests trim a sphere's face
/// `6e-8` and `1.1e-5` off its form's pole, row `PF2537`). Proving the side over more of the
/// form than the face proves it over the face.
fn to_poles(over: Extent2d, d: Extent2d, poles: [bool; 4]) -> Extent2d {
    let (mut lo, mut hi) = (over.min(), over.max());
    let (dlo, dhi) = (d.min(), d.max());
    if poles[0] {
        lo.x = dlo.x;
    }
    if poles[1] {
        hi.x = dhi.x;
    }
    if poles[2] {
        lo.y = dlo.y;
    }
    if poles[3] {
        hi.y = dhi.y;
    }
    Extent2d::from_bounds(lo.x, lo.y, hi.x, hi.y).unwrap_or(over)
}

fn plane(origin: [f64; 3], u: Vec3, v: Vec3) -> Result<Surface, B> {
    let z = u.cross(v);
    let fr = Frame::new(p3(origin), z, u).ok_or(B::DegeneratePlane)?;
    Ok(Surface::Plane(Plane::new(fr)))
}

/// The face's form (where it has one) lies on `exact` within `allowance`, by sampling.
fn sampled_on(f: &record::Face, exact: &Surface, allowance: f64) -> Result<(), B> {
    let Some(form) = &f.nurbs else {
        return Ok(());
    };
    let Some((n, us, vs)) = grid(form) else {
        return Ok(());
    };
    let stop = Stop::new();
    let mut worst = 0.0f64;
    for &u in &us {
        for &v in &vs {
            let p = n
                .point([u, v], [Approach::Above; 2])
                .map(p3)
                .map_err(B::NurbsSurface)?;
            let mut budget = Budget::unlimited();
            let foot = exact
                .invert(p, None, None, &mut budget, &stop)
                .map_err(B::Surface)?;
            worst = worst.max(foot.foot().distance);
        }
    }
    if worst <= allowance {
        Ok(())
    } else {
        Err(B::FormOffLabel {
            distance: worst,
            allowance,
        })
    }
}
