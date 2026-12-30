//! Not upstream (tangency-labs/solidcraft#37653): where a curve only comes near an edge, all
//! the curves that come near each other there meet, or stay apart, by one decision.
//!
//! Upstream: none.
//!
//! | Rust                    | Upstream |
//! |-------------------------|----------|
//! | `settle_grazes` (crate) | none     |
//!
//! Three surfaces that nearly share a tangent line meet in pairs, in three curves that pass
//! close to each other without crossing: a cone whose bottom rim just misses a flat of the
//! prism it stands in gives the rim (cone and bottom), the prism's bottom edge (flat and
//! bottom) and the hyperbola the cone leaves on the flat (cone and flat). Each pair of the
//! three is classified in another face pair. Read on its own, at the intersection tolerance
//! (the sum of the two zone tolerances), each pair gave its own answer: the rim touched the
//! edge and the edge touched the hyperbola, while the hyperbola was proved clear of the rim.
//! No arrangement of vertices has two of three places one and the third pair apart, so the
//! imprint came out open and a corner of the prism was left whole, or the boolean refused.
//!
//! In the plane across the common tangent the surfaces are three lines, and the three curves
//! are the corners of the triangle the lines make. The triangle is read from the surfaces
//! alone, so every face pair that classifies two of the curves reads the same one, and takes
//! from it the same answer: two corners are one place where they are within the coincidence
//! rule of each other ([`coincidence_reach_3d`]), or where each is within it of the third.
//! That is a grouping of the corners, so it cannot make two pairs one and leave the third
//! apart.
//!
//! A contact that stands is put at the curves' closest approach, found by a section search
//! over drops onto the edge: the solve accepts any point within its tolerance, and between two
//! curves nearly tangent to each other that is a long stretch.
//!
//! The solve gives such a contact as a single point or as a range, the stretch on which the
//! curves are within its tolerance. A range is settled as a point is. It becomes one before it
//! comes here only where the curves come within a quarter of the tolerance of each other (a
//! touch, `collapse_tangent_touch`). Kept as a range, it would shrink to one of its ends, away
//! from where the other two of the three curves meet, and the imprint came out open.
//!
//! The solution is kept as the solve gave it wherever the rule does not apply: a range on which
//! the curves run together to an end of either (an overlap); a
//! crossing or a touch (the curves meet to within a hundredth of the tolerance); a seam; a
//! classification that repairs gaps or makes a blend; curves not tangent at their closest
//! approach (an edge that passes the curve at an angle, a little off it); a closest approach
//! at or beside an end of either; a surface of no analytic kind; an edge that is not between
//! two faces; and curves that do not lie where their surfaces meet (an edge of a large
//! tolerance).
//!
//! Deviations: not upstream.

use super::p1::{src_zone_tol_3d_of, CurveClassification};
use super::p9::{golden_touch, touch_gap, BoundaryEdge, TOUCH_END_SHARE, TOUCH_FLOOR_SHARE};
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::solution_array::{Solution, SolutionEnd, SolutionType};
use crate::geom::tol::coincidence_reach_3d;
use crate::intersect::point_class::{ClassGeometry, ClassObject};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::p6::COINCIDENT_TANGENT_SINE;
use crate::topology::{Brep, EdgeId, FaceId};
use crate::EntityRef;

/// The most doublings of the walk from a solution to where the curves are the tolerance
/// apart: a bound on the loop; the walk ends there or at the end of the curve.
const WALK_STEPS: usize = 64;

/// The closest approach of two curves: its parameter on the source and on the target, and the
/// distance there.
#[derive(Debug, Clone, Copy)]
struct Approach {
    source: f64,
    target: f64,
    gap: f64,
}

