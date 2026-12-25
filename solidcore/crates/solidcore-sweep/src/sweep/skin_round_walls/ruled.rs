//! Not upstream: a loft's ruled walls between two arcs as the cylinder or cone they are.
//!
//! A wall ruled between two circular arcs is exactly a cylinder (equal radii) or a cone when the
//! arcs share an axis, start and end at the same angles about it and turn the same way: each
//! corner then moves along a ruling. The skin makes every wall a B-spline, which nothing
//! downstream takes for a round face, and not always that surface: where a section's curves are
//! joined smoothly it runs each arc at the speed of its neighbours, so two arcs beside lines of
//! different lengths are joined at different angles between their corners, and the wall sags
//! inside the cylinder its four edges lie on (tangency-labs/solidcraft#14421).
//!
//! So a wall is decided from its two arcs and its edges, each wall on its own, never from the
//! B-spline between them. Points on the arcs only propose the axis, the radii and the seam.
//! These decide:
//!
//! - each arc's control points lie in one plane square to the axis, so the arc does (its weights
//!   are positive);
//! - each corner lies on the ruling of its partner, and the arcs turn alike between them;
//! - every edge of the face lies on the cylinder or cone, by the closed-form enclosures of
//!   [`super::bound`]: with the plane, each arc is the circle there.
//!
//! All are held to [`ROUND_SHARE`] of the B-rep's tolerance, so the edges, which the walls and
//! caps beside it share, lie on the new surface where they are. Each edge is then written as the
//! circle or line it is there ([`exact_edge`]), as an extruded arc's wall has them: what reads a
//! wall's outline (an emboss across the wall's seam, an edit of its control net) takes it for the
//! plain wall it is. That surface ends where the
//! wall does, at its two arcs and its two rulings, as an extruded arc's does: the face is its
//! surface's whole box, which an operation that continues or edits a whole surface needs
//! ([`Surface::is_whole_box`]). It is never an inside-out surface: its normal points out from the
//! axis, as an extruded arc's does, and a face the B-spline turned the other way is turned over
//! instead. A wall whose arcs are
//! eccentric, turned or tilted against each other, any wall across more than two sections or
//! curved across them, and one whose replacement fails stay the B-spline they were.

use std::f64::consts::{PI, TAU};

use super::{bound, wrap, ROUND_SHARE};
use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::station::Nurbs;
use crate::curve::curve::p2::LINE_TYPE;
use crate::curve::curve::Curve;
use crate::curve::ellipse::{Ellipse, EllipseOptions};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{circumcentre_2d, det, Point3, Vec3};
use crate::nurbs::knots::Side;
use crate::surface::cone::Cone;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::sweep::skin_flat_walls::walls_replaced;
use crate::topology::brep::p2::with_reused_arena_env;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, face, Brep, EdgeId, FaceId};

/// Points taken along an arc for each of its control points, to propose its circle and to count
/// its turn: a multiple of 6, so that a third and a half of the way are among them.
const PER_POINT: usize = 12;

/// The least angle (radians) an open wall leaves free for the seam of its cylinder or cone.
const LEAST_GAP: f64 = 1e-3;

/// The steepest cone a wall takes: its radius changes by up to this times its height (a
/// semi-angle of 89.4 degrees). A flatter one is nearly a plane and stays a B-spline.
const MOST_SLOPE: f64 = 100.0;

/// Each of `faces` of `b` that is a ruled wall between two arcs of one cylinder or cone made that
/// surface, its edges the circles and lines they are there (see the module). Returns the faces
/// made round.
pub fn ruled_walls_as_round(k: &mut Kernel, b: &mut Brep, faces: &[FaceId]) -> Vec<FaceId> {
    let mut walls = Vec::new();
    let mut edges: Vec<(FaceId, EdgeId, Curve)> = Vec::new();
    for &f in faces {
        let Some(round) = round_surface(k, b, f) else {
            continue;
        };
        walls.push((f, round.surface, round.turn_over));
        for (e, curve) in round.edges {
            // (two round walls side by side share the ruling between them)
            if edges.iter().all(|(_, other, _)| *other != e) {
                edges.push((f, e, curve));
            }
        }
    }
    let made = walls_replaced(k, b, walls);
    edges.retain(|(f, _, _)| made.contains(f));
    edges_replaced(k, b, &edges);
    made
}

