//! How far a constant round's band reaches from its edge, in closed form: two rounds whose edges
//! lie farther apart than that do not meet, whatever their size below the one asked.
//!
//! Upstream: not in SMLib. [`super::fit_size::bands_meet_at`] finds the size at which two bands
//! on a face meet by a search over both edges. A blend of a plate of holes has a pair of bands
//! for each two of its edges, and nearly all of them lie far apart: each was searched in full
//! (32 sections and a ball through each) to find nothing.
//!
//! The proof. A ball of radius `r` on two flat faces that meet at a straight edge touches each
//! `w = r / tan(a / 2)` from the edge, `a` the angle between the faces; on a flat face and a
//! round wall square to it, `w = r` from their rim. The search looks for a ball of the first
//! edge's round and one of the second's, both of radius at most `r`, that touch the shared face
//! at one point `q`, abreast of a point of each edge. That point lies within `w` of the first edge
//! and within the other's `w` of the second, so where the edges are farther apart than the two
//! together there is none.
//!
//! A chamfer whose two offsets are one ball's is searched with that ball, as a round is, so the
//! proof is the same. (Two chamfers that [`super::planar_bands`] sizes are not searched.)
//!
//! Only what this proves is left out ([`BandReach::apart_from`]), with as much room again for the
//! tolerances the search solves to. An edge that is a spline is read as the line or the circle it
//! draws. Any other blend (a curved or a sloped wall, any other edge, a rail rolled onto another
//! face, a varying radius) has no [`BandReach`] and is searched.

use super::ball_regular::{
    bspline_segment_on, constant_radii, nurb_is_coaxial_circle, rolls_a_ball, section_symmetry,
    SectionSymmetry,
};
use super::SolverObject;
use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, Brep};

/// How far off its faces an edge may lie, of its round's radius: a thousandth moves a rail by
/// about as much, far inside the room [`BandReach::apart_from`] leaves.
const OFF_ITS_FACES: f64 = 1.0e-3;

/// The least sine squared of the angle between two flat faces whose round is bounded here: at a
/// flatter or a sharper edge the band is hundreds of radii wide, or its width is mostly rounding.
const LEAST_SINE_SQUARED: f64 = 1.0e-4;

/// Everything within `radius` of the segment between two points (one point, for a rim's disc).
#[derive(Debug, Clone, Copy)]
struct Hull {
    ends: [Point3; 2],
    radius: f64,
}

impl Hull {
    /// A lower bound of the distance between the two hulls (`0` where none is proved).
    fn gap(&self, other: &Self) -> f64 {
        let between =
            gap_seen_from(self.ends, other.ends).max(gap_seen_from(other.ends, self.ends));
        (between - self.radius - other.radius).max(0.0)
    }
}