/// Settles the points and ranges of `solutions` (of the classified curve `source`, handle
/// `source_handle`, on `edge`) at which the two only come near each other: the ones that are
/// one place move to the closest approach, the others go (see the module docs). `tolerance`
/// is the intersection tolerance the solutions were found at.
///
/// # Errors
///
/// The kernel's cancellation or exhausted work limit. Any other failure of an evaluation or a drop leaves the
/// solution as it is.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settle_grazes<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    source: &Curve,
    source_handle: O,
    edge: &BoundaryEdge<O>,
    solutions: &mut Vec<Solution<O>>,
    tolerance: f64,
) -> Result<()> {
    if solutions.is_empty()
        || edge.seam.is_some()
        || !cc.native_material_contacts()
        || !(tolerance.is_finite() && tolerance > 0.0)
    {
        return Ok(());
    }
    let Some(target) = geometry.curve(edge.curve) else {
        return Ok(());
    };
    if core::ptr::eq(target, source) || source.dim() != 3 || target.dim() != 3 {
        return Ok(());
    }
    let mut kept: Vec<Solution<O>> = Vec::new();
    // where the grazes kept so far are: the solve may give one of them twice
    let mut placed: Vec<Point3> = Vec::new();
    for solution in core::mem::take(solutions) {
        let settled = settle_one(
            k,
            geometry,
            cc,
            (source, source_handle),
            (target, edge),
            &solution,
            tolerance,
        );
        match settled {
            Ok(Settled::Apart) => {}
            Ok(Settled::At(point, place)) => {
                if !placed.iter().any(|p| p.distance(place) <= tolerance) {
                    placed.push(place);
                    kept.push(*point);
                }
            }
            Err(err) if crate::boolean::api_brep::stopped(&err) => return Err(err),
            Ok(Settled::AsGiven) | Err(_) => kept.push(solution),
        }
    }
    *solutions = kept;
    Ok(())
}

/// What becomes of one solution.
enum Settled<O> {
    /// The rule does not apply: it stands as the solve gave it.
    AsGiven,
    /// The curve and the edge are apart there: no contact.
    Apart,
    /// They are one place: the solution at their closest approach, and its point on the curve.
    At(Box<Solution<O>>, Point3),
}

/// Settles one solution of [`settle_grazes`].
fn settle_one<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    (source, source_handle): (&Curve, O),
    (target, edge): (&Curve, &BoundaryEdge<O>),
    solution: &Solution<O>,
    tolerance: f64,
) -> Result<Settled<O>> {
    // which parameter is the curve's and which the edge's
    let (ci, ei) = match (solution.objects.first(), solution.objects.get(1)) {
        (Some(&Some(s)), Some(&Some(t))) if s == source_handle && t == edge.curve => (0, 1),
        (Some(&Some(t)), Some(&Some(s))) if s == source_handle && t == edge.curve => (1, 0),
        _ => return Ok(Settled::AsGiven),
    };
    let start = match solution.solution_type {
        SolutionType::SingleValue => (solution.start.param(ci)?, solution.start.param(ei)?),
        // the middle of the stretch: its ends are where the curves are the tolerance apart
        SolutionType::RangeOfValues => (
            0.5 * (solution.start.param(ci)? + solution.end.param(ci)?),
            0.5 * (solution.start.param(ei)? + solution.end.param(ei)?),
        ),
        _ => return Ok(Settled::AsGiven),
    };
    let floor = tolerance * TOUCH_FLOOR_SHARE;
    let given = source
        .evaluate_point(k, start.0)?
        .distance(target.evaluate_point(k, start.1)?);
    if given.is_nan() || given <= floor {
        return Ok(Settled::AsGiven);
    }
    // (the surfaces are read before the search, which costs more)
    let Some(surfaces) = surfaces_of(geometry, cc, edge)? else {
        return Ok(Settled::AsGiven);
    };
    let Some(found) = closest_approach(
        k,
        (source, &cc.interval()),
        (target, &edge.interval),
        start,
        tolerance,
    )?
    else {
        return Ok(Settled::AsGiven);
    };
    if found.gap <= floor {
        return Ok(Settled::AsGiven);
    }
    let (Some((on_curve, along)), Some((on_edge, edge_along))) = (
        point_and_tangent(k, source, found.source)?,
        point_and_tangent(k, target, found.target)?,
    ) else {
        return Ok(Settled::AsGiven);
    };
    if along.cross(edge_along).length() > COINCIDENT_TANGENT_SINE {
        return Ok(Settled::AsGiven);
    }
    let middle = (on_curve + on_edge) * 0.5;
    let Some(corners) = Corners::at(&surfaces, middle, along) else {
        return Ok(Settled::AsGiven);
    };
    if (corners.curve.distance(corners.edge) - found.gap).abs() > tolerance * TOUCH_END_SHARE {
        return Ok(Settled::AsGiven);
    }
    // Classify first, then choose the construction: the first operation keeps the
    // solver's solutions and records that the refused operation may need this rule.
    if !k.near_touches.resolve() {
        return Ok(Settled::AsGiven);
    }
    let reach = coincidence_reach_3d(
        k,
        src_zone_tol_3d_of(k, Some(cc)).max(cc.source_edge_zone.unwrap_or(0.0)),
        edge.zone_tol_3d,
        middle.max_dimension(),
    );
    if !corners.one_place(reach) {
        return Ok(Settled::Apart);
    }
    let mut point = *solution;
    point.solution_type = SolutionType::SingleValue;
    point.end = SolutionEnd::new();
    *point.start.param_mut(ci)? = found.source;
    *point.start.param_mut(ei)? = found.target;
    point.start.solution_value = found.gap;
    Ok(Settled::At(Box::new(point), on_curve))
}