/// Each edge of `edges` given its curve, on one snapshot of `b`, or one at a time where that
/// fails: an edge whose curve cannot be replaced keeps the B-spline it has.
fn edges_replaced(k: &mut Kernel, b: &mut Brep, edges: &[(FaceId, EdgeId, Curve)]) {
    if edges.is_empty() {
        return;
    }
    let all = b.with_rollback(
        |b| {
            edges
                .iter()
                .try_for_each(|(_, e, curve)| replace_edge(k, b, *e, curve.clone()))
        },
        Result::is_ok,
    );
    if all.is_err() {
        for (_, e, curve) in edges {
            let _ = b.with_rollback(|b| replace_edge(k, b, *e, curve.clone()), Result::is_ok);
        }
    }
}

/// Edge `e` of `b` given the curve `new`, the same points in the same direction, and its UV trims
/// on the faces it bounds made again from it.
fn replace_edge(k: &mut Kernel, b: &mut Brep, e: EdgeId, new: Curve) -> Result<()> {
    with_reused_arena_env(k, b, |k, b, env| {
        edge::replace_3d_curve(b, e, Some(new), env)?;
        for eu in b.edge(e)?.edgeuses.clone() {
            b.edgeuse_mut(eu)?.uv_trim_curve = None;
        }
        for f in edge::faces(b, e, None)? {
            face::p3::create_uv_trim_curves_notified(k, b, f, true, None, Some(&mut *env))?;
        }
        Ok(())
    })
}

/// A wall as the cylinder or cone it is ([`round_surface`]).
struct Round {
    /// The bounded surface, its natural normal out from the axis.
    surface: Surface,
    /// Whether the B-spline's normal points the other way: the face is then turned over.
    turn_over: bool,
    /// The wall's edges that are not yet the circles and lines they are, with those.
    edges: Vec<(EdgeId, Curve)>,
}

/// A circle proposed through three points: its centre, its radius and its plane's unit normal.
#[derive(Clone, Copy)]
struct Circle {
    centre: Point3,
    radius: f64,
    normal: Vec3,
}

/// `v` as a unit vector; `None` for one too short to have a direction.
fn unit(v: Vec3) -> Option<Vec3> {
    let length = v.length();
    (length.is_finite() && length > 1e-12).then(|| v * (1.0 / length))
}

/// The circle through three points; `None` where they are on one line.
fn circle_through(p: Point3, q: Point3, r: Point3) -> Option<Circle> {
    let (a, b) = (q - p, r - p);
    let x = unit(a)?;
    let normal = unit(x.cross(unit(b)?))?;
    let y = normal.cross(x);
    let [cx, cy] = circumcentre_2d([0.0, 0.0], [a.dot(x), 0.0], [b.dot(x), b.dot(y)])?;
    let out = x * cx + y * cy;
    let radius = out.length();
    (radius.is_finite() && radius > 0.0).then_some(Circle {
        centre: p + out,
        radius,
        normal,
    })
}

/// One of the wall's two arcs: its control points and points along it.
struct Arc {
    net: Vec<Point3>,
    points: Vec<Point3>,
    /// Its last point is its first (within the bound the wall is held to).
    closed: bool,
}

impl Arc {
    fn point(&self, numerator: usize, denominator: usize) -> Option<Point3> {
        let last = self.points.len().checked_sub(1)?;
        self.points
            .get((last * numerator).checked_div(denominator)?)
            .copied()
    }