/// A lower bound of the distance between the segments `a` and `b`: how far `b` lies past `a`'s
/// ends along `a`, and how far it stays from `a`'s line, together.
fn gap_seen_from(a: [Point3; 2], b: [Point3; 2]) -> f64 {
    let [from, to] = a;
    let run = to - from;
    let length = run.length();
    let along = if length > 0.0 {
        run * (1.0 / length)
    } else {
        Vec3::new(0.0, 0.0, 0.0)
    };
    // each end of `b` along `a` and across it
    let [(s0, r0), (s1, r1)] = b.map(|p| {
        let d = p - from;
        let s = d.dot(along);
        (s, d - along * s)
    });
    let past = (s0.min(s1) - length).max(-(s0.max(s1))).max(0.0);
    // the nearest `b` comes to `a`'s line: the segment `r0 r1` to the origin
    let step = r1 - r0;
    let squared = step.dot(step);
    let at = if squared > 0.0 {
        (-r0.dot(step) / squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    crate::math::det::hypot(past, (r0 + step * at).length())
}

/// How far the band of a constant round reaches from its edge ([module docs](self)).
#[derive(Debug, Clone, Copy)]
pub(super) struct BandReach {
    /// The round's radius.
    radius: f64,
    /// The farthest a rail of that radius, or of a smaller one, lies from the edge.
    width: f64,
    /// The tolerance the round's sections are solved to.
    tolerance: f64,
    /// Where the edge lies.
    edge: Hull,
}

impl BandReach {
    /// The reach of `solver`'s band, where it is a ball of one radius on its edge's own two
    /// faces, both flat along a straight edge, or a flat face and a round wall at their rim.
    ///
    /// # Errors
    /// Those of the topology lookups and the evaluations of the edge's ends.
    pub(super) fn of(
        k: &crate::kernel::Kernel,
        target: &Brep,
        solver: &SolverObject,
    ) -> Result<Option<Self>> {
        let (rolls, law) = rolls_a_ball(solver);
        let base = solver.base();
        if !rolls
            || law
            || base.rolled_faces.iter().any(Option::is_some)
            || base.rolled_edges.iter().any(Option::is_some)
        {
            return Ok(None);
        }
        let (Some(radii), Some(s0), Some(s1), Some(edgeuse)) = (
            constant_radii(solver),
            base.surface(0)?,
            base.surface(1)?,
            base.edgeuse(0)?,
        ) else {
            return Ok(None);
        };
        // the search sets both balls back to the first offset's size when it is done: left out
        // only where that changes nothing, to the last bit
        let offsets = [s0.surface.offset_distance(), s1.surface.offset_distance()];
        let radius = offsets[0].abs();
        let as_set = offsets
            .iter()
            .zip(&base.orientations)
            .zip(&radii)
            .all(|((&d, &o), &r)| d.to_bits() == (radius * o).to_bits() && r == radius);
        if !as_set || !radius.is_finite() {
            return Ok(None);
        }
        let Some(e) = eu::edge(target, edgeuse)? else {
            return Ok(None);
        };
        let Some(curve) = edge::evaluation_curve(target, e)? else {
            return Ok(None);
        };
        let ivl = edge::interval(target, e)?;
        let faces = [s0.surface.base_surface(), s1.surface.base_surface()];
        let slack = OFF_ITS_FACES * radius;
        let found = match (section_symmetry(solver, &curve, &ivl)?, curve.kind()) {
            (Some(SectionSymmetry::Translational), CurveKind::Line(_)) => {
                let ends = [
                    curve.evaluate_point(k, ivl.min())?,
                    curve.evaluate_point(k, ivl.max())?,
                ];
                width_between_planes(faces, ends, radius, slack)
                    .map(|width| (width, Hull { ends, radius: 0.0 }))
            }
            // a straight spline runs between the farthest of its control points
            (Some(SectionSymmetry::Translational), CurveKind::BSpline(spline)) => {
                straight_spline_ends(spline, &ivl).and_then(|ends| {
                    width_between_planes(faces, ends, radius, slack)
                        .map(|width| (width, Hull { ends, radius: 0.0 }))
                })
            }
            (Some(SectionSymmetry::Rotational { center, axis }), CurveKind::Ellipse(circle)) => {
                let rim = circle.canonical().radius_x;
                rim_of_a_round_wall(faces, center, axis, rim, slack).then_some((
                    radius,
                    Hull {
                        ends: [center; 2],
                        radius: rim,
                    },
                ))
            }
            (_, CurveKind::BSpline(spline)) => {
                rim_as_a_spline(faces, spline, &ivl, slack).map(|(center, rim)| {
                    (
                        radius,
                        Hull {
                            ends: [center; 2],
                            radius: rim,
                        },
                    )
                })
            }
            _ => None,
        };
        Ok(found.map(|(width, edge)| Self {
            radius,
            width,
            tolerance: base.approx_tol_3d,
            edge,
        }))
    }

    /// Whether the two bands are proved not to meet at any size up to the one they have: their
    /// edges lie farther apart than twice both widths, twice what the proof needs. `false` for
    /// two sizes, and where nothing is proved.
    pub(super) fn apart_from(&self, other: &Self) -> bool {
        let reach = 2.0 * (self.width + other.width) + self.tolerance + other.tolerance;
        self.radius.to_bits() == other.radius.to_bits() && self.edge.gap(&other.edge) > reach
    }
}

/// The two control points of a straight `spline` over `ivl` that lie farthest apart along it: the
/// spline's weights are positive (`section_symmetry` found it straight), so it runs between them.
fn straight_spline_ends(spline: &BSplineCurve, ivl: &Extent1d) -> Option<[Point3; 2]> {
    let part = bspline_segment_on(spline, ivl)?;
    let points: Vec<Point3> = part.cpts().iter().map(|p| p.to_euclid_and_w().0).collect();
    let (first, last) = (*points.first()?, *points.last()?);
    let along = |p: &Point3| (*p - first).dot(last - first);
    let by_run = |p: &&Point3, q: &&Point3| along(p).total_cmp(&along(q));
    Some([
        *points.iter().min_by(by_run)?,
        *points.iter().max_by(by_run)?,
    ])
}

/// The centre and the radius of the rim that `spline` draws over `ivl` where a flat face of `faces`
/// meets a round wall square to it, all within `slack`. A part far from the origin is off by its
/// coordinates' rounding, more than the exact symmetry `section_symmetry` asks for.
fn rim_as_a_spline(
    faces: [&Surface; 2],
    spline: &BSplineCurve,
    ivl: &Extent1d,
    slack: f64,
) -> Option<(Point3, f64)> {
    let ([SurfaceKind::Plane(plane), SurfaceKind::Cone(wall)]
    | [SurfaceKind::Cone(wall), SurfaceKind::Plane(plane)]) = faces.map(Surface::kind)
    else {
        return None;
    };
    let wall = wall.canonical();
    let axis = wall.origin.z_axis().unitize().ok()?;
    let (at, normal, _) = plane.is_planar();
    let center = wall.origin.origin() + axis * (at - wall.origin.origin()).dot(axis);
    let part = bspline_segment_on(spline, ivl)?;
    let start = part.cpts().first()?.to_euclid_and_w().0 - center;
    (normal.cross(axis).length() <= EFF_ZERO
        && rim_of_a_round_wall(faces, center, axis, wall.radius, slack)
        && nurb_is_coaxial_circle(&part, center, axis, slack / (1.0 + wall.radius))
        && start.dot(axis).abs() <= slack
        && (start.length() - wall.radius).abs() <= slack)
        .then_some((center, wall.radius))
}

/// How far from the straight edge between `ends` a ball of `radius` touches the two flat `faces`,
/// both of which hold the edge within `slack`: `radius / tan(a / 2)` for the angle `a` between
/// them. The larger of that and the same for the angle beside it, so the side of the faces the
/// ball lies on is not asked.
fn width_between_planes(
    faces: [&Surface; 2],
    ends: [Point3; 2],
    radius: f64,
    slack: f64,
) -> Option<f64> {
    let [n0, n1] = faces.map(|face| {
        let SurfaceKind::Plane(plane) = face.kind() else {
            return None;
        };
        let (at, normal, _) = plane.is_planar();
        ends.iter()
            .all(|&p| (p - at).dot(normal).abs() <= slack)
            .then_some(normal)
    });
    let cosine = n0?.dot(n1?).abs();
    let sine_squared = 1.0 - cosine * cosine;
    (sine_squared >= LEAST_SINE_SQUARED).then(|| radius * (1.0 + cosine) / sine_squared.sqrt())
}

/// Whether `faces` are a flat face square to `axis` and a round wall about it that meet, within
/// `slack`, at the circle of radius `rim` about `center`.
fn rim_of_a_round_wall(
    faces: [&Surface; 2],
    center: Point3,
    axis: Vec3,
    rim: f64,
    slack: f64,
) -> bool {
    let [f0, f1] = faces.map(Surface::kind);
    let ((SurfaceKind::Plane(plane), SurfaceKind::Cone(wall))
    | (SurfaceKind::Cone(wall), SurfaceKind::Plane(plane))) = (f0, f1)
    else {
        return false;
    };
    // `section_symmetry` found the plane square to the axis and the wall about it
    let (at, _, _) = plane.is_planar();
    let wall = wall.canonical();
    wall.semi_angle_deg == 0.0
        && (wall.radius - rim).abs() <= slack
        && (center - at).dot(axis).abs() <= slack
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::kernel::Kernel;
    use crate::nurbs::math::CPoint;
    use crate::primitive::api_curves::create_arc;
    use crate::primitive::api_primitives::create_cylinder;
    use crate::surface::plane::Plane;
    use crate::topology::face::p2::surface;

    fn point(ends: [[f64; 3]; 2]) -> [Point3; 2] {
        ends.map(Point3::from_array)
    }

    /// The least distance between two segments by a fine grid, never less than the true one.
    fn sampled(a: [Point3; 2], b: [Point3; 2]) -> f64 {
        let on = |[p, q]: [Point3; 2], i: u32| p + (q - p) * (f64::from(i) / 200.0);
        (0..=200)
            .flat_map(|i| (0..=200).map(move |j| (i, j)))
            .map(|(i, j)| on(a, i).distance(on(b, j)))
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn the_gap_between_two_edges_is_never_more_than_their_distance() {
        let segments = [
            [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
            [[0.0, 3.0, 0.0], [10.0, 3.0, 0.0]],
            [[12.0, 5.0, 0.0], [20.0, 9.0, 0.0]],
            [[5.0, -4.0, 0.0], [5.0, 4.0, 0.0]],
            [[-9.0, -7.0, 0.0], [-2.0, 1.0, 0.0]],
            [[3.0, 2.0, 6.0], [4.0, -8.0, 2.0]],
            [[14.0, 0.0, 0.0], [11.0, 0.0, 0.0]],
            [[7.0, 7.0, 0.0], [7.0, 7.0, 0.0]],
        ]
        .map(point);
        for (i, &a) in segments.iter().enumerate() {
            for (j, &b) in segments.iter().enumerate() {
                let hull = |ends| Hull { ends, radius: 0.0 };
                let gap = hull(a).gap(&hull(b));
                let true_or_more = sampled(a, b);
                assert!(
                    gap <= true_or_more + 1.0e-12,
                    "{i} {j}: {gap} {true_or_more}"
                );
                assert!(
                    gap >= 0.5 * true_or_more - 0.1,
                    "{i} {j}: the bound says something: {gap} {true_or_more}"
                );
            }
        }
    }

    #[test]
    fn bands_are_apart_only_past_twice_their_widths_and_at_one_size() {
        let reach = |y: f64, radius: f64| BandReach {
            radius,
            width: radius,
            tolerance: 0.0,
            edge: Hull {
                ends: point([[0.0, y, 0.0], [10.0, y, 0.0]]),
                radius: 0.0,
            },
        };
        assert!(!reach(0.0, 1.0).apart_from(&reach(2.0, 1.0)));
        assert!(!reach(0.0, 1.0).apart_from(&reach(4.0, 1.0)));
        assert!(reach(0.0, 1.0).apart_from(&reach(4.01, 1.0)));
        assert!(!reach(0.0, 1.0).apart_from(&reach(40.0, 1.5)));
        assert!(!reach(0.0, 1.0).apart_from(&reach(f64::NAN, 1.0)));
    }

    /// A straight spline runs back past its ends where its control points do; the hull holds it all.
    #[test]
    fn a_straight_spline_runs_between_its_farthest_control_points() {
        let at = |x: f64| CPoint::new(x, 2.0 * x, 1.0, 1.0);
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let spline =
            BSplineCurve::from_data(3, 2, 5, 2, &[at(1.0), at(-3.0), at(4.0)], &knots).unwrap();
        let whole = Extent1d::from_min_max(0.0, 1.0);
        assert_eq!(
            straight_spline_ends(&spline, &whole),
            Some(point([[-3.0, -6.0, 1.0], [4.0, 8.0, 1.0]]))
        );
    }

    /// A rounded corner's rim far from the origin is the wall's circle within the blend's slack; an
    /// arc of another radius, of another centre or off the flat face is none.
    #[test]
    fn a_spline_is_a_rim_only_where_it_draws_the_walls_circle() {
        let mut k = Kernel::default();
        let centre = Point3::new(142.3, 36.7, 10.0);
        let flat = Surface::from(
            Plane::create_canonical(&Axis2Placement::new(centre, Vec3::X, Vec3::Y)).unwrap(),
        );
        let hole = create_cylinder(&mut k, Point3::new(142.3, 36.7, 0.0), 2.0, 10.0).unwrap();
        let wall = hole
            .faces()
            .ids()
            .filter_map(|f| surface(&hole, f).unwrap())
            .find(|s| matches!(s.kind(), SurfaceKind::Cone(_)))
            .unwrap()
            .clone();
        let rim = |centre: Point3, radius: f64| {
            let arc = create_arc(centre, radius, 90.0, 180.0).unwrap();
            let ivl = Curve::from(arc.clone()).natural_interval();
            rim_as_a_spline([&flat, &wall], &arc, &ivl, 1.0e-3)
        };
        let (found, radius) = rim(centre, 2.0).expect("the wall's rim");
        assert!(found.distance(centre) <= 1.0e-9 && (radius - 2.0).abs() <= 1.0e-12);
        assert!(rim(centre, 2.1).is_none(), "another radius");
        for off in [Vec3::X * 0.1, Vec3::Z * 0.1] {
            assert!(rim(centre + off, 2.0).is_none(), "off by {off:?}");
        }
    }
}