/// The point of `curve` at `t` and its unit tangent there; `None` where the tangent vanishes.
fn point_and_tangent(k: &Kernel, curve: &Curve, t: f64) -> Result<Option<(Point3, Vec3)>> {
    let values = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&point), Some(&tangent)) = (values.first(), values.get(1)) else {
        return Ok(None);
    };
    let speed = tangent.length();
    Ok((speed.is_finite() && speed > EFF_ZERO).then(|| (point, tangent * (1.0 / speed))))
}

/// The closest approach of `source` to `target` about the solution `start`, where it lies
/// inside both: walking from the solution either way along the source, the curves are more
/// than `tolerance` apart before either of them ends (a closed curve has no end).
fn closest_approach(
    k: &Kernel,
    (source, source_interval): (&Curve, &Extent1d),
    (target, target_interval): (&Curve, &Extent1d),
    start: (f64, f64),
    tolerance: f64,
) -> Result<Option<Approach>> {
    let source_closed = source.is_closed(k, source_interval, 0.0)?;
    let target_closed = target.is_closed(k, target_interval, 0.0)?;
    let place = |t: f64| {
        if source_closed {
            source_interval.periodic_wrap(t)
        } else {
            t
        }
    };
    let values = source.evaluate(k, start.0, 1, true, false)?;
    let Some(speed) = values.get(1).map(|v| v.length()) else {
        return Ok(None);
    };
    let first = tolerance / speed;
    if !(first.is_finite() && first > 0.0) {
        return Ok(None);
    }
    let half = 0.5 * source_interval.length();
    let mut gap_at = |t: f64, guess: f64| {
        touch_gap(
            k,
            source,
            target,
            target_interval,
            place(t),
            guess,
            tolerance,
        )
    };
    let Some((gap, foot)) = gap_at(start.0, start.1)? else {
        return Ok(None);
    };
    let mut ends = [start.0; 2];
    for (end, way) in ends.iter_mut().zip([-1.0, 1.0]) {
        let (mut step, mut guess) = (first, foot);
        let mut parted = false;
        for _ in 0..WALK_STEPS {
            let t = start.0 + way * step;
            if step > half || (!source_closed && !source_interval.contains_value(t, 0.0)) {
                return Ok(None);
            }
            let Some((g, u)) = gap_at(t, guess)? else {
                return Ok(None);
            };
            if !target_closed && (u <= target_interval.min() || u >= target_interval.max()) {
                return Ok(None);
            }
            if g > tolerance {
                *end = t;
                parted = true;
                break;
            }
            guess = u;
            step *= 2.0;
        }
        if !parted {
            return Ok(None);
        }
    }
    let [lo, hi] = ends;
    let mut best = (start.0, gap, foot);
    golden_touch(&mut gap_at, lo, hi, &mut best)?;
    let (t, gap, u) = best;
    Ok(Some(Approach {
        source: place(t),
        target: u,
        gap,
    }))
}

/// The three surfaces of a graze.
struct Surfaces {
    /// The one the classified curve and the edge both lie on (the classifying face's).
    shared: Implicit,
    /// The other one through the classified curve.
    of_curve: Implicit,
    /// The other one through the edge.
    of_edge: Implicit,
}