    fn circle(&self) -> Option<Circle> {
        let first = self.point(0, 1)?;
        if self.closed {
            circle_through(first, self.point(1, 3)?, self.point(2, 3)?)
        } else {
            circle_through(first, self.point(1, 2)?, self.point(1, 1)?)
        }
    }

    /// How far it turns right-handed about `axis` through `centre` from its first point.
    fn turn(&self, centre: Point3, axis: Vec3) -> Option<f64> {
        let first = *self.points.first()? - centre;
        let x = unit(first - axis * first.dot(axis))?;
        let y = axis.cross(x);
        let mut turned = 0.0;
        for p in &self.points {
            let w = *p - centre;
            turned += wrap(det::atan2(w.dot(y), w.dot(x)) - turned);
        }
        Some(turned)
    }
}

/// The B-spline wall's two arcs, first and last across it; `None` where it is not ruled between
/// two sections.
fn arcs_of(k: &Kernel, surface: &Surface, most: f64) -> Option<[Arc; 2]> {
    let SurfaceKind::BSpline(spline) = surface.kind() else {
        return None;
    };
    let net = Nurbs::of(spline).ok()?;
    if (net.p, net.nu) != (1, 2) {
        return None;
    }
    let mut points = Vec::new();
    for at in 0..net.nu * net.nv {
        let c = |o: usize| net.pw.get(4 * at + o).copied();
        let (p, w) = (Vec3::new(c(0)?, c(1)?, c(2)?), c(3)?);
        if w.is_nan() || w <= 0.0 {
            return None;
        }
        points.push(p * (1.0 / w));
    }
    let domain = surface.natural_uv_domain_with_nurb(k).ok()?;
    let steps = net.nv * PER_POINT;
    let arc = |across: f64, net: &[Point3]| -> Option<Arc> {
        let points: Vec<Point3> = (0..=steps)
            .map(|j| {
                let uv = domain.evaluate(across, j as f64 / steps as f64);
                surface.evaluate_point(k, uv).ok()
            })
            .collect::<Option<_>>()?;
        let closed = (*points.last()? - *points.first()?).length() <= most;
        Some(Arc {
            net: net.to_vec(),
            points,
            closed,
        })
    };
    Some([
        arc(0.0, points.get(..net.nv)?)?,
        arc(1.0, points.get(net.nv..)?)?,
    ])
}

/// The curve `curve` over `interval`, proved on the cylinder or cone `round` (its B-spline form
/// `net`), as the circle or line it is there: a circle about the axis where its control points lie
/// in the plane of one of the wall's ends (0 or `height` up the axis), else the line where it is a
/// segment (a ruling). It starts and ends where `curve` does and runs the same way. `None` for a
/// curve that is written so already, one that is neither, and an edge that is part of its curve.
fn exact_edge(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    net: &NurbsCurve,
    round: &bound::Cylinder,
    height: f64,
    most: f64,
) -> Option<Curve> {
    let whole = curve.natural_interval();
    if curve.is_analytic() || whole.min() != interval.min() || whole.max() != interval.max() {
        return None;
    }
    // (`NurbsCurve::of` takes positive weights only)
    let level = |at: f64| {
        (0..net.n).all(|i| {
            let c = |o: usize| net.pw.get(4 * i + o).copied();
            let (Some(x), Some(y), Some(z), Some(w)) = (c(0), c(1), c(2), c(3)) else {
                return false;
            };
            let p = Vec3::new(x, y, z) * (1.0 / w);
            ((p - round.origin).dot(round.axis) - at).abs() <= most
        })
    };
    let Some(at) = [0.0, height].into_iter().find(|&at| level(at)) else {
        return curve
            .create_analytic_curve(k, interval)
            .ok()?
            .filter(|c| c.is_kind_of(LINE_TYPE));
    };
    let steps = net.n * PER_POINT;
    let points: Vec<Point3> = (0..=steps)
        .map(|j| {
            let t = interval.evaluate(j as f64 / steps as f64);
            curve.evaluate_point(k, t).ok()
        })
        .collect::<Option<_>>()?;
    let (first, last) = (*points.first()?, *points.last()?);
    let arc = Arc {
        net: Vec::new(),
        closed: (last - first).length() <= most,
        points,
    };
    let centre = round.origin + round.axis * at;
    let turn = arc.turn(centre, round.axis)?;
    let sweep = if arc.closed {
        360.0
    } else {
        turn.abs().to_degrees()
    };
    let out = first - centre;
    let x = unit(out - round.axis * out.dot(round.axis))?;
    let y = if turn > 0.0 {
        round.axis.cross(x)
    } else {
        x.cross(round.axis)
    };
    let circle = Ellipse::new_circle(
        k,
        centre,
        x,
        y,
        Extent1d::from_raw(0.0, sweep),
        round.radius + round.slope * at,
        &EllipseOptions::default(),
    )
    .ok()?;
    let circle = Curve::from(circle);
    let ends = circle.natural_interval();
    let starts = circle.evaluate_point(k, ends.min()).ok()?;
    let stops = circle.evaluate_point(k, ends.max()).ok()?;
    ((starts - first).length() <= 2.0 * most && (stops - last).length() <= 2.0 * most)
        .then_some(circle)
}