/// The surfaces of the classified curve and of `edge`; `None` where one of them is not known,
/// or not a plane, cylinder, cone, sphere or torus.
fn surfaces_of<O: ClassObject>(
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
    edge: &BoundaryEdge<O>,
) -> Result<Option<Surfaces>> {
    let face_of = |handle: Option<O>| match geometry.topology_entity(handle?)? {
        (b, EntityRef::Face(f)) => Some((b, f)),
        _ => None,
    };
    let edge_of = |handle: O| match geometry.topology_entity(handle)? {
        (b, EntityRef::Edge(e)) => Some((b, e)),
        _ => None,
    };
    let (Some((brep, face)), Some((edge_brep, e))) = (face_of(cc.face), edge_of(edge.edge)) else {
        return Ok(None);
    };
    if !core::ptr::eq(brep, edge_brep) {
        return Ok(None);
    }
    let of_curve = if let Some((support, _)) = cc.native_foreign_support() {
        // an intersection curve of the classifying face with the other face's surface
        Some(support.implicit())
    } else if let Some(copied) = cc.source_edge {
        // an edge of the face that lies in the classifying one: the surface past that edge
        let (Some((partner_brep, partner)), Some((copied_brep, copied))) =
            (face_of(cc.tangency_partner), edge_of(copied))
        else {
            return Ok(None);
        };
        if !core::ptr::eq(partner_brep, copied_brep) {
            return Ok(None);
        }
        surface_past(partner_brep, copied, partner)?
    } else {
        None
    };
    let (Some(shared), Some(of_curve), Some(of_edge)) = (
        implicit_of(brep, face)?,
        of_curve,
        surface_past(brep, e, face)?,
    ) else {
        return Ok(None);
    };
    Ok(Some(Surfaces {
        shared,
        of_curve,
        of_edge,
    }))
}

/// The surface of the one other face at edge `e` of `face`; `None` where there is none, or
/// more than one.
fn surface_past(b: &Brep, e: EdgeId, face: FaceId) -> Result<Option<Implicit>> {
    let faces = crate::topology::edge::faces(b, e, None)?;
    if !faces.contains(&face) {
        return Ok(None);
    }
    let mut others = faces.into_iter().filter(|&f| f != face);
    match (others.next(), others.next()) {
        (Some(other), None) => implicit_of(b, other),
        _ => Ok(None),
    }
}

/// The implicit equation of face `f`'s surface, where it has an analytic kind.
fn implicit_of(b: &Brep, f: FaceId) -> Result<Option<Implicit>> {
    Ok(b.face(f)?
        .surface
        .as_ref()
        .and_then(AnalyticSupport::of)
        .map(|s| s.implicit()))
}

/// The triangle three surfaces make in the plane across their common tangent, about the
/// closest approach of two of their curves.
#[derive(Debug, Clone, Copy)]
struct Corners {
    /// Where the classified curve passes: the shared surface and the curve's other one.
    curve: Vec3,
    /// Where the edge passes: the shared surface and the edge's other one.
    edge: Vec3,
    /// Where the curve of the two other surfaces passes; `None` where they are parallel there.
    third: Option<Vec3>,
}

impl Corners {
    /// The corners about `middle`, relative to it, in the plane across the unit vector
    /// `along`. `None` where a surface has no normal there or is not tangent to `along`, or
    /// where one of the two curves given is no corner (its two surfaces are tangent there).
    fn at(surfaces: &Surfaces, middle: Point3, along: Vec3) -> Option<Self> {
        // each surface as a line of that plane: its normal there and its distance
        let line = |s: &Implicit| {
            let normal = s.unit_normal(middle)?;
            let tilt = normal.dot(along);
            if tilt.is_nan() || tilt.abs() > COINCIDENT_TANGENT_SINE {
                return None;
            }
            Some((normal - along * tilt, s.signed_distance(middle)))
        };
        // the point x with a . x = -sa and b . x = -sb, by the basis reciprocal to a and b
        let meet = |(a, sa): (Vec3, f64), (b, sb): (Vec3, f64)| {
            let det = along.dot(a.cross(b));
            if det.is_nan() || det.abs() <= EFF_ZERO {
                return None;
            }
            Some((b.cross(along) * -sa + along.cross(a) * -sb) * (1.0 / det))
        };
        let (shared, of_curve, of_edge) = (
            line(&surfaces.shared)?,
            line(&surfaces.of_curve)?,
            line(&surfaces.of_edge)?,
        );
        Some(Self {
            curve: meet(shared, of_curve)?,
            edge: meet(shared, of_edge)?,
            third: meet(of_curve, of_edge),
        })
    }

    /// Whether the classified curve and the edge are one place: within `reach` of each other,
    /// or each within it of the third corner.
    fn one_place(&self, reach: f64) -> bool {
        self.curve.distance(self.edge) <= reach
            || self
                .third
                .is_some_and(|x| self.curve.distance(x) <= reach && self.edge.distance(x) <= reach)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::math::det;

    /// The surfaces at a flat a gap `e` outside the rim, of radius 3.25 in z = 0, of a cone
    /// that opens upwards with the half angle `degrees`: the bottom, the cone and the flat.
    fn surfaces(e: f64, degrees: f64) -> [Implicit; 3] {
        let up = Vec3::new(0.0, 0.0, 1.0);
        [
            Implicit::Plane {
                origin: Vec3::ZERO,
                normal: up,
            },
            Implicit::Cone {
                origin: Vec3::ZERO,
                axis: up,
                radius: 3.25,
                tan_angle: det::tan(degrees * std::f64::consts::PI / 180.0),
            },
            Implicit::Plane {
                origin: Vec3::new(3.25 + e, 0.0, 0.0),
                normal: Vec3::new(1.0, 0.0, 0.0),
            },
        ]
    }

    /// The three answers of the three face pairs, each with another of the surfaces shared:
    /// the rim on the edge, the hyperbola on the edge, the hyperbola on the rim.
    fn answers(e: f64, degrees: f64) -> [bool; 3] {
        let [bottom, cone, flat] = surfaces(e, degrees);
        let along = Vec3::new(0.0, 1.0, 0.0);
        let middle = Vec3::new(3.25 + 0.5 * e, 0.0, 0.0);
        [
            (bottom, cone, flat),
            (flat, cone, bottom),
            (cone, flat, bottom),
        ]
        .map(|(shared, of_curve, of_edge)| {
            Corners::at(
                &Surfaces {
                    shared,
                    of_curve,
                    of_edge,
                },
                middle,
                along,
            )
            .unwrap()
            .one_place(1e-5)
        })
    }

    /// The corners are where the geometry has them: the rim a gap e inside the edge, the
    /// hyperbola's vertex e / tan(angle) above it.
    #[test]
    fn the_corners_are_the_rim_the_edge_and_the_hyperbola_s_vertex() {
        let e = 1.25e-5;
        let [shared, of_curve, of_edge] = surfaces(e, 60.0);
        let c = Corners::at(
            &Surfaces {
                shared,
                of_curve,
                of_edge,
            },
            Vec3::new(3.25, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        )
        .unwrap();
        let near = |p: Vec3, x: f64, z: f64| (p - Vec3::new(x, 0.0, z)).length() < 1e-12;
        assert!(near(c.curve, 0.0, 0.0), "{c:?}");
        assert!(near(c.edge, e, 0.0), "{c:?}");
        // tan 60 degrees = sqrt 3
        assert!(near(c.third.unwrap(), e, e / 3.0_f64.sqrt()), "{c:?}");
    }

    /// #37653: never two pairs one place and the third apart, whichever face pair is asked;
    /// and by hand at the tolerance 1e-5, for the gaps rim-edge e and hyperbola-edge
    /// h = e / tan(angle).
    #[test]
    fn two_of_the_three_curves_never_meet_without_the_third() {
        for degrees in [15.0, 30.0, 45.0, 60.0, 75.0] {
            for i in 1..=60 {
                let e = 5e-7 * (f64::from(i) + 0.25);
                let met = answers(e, degrees).iter().filter(|&&m| m).count();
                assert_ne!(met, 2, "{degrees} degrees, e = {e}");
            }
        }
        // 60 degrees: h = 0.577 e
        assert_eq!(answers(0.9e-5, 60.0), [true; 3]);
        assert_eq!(answers(1.05e-5, 60.0), [false, true, false]);
        assert_eq!(answers(1.25e-5, 60.0), [false, true, false]);
        assert_eq!(answers(1.9e-5, 60.0), [false; 3]);
        // 45 degrees: h = e
        assert_eq!(answers(0.8e-5, 45.0), [true; 3]);
        assert_eq!(answers(1.05e-5, 45.0), [false; 3]);
        // 30 degrees: h = 1.73 e
        assert_eq!(answers(0.98e-5, 30.0), [true, false, false]);
    }
}