/// The bounded cylinder or cone that face `f` of `b` is a ruled wall of ([`Round`]); `None` where
/// that is not proved.
fn round_surface(k: &Kernel, b: &Brep, f: FaceId) -> Option<Round> {
    let most = b.tolerance() * ROUND_SHARE;
    if !(most.is_finite() && most > 0.0) {
        return None;
    }
    let surface = b.face(f).ok()?.surface.as_ref()?;
    let arcs = arcs_of(k, surface, most)?;
    let [low, high] = &arcs;
    let circles = [low.circle()?, high.circle()?];
    let [c0, c1] = circles;
    let between = c1.centre - c0.centre;
    // The axis by the line through the centres and by the wider arc's plane: the one that holds
    // the direction better first, the centres' line on a tall wall, the plane on a wide one.
    let wide = if c0.radius < c1.radius { c1 } else { c0 };
    let square = if wide.normal.dot(between) < 0.0 {
        -wide.normal
    } else {
        wide.normal
    };
    let through = unit(between).unwrap_or(square);
    let axes = if between.length() > wide.radius {
        [through, square]
    } else {
        [square, through]
    };
    axes.into_iter()
        .find_map(|axis| round_about(k, b, f, surface, &arcs, &circles, axis, most))
}

/// [`round_surface`] about `axis` through the first arc's centre.
fn round_about(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    [low, high]: &[Arc; 2],
    [c0, c1]: &[Circle; 2],
    axis: Vec3,
    most: f64,
) -> Option<Round> {
    let origin = c0.centre;
    let height = (c1.centre - origin).dot(axis);
    let grows = c1.radius - c0.radius;
    let (radius, slope) = if grows.abs() <= 0.5 * most {
        (0.5 * (c0.radius + c1.radius), 0.0)
    } else {
        (c0.radius, grows / height)
    };
    if !(height > b.tolerance() && slope.abs() <= MOST_SLOPE) {
        return None;
    }
    // each arc in its plane square to the axis
    let level = |arc: &Arc, at: f64| {
        arc.net
            .iter()
            .all(|p| ((*p - origin).dot(axis) - at).abs() <= most)
    };
    if !(level(low, 0.0) && level(high, height)) {
        return None;
    }
    // each corner on its partner's ruling, and the arcs turning alike between them
    let ruling = |from: &Point3, to: &Point3| {
        let w = *from - origin;
        unit(w - axis * w.dot(axis)).is_some_and(|x| {
            let to = *to - origin;
            to.dot(x) > 0.0 && to.dot(axis.cross(x)).abs() <= most
        })
    };
    if !(ruling(low.points.first()?, high.points.first()?)
        && ruling(low.points.last()?, high.points.last()?))
    {
        return None;
    }
    // (turns between the same two rulings differ by whole turns)
    let turn = low.turn(origin, axis)?;
    if (high.turn(origin, axis)? - turn).abs() > 1.0 || low.closed != high.closed {
        return None;
    }
    // the seam: the ruling a closed wall starts and ends at; an open one is held clear of the
    // middle of what it leaves free
    let gap = TAU - turn.abs();
    let turns_right = if low.closed {
        gap.abs() <= LEAST_GAP
    } else {
        gap >= LEAST_GAP
    };
    if !turns_right {
        return None;
    }
    let start = *low.points.first()? - origin;
    let x0 = unit(start - axis * start.dot(axis))?;
    let x = if low.closed {
        x0
    } else {
        let (sin, cos) = det::sin_cos(0.5 * turn + PI);
        x0 * cos + axis.cross(x0) * sin
    };
    let y = axis.cross(x);
    // every edge on the cylinder or cone, an open wall's clear of the seam
    let round = bound::Cylinder {
        origin,
        axis,
        radius,
        slope,
    };
    let mut budget = bound::PIECE_BUDGET;
    let mut edges = Vec::new();
    for e in face_edges(b, f).ok()? {
        let record = b.edge(e).ok()?;
        let curve = record.curve.as_ref()?;
        let spline = curve.bspline_part(k).ok()??;
        let net = NurbsCurve::of(&spline).ok()?;
        for piece in &bound::curve_pieces(&net)? {
            let on = bound::within(piece, &round, most, &mut budget);
            let clear = low.closed || bound::clear_of(piece, origin, x, y, &mut budget);
            if !(on && clear) {
                return None;
            }
        }
        if let Some(exact) = exact_edge(k, curve, &record.interval, &net, &round, height, most) {
            edges.push((e, exact));
        }
    }
    // which side: the B-spline's normal along the round surface's (out from the axis) or against
    let middle = surface
        .natural_uv_domain_with_nurb(k)
        .ok()?
        .evaluate(0.5, 0.5);
    let w = surface.evaluate_point(k, middle).ok()? - origin;
    let out = unit(unit(w - axis * w.dot(axis))? - axis * slope)?;
    let side = surface
        .evaluate_normal(k, middle, Side::Left, Side::Left)
        .ok()?
        .dot(out);
    if side.is_nan() || side.abs() < 0.5 {
        return None;
    }
    // the wall and no more: from the first ruling right-handed about the axis to the last
    let (from, sweep) = if low.closed {
        (x0, 360.0)
    } else if turn > 0.0 {
        (x0, turn.to_degrees())
    } else {
        let end = *low.points.last()? - origin;
        (unit(end - axis * end.dot(axis))?, -turn.to_degrees())
    };
    let across = axis.cross(from);
    let surface = if slope == 0.0 {
        Cone::new_cylinder_bounded(
            origin, from, across, radius, 0.0, sweep, height, false, false, false,
        )
    } else {
        Cone::new_bounded(
            origin, from, across, radius, c1.radius, 0.0, sweep, height, false, false, false,
        )
    };
    Some(Round {
        surface: Surface::from(surface),
        turn_over: side < 0.0,
        edges,
    })
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use crate::curve::curve::Curve;
    use crate::kernel::Kernel;
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::math::{det, Point3};
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::surface::surface::p2::SurfaceKind;
    use crate::sweep::api_surfaces::create_loft_primitive;
    use crate::sweep::skin_ends::{SkinEnd, SkinStarts};
    use crate::topology::brep::validation::{check_brep, CheckLevel};
    use crate::topology::topology_traverser::face_edges;

    /// The arc of radius `r` about `(x, 0)` at height `z`, from `a0` to `a1` degrees.
    fn arc(x: f64, z: f64, r: f64, a0: f64, a1: f64) -> Curve {
        Curve::from(create_arc(Point3::new(x, 0.0, z), r, a0, a1).expect("arc"))
    }

    /// The sector of radius `r` about `(x, 0)` at height `z` from `a0` to `a1` degrees: the arc,
    /// and the lines to its centre and back.
    fn sector(x: f64, z: f64, r: f64, a0: f64, a1: f64) -> Vec<Curve> {
        let at = |a: f64| {
            let (sin, cos) = det::sin_cos(a.to_radians());
            Point3::new(x + r * cos, r * sin, z)
        };
        let centre = Point3::new(x, 0.0, z);
        vec![
            arc(x, z, r, a0, a1),
            Curve::from(create_line_segment(at(a1), centre).expect("line")),
            Curve::from(create_line_segment(centre, at(a0)).expect("line")),
        ]
    }

    /// The capped loft through `sections`, each circle started where it was drawn from: its side
    /// walls that are cylinders, cones and B-splines, and its volume, once the B-rep check
    /// passes.
    fn loft(sections: &[Vec<Curve>]) -> ([usize; 3], f64) {
        let mut k = Kernel::default();
        let counts: Vec<usize> = sections.iter().map(Vec::len).collect();
        let refs: Vec<Option<&Curve>> = sections.iter().flatten().map(Some).collect();
        let starts = SkinStarts {
            align_circle_seams: false,
            ..SkinStarts::default()
        };
        let ends = [SkinEnd::Free; 2];
        let skin =
            create_loft_primitive(&mut k, &counts, &refs, 3, true, ends, starts).expect("loft");
        let mut brep = skin.brep;
        let mut walls = [0; 3];
        for f in skin.side_faces {
            let face = brep.face(f).expect("face");
            if matches!(
                face.surface.as_ref().expect("surface").kind(),
                SurfaceKind::Cone(_)
            ) {
                // a round wall's edges are its circles and lines, as an extruded arc's are
                for e in face_edges(&brep, f).expect("edges") {
                    let curve = brep.edge(e).expect("edge").curve.as_ref().expect("curve");
                    assert!(curve.is_analytic(), "an edge of a round wall is a spline");
                }
            }
            match face.surface.as_ref().expect("surface").kind() {
                SurfaceKind::Cone(c) if c.is_cylinder() => walls[0] += 1,
                SurfaceKind::Cone(_) => walls[1] += 1,
                SurfaceKind::BSpline(_) => walls[2] += 1,
                _ => {}
            }
        }
        let check = check_brep(&mut k, &mut brep, CheckLevel::Level2).expect("check");
        let failures: Vec<_> = check.failures().collect();
        assert!(failures.is_empty(), "the loft fails: {failures:?}");
        let volume = brep_volume_default(&k, &mut brep, 1e-9).expect("volume");
        (walls, volume)
    }

    fn near(got: f64, want: f64) {
        assert!((got - want).abs() < 1e-7 * want, "{got} vs {want}");
    }

    /// Circles of radius 10 and 5, 10 apart on one axis: one cone, 10 pi / 3 (100 + 25 + 50),
    /// whichever comes first. Of radius 10 and 10: one cylinder, pi 100 10.
    #[test]
    fn circles_on_one_axis_have_a_cone_or_cylinder_wall() {
        for (r0, r1) in [(10.0, 5.0), (5.0, 10.0)] {
            let (walls, volume) = loft(&[
                vec![arc(0.0, 0.0, r0, 0.0, 360.0)],
                vec![arc(0.0, 10.0, r1, 0.0, 360.0)],
            ]);
            assert_eq!(walls, [0, 1, 0], "{r0} to {r1}");
            near(volume, 10.0 * PI / 3.0 * 175.0);
        }
        let (walls, volume) = loft(&[
            vec![arc(0.0, 0.0, 10.0, 0.0, 360.0)],
            vec![arc(0.0, 10.0, 10.0, 0.0, 360.0)],
        ]);
        assert_eq!(walls, [1, 0, 0]);
        near(volume, 1000.0 * PI);
    }

    /// Circles that are no cylinder's or cone's keep the B-spline. Eccentric ones (the second
    /// about x = 2, or 0.001): each section is still a circle, of radius 10 - 5 t, so the volume
    /// is the cone's. Two of radius 10 drawn from a quarter turn apart: the point at angle a
    /// goes to a + 90 degrees, so the section at t has radius 10 sqrt((1 - t)^2 + t^2) and the
    /// volume is 100 pi 10 (1/3 + 1/3), a hyperboloid's. Turned by 0.01 degrees it sags
    /// 10 (1 - cos 0.005 degrees) = 3.8e-8 inside the cylinder at most, but its corners are 0.0017
    /// off each other's rulings.
    #[test]
    fn eccentric_and_turned_circles_keep_a_spline_wall() {
        for x in [2.0, 0.001] {
            let (walls, volume) = loft(&[
                vec![arc(0.0, 0.0, 10.0, 0.0, 360.0)],
                vec![arc(x, 10.0, 5.0, 0.0, 360.0)],
            ]);
            assert_eq!(walls, [0, 0, 1], "centres {x} apart");
            near(volume, 10.0 * PI / 3.0 * 175.0);
        }
        let (walls, volume) = loft(&[
            vec![arc(0.0, 0.0, 10.0, 0.0, 360.0)],
            vec![arc(0.0, 10.0, 10.0, -270.0, 90.0)],
        ]);
        assert_eq!(walls, [0, 0, 1]);
        near(volume, 2000.0 * PI / 3.0);
        let (walls, _) = loft(&[
            vec![arc(0.0, 0.0, 10.0, 0.0, 360.0)],
            vec![arc(0.0, 10.0, 10.0, -359.99, 0.01)],
        ]);
        assert_eq!(walls, [0, 0, 1]);
    }

    /// Each wall on its own: a sector of 90 degrees (radius 10 to 5, 10 high) has one cone, a
    /// quarter of the whole's volume, and so has one of 350 degrees; its second section turned
    /// 5 degrees, or moved 1 along x, leaves the wall on the arcs a B-spline.
    #[test]
    fn a_sectors_arc_wall_is_a_cone_where_its_corners_run_along_rulings() {
        let whole = 10.0 * PI / 3.0 * 175.0;
        for turn in [90.0, 350.0] {
            let (walls, volume) = loft(&[
                sector(0.0, 0.0, 10.0, 0.0, turn),
                sector(0.0, 10.0, 5.0, 0.0, turn),
            ]);
            assert_eq!(walls, [0, 1, 0], "{turn} degrees");
            near(volume, whole * turn / 360.0);
        }
        let turned = loft(&[
            sector(0.0, 0.0, 10.0, 0.0, 90.0),
            sector(0.0, 10.0, 5.0, 5.0, 95.0),
        ]);
        assert_eq!(turned.0[..2], [0, 0]);
        let moved = loft(&[
            sector(0.0, 0.0, 10.0, 0.0, 90.0),
            sector(1.0, 10.0, 5.0, 0.0, 90.0),
        ]);
        assert_eq!(moved.0, [0, 0, 1]);
    }

    /// A smooth loft through three circles in line (radius 10, 7.5 and 5) is not ruled between
    /// two of them: its wall stays the B-spline across all three.
    #[test]
    fn a_wall_through_three_sections_stays_a_spline() {
        let (walls, _) = loft(&[
            vec![arc(0.0, 0.0, 10.0, 0.0, 360.0)],
            vec![arc(0.0, 5.0, 7.5, 0.0, 360.0)],
            vec![arc(0.0, 10.0, 5.0, 0.0, 360.0)],
        ]);
        assert_eq!(walls, [0, 0, 1]);
    }
}
