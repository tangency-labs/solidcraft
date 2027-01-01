//! What a curved feature keeps one distance from ([`Core`]), and the point of it nearest a point;
//! and the balls a turned one is the outside of ([`Spine`]), and where another feature comes
//! nearest them ([`nearest_to_balls`]).
//!
//! The point of one feature nearest another feature's core is the one that faces that feature.
//! Two features a hair apart are far from each other's cores, so a search between a feature and
//! a core comes to rest in a round or two where one between the features themselves hardly moves.

use crate::UnitVec3;
use cad_values::{Plane, Vec3};

use crate::det::DetMath as _;
use crate::helix::axial_extent;
use crate::least::dips;
use crate::plane_geom::PlaneGeom as _;
use crate::vec_geom::Vec3Geom as _;

/// What a feature keeps one distance from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Core {
    /// A sphere's centre.
    Point(Vec3),
    /// A cylinder's axis, without ends.
    Line {
        /// A point on the line.
        origin: Vec3,
        /// Its direction.
        axis: UnitVec3,
    },
    /// The circle in the middle of a torus's tube.
    Ring {
        /// The circle's centre.
        center: Vec3,
        /// The direction square to its plane.
        axis: UnitVec3,
        /// The circle's radius.
        radius: f64,
    },
    /// A plane parallel to a plane face.
    Plane {
        /// A point on the plane.
        point: Vec3,
        /// Its normal.
        normal: UnitVec3,
    },
}

impl Core {
    /// The point of the core nearest `p`. `None` on a ring's axis, where all its points are as
    /// near.
    #[must_use]
    pub fn nearest(&self, p: Vec3) -> Option<Vec3> {
        match *self {
            Core::Point(c) => Some(c),
            Core::Line { origin, axis } => Some(origin + axis * (p - origin).dot(axis.vec())),
            Core::Ring {
                center,
                axis,
                radius,
            } => {
                let w = p - center;
                UnitVec3::new(w - axis * w.dot(axis.vec())).map(|out| center + out * radius)
            }
            Core::Plane { point, normal } => Some(p - normal * (p - point).dot(normal.vec())),
        }
    }
}

/// The centres of the balls that a turned surface is the outside of, with their radii: along the
/// axis of a cylinder or a cone, or round the circle in the middle of a torus's tube.
///
/// What reaches into none of the balls is as far from the surface as from the ball it comes
/// nearest: the least, along the spine, of its distance from the centre less the radius. So the
/// distance is a function of one parameter, also from a cone, which has no [`Core`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spine {
    /// Straight from the first end to the second, the radius growing evenly.
    Axis {
        /// The first and the last ball's centre.
        ends: [Vec3; 2],
        /// Their radii.
        balls: [f64; 2],
    },
    /// Round a circle, each ball of one radius.
    Ring {
        /// The circle's centre.
        center: Vec3,
        /// The direction square to its plane.
        axis: UnitVec3,
        /// The circle's radius.
        radius: f64,
        /// The balls' radius.
        ball: f64,
    },
}

impl Spine {
    /// That of the part of a cylinder as far along its axis as `points` go. `None` with no points,
    /// or one that is not finite.
    #[must_use]
    pub fn of_cylinder(
        origin: Vec3,
        axis: UnitVec3,
        radius: f64,
        points: &[[f64; 3]],
    ) -> Option<Spine> {
        let heights = axial_extent(origin.into(), axis.vec().into(), points)?;
        Some(Spine::Axis {
            ends: heights.map(|h| origin + axis * h),
            balls: [radius; 2],
        })
    }

    /// That of the part of a cone as far along `axis`, which points into it from its apex, as
    /// `points` go. The ball touching the cone all round its circle at height `h` is centred
    /// `h / cos² half_angle` up, where the circle's normals meet. `None` as for a cylinder.
    #[must_use]
    pub fn of_cone(
        apex: Vec3,
        axis: UnitVec3,
        half_angle: f64,
        points: &[[f64; 3]],
    ) -> Option<Spine> {
        let heights = axial_extent(apex.into(), axis.vec().into(), points)?;
        let (s, c) = half_angle.det_sin_cos();
        let up = heights.map(|h| h.max(0.0) / (c * c));
        Some(Spine::Axis {
            ends: up.map(|h| apex + axis * h),
            balls: up.map(|h| h * s),
        })
    }

    /// The parameters it runs over: 0 to 1, or once round.
    #[must_use]
    pub fn range(&self) -> [f64; 2] {
        match self {
            Spine::Axis { .. } => [0.0, 1.0],
            Spine::Ring { .. } => [0.0, std::f64::consts::TAU],
        }
    }

    /// The ball at parameter `t`: its centre and its radius.
    #[must_use]
    pub fn ball(&self, t: f64) -> Option<(Vec3, f64)> {
        match *self {
            Spine::Axis {
                ends: [a, b],
                balls: [ra, rb],
            } => Some((a + (b - a) * t, ra + (rb - ra) * t)),
            Spine::Ring {
                center,
                axis,
                radius,
                ball,
            } => {
                // Square to the axis as given, however near an axis of the coordinates it is.
                let x = axis.vec().any_perp();
                let y = axis.vec().cross(x);
                let (s, c) = t.det_sin_cos();
                Some((center + (x * c + y * s) * radius, ball))
            }
        }
    }
}

/// The points of a feature where it comes nearest a row of balls, one for each place along the row
/// where its distance from the ball there is least ([`dips`], with `samples` readings). `ball`
/// gives the centre and the radius at a parameter in `range`: a [`Spine`]'s, or the points of a
/// curve as balls of no radius. `nearest` gives the feature's point nearest a point. The ends of
/// the range count, so a closed row may give the place at its start too, where the distance only
/// goes on falling past it.
///
/// None where the feature reaches more than `inside` into a ball: it crosses the surface the balls
/// are the inside of, or faces that surface's hollow side, and its distance from the centres says
/// nothing of the gap.
#[must_use]
pub fn nearest_to_balls(
    ball: &dyn Fn(f64) -> Option<(Vec3, f64)>,
    range: [f64; 2],
    samples: u32,
    nearest: &dyn Fn(Vec3) -> Option<Vec3>,
    inside: f64,
) -> Vec<Vec3> {
    let gap = |t: f64| {
        let (center, radius) = ball(t)?;
        Some(nearest(center)?.dist(center) - radius)
    };
    let least = dips(&gap, range, samples);
    if least.iter().any(|&(_, gap)| gap < -inside) {
        return Vec::new();
    }
    least
        .into_iter()
        .filter_map(|(t, _)| nearest(ball(t)?.0))
        .collect()
}

/// Most times a step is doubled in one round of [`stride`]: from the shortest step that is not
/// yet at rest, `1e-10` of the larger body, to past its whole size.
const STRIDE_DOUBLINGS: usize = 34;

/// The point of a feature nearest `core`, from `start`, a point where rounds between the two
/// still move. `size` is the larger body's, `rounds` the most rounds to take. `project` gives the
/// feature's point nearest a point and the hint for its next call, from the hint of the call
/// before. `None` when no point nearer the core is found.
///
/// A rod lying along the top of a ring leaves it with the fourth power of the way along it, so a
/// round moves the point by the third power of the way still to go, and no number of rounds gets
/// there. Each round here is followed by rounds begun ever further on the same way, twice as far
/// each time, for as long as they come no further from the core than rounding. Of all the points,
/// the one nearest the core is kept.
#[must_use]
pub fn stride<H: Copy>(
    core: &Core,
    start: (Vec3, H),
    size: f64,
    rounds: usize,
    project: impl Fn(Vec3, H) -> Option<(Vec3, H)>,
) -> Option<Vec3> {
    let round = |from: Vec3, hint: H| {
        let (on, hint) = project(core.nearest(from)?, hint)?;
        let off = core.nearest(on)?.dist(on);
        off.is_finite().then_some((on, off, hint))
    };
    let (p, hint) = start;
    // A short step brings less than the rounding of the distance: it is no reason to stop.
    let rounding = 8.0 * f64::EPSILON * size.max(p.len());
    let mut best = (p, core.nearest(p)?.dist(p), hint);
    for _ in 0..rounds {
        let (at, least, near) = best;
        let Some(next) = round(at, near) else { break };
        let step = next.0 - at;
        if step.len() <= 1e-10 * size {
            break;
        }
        let (mut tried, mut ahead) = (next, step);
        for left in (0..STRIDE_DOUBLINGS).rev() {
            if tried.1 > best.1 + rounding {
                break;
            }
            if tried.1 < best.1 {
                best = tried;
            }
            if left == 0 {
                break;
            }
            let Some(further) = round(at + step + ahead, tried.2) else {
                break;
            };
            tried = further;
            ahead = ahead * 2.0;
        }
        if best.1 >= least {
            break;
        }
    }
    let (at, ..) = best;
    (at != p).then_some(at)
}

/// Whether the step from `b` to `a` goes the way `gap` does: two features met at `a` and `b` lie
/// the same way round as where they are `gap` apart. `false` where the points meet.
#[must_use]
pub fn same_way_round(a: Vec3, b: Vec3, gap: Vec3) -> bool {
    (a - b).dot(gap) > 0.0
}

/// Whether the unit normals `a` and `b` point the same way: the cosine of the angle between them
/// is at least `least_cos`.
#[must_use]
pub fn normals_agree(a: Vec3, b: Vec3, least_cos: f64) -> bool {
    a.dot(b) >= least_cos
}

/// Whether a path turns a corner where one piece of it ends and the next begins: their tangents
/// there, `a` and `b` (of any length, both the way the path runs), are at least `angle` radians
/// apart. `false` where a tangent has no length or is not finite.
#[must_use]
pub fn turns_a_corner(a: Vec3, b: Vec3, angle: f64) -> bool {
    let cosine = crate::affine::direction_cosine([a.x, a.y, a.z], [b.x, b.y, b.z]);
    cosine.is_some_and(|c| c <= crate::det::cos(angle))
}

/// A face at an edge, read at one point of the edge.
#[derive(Clone, Copy, Debug)]
pub struct Wall<'a> {
    /// Its unit normal.
    pub normal: Vec3,
    /// The edge's tangent, of any length.
    pub along: Vec3,
    /// The other faces at the edge: the unit normal of each, and whether it lies left of the edge,
    /// seen along `along` with that normal up.
    pub beside: &'a [(Vec3, bool)],
}

/// Whether two walls lean alike from what they stand on: a face beside the one runs on into a face
/// beside the other (the cosine between those two normals is over `least_cos`), and both walls stand at
/// one angle to it and to the same side, down from its edge or up (the cosines and the sines of those
/// angles are less than `tol` apart).
#[must_use]
pub fn lean_alike(a: Wall<'_>, b: Wall<'_>, least_cos: f64, tol: f64) -> bool {
    let lean = |w: Wall<'_>, (top, left): (Vec3, bool)| {
        // Out of that face across the edge: a wall going down from it faces that way.
        let out = w.along.cross(top).normalized()?;
        let sine = w.normal.dot(if left { out } else { -out });
        Some((w.normal.dot(top), sine))
    };
    a.beside.iter().any(|m| {
        b.beside.iter().any(|o| {
            let leans = lean(a, *m).zip(lean(b, *o));
            m.0.dot(o.0) > least_cos
                && leans.is_some_and(|(p, q)| (p.0 - q.0).abs() < tol && (p.1 - q.1).abs() < tol)
        })
    })
}

/// Whether two directions point against each other, more than a right angle apart.
#[must_use]
pub fn opposed(a: Vec3, b: Vec3) -> bool {
    a.dot(b) < 0.0
}

/// Whether all of `points` lie more than `tol` in front of `plane`, on the side its normal points
/// to (`true`), or all more than `tol` behind it (`false`). `None` where they lie on both sides,
/// where one is on the plane, and without points.
pub fn all_ahead(plane: &Plane, points: &[Vec3], tol: f64) -> Option<bool> {
    let side = |p: &Vec3| {
        let ahead = (*p - plane.origin).dot(plane.normal());
        (ahead.abs() > tol).then_some(ahead > 0.0)
    };
    let first = side(points.first()?)?;
    points
        .iter()
        .all(|p| side(p) == Some(first))
        .then_some(first)
}

/// Whether every straight way from a point of `from`, a section in `plane`, to a point of `to`
/// goes off to one side of that plane by more than `share` of its length. The sideways steps are
/// bounded from above, about the middle of `from`, and taken half as long again, as the control
/// points of an arc lie farther out than the arc. `false` without points.
pub fn runs_off(plane: &Plane, from: &[Vec3], to: &[Vec3], share: f64) -> bool {
    if from.is_empty() || to.is_empty() {
        return false;
    }
    let normal = plane.normal();
    let middle = from.iter().fold(Vec3::ZERO, |sum, p| sum + *p) * (1.0 / from.len() as f64);
    let off = |p: &Vec3| (*p - plane.origin).dot(normal).abs();
    let round = from.iter().map(|p| p.dist(middle)).fold(0.0, f64::max);
    let past = |p: &Vec3| {
        let step = *p - middle;
        (step - normal * step.dot(normal)).len()
    };
    let sideways = 1.5 * (round + to.iter().map(past).fold(0.0, f64::max));
    // The way's own share of its length only grows with the distance off the plane.
    let least = to.iter().map(off).fold(f64::INFINITY, f64::min);
    least > share * (least * least + sideways * sideways).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn directions_past_a_right_angle_are_opposed() {
        let x = v(1.0, 0.0, 0.0);
        assert!(opposed(x, v(-1.0, 0.0, 0.0)) && opposed(x, v(-0.1, 5.0, 0.0)));
        assert!(!opposed(x, x) && !opposed(x, v(0.0, 1.0, 0.0)) && !opposed(x, v(0.1, 5.0, 0.0)));
    }

    #[test]
    fn points_are_ahead_of_a_plane_only_all_together() {
        let plane = Plane::from_normal(v(0.0, 0.0, 1.0), v(0.0, 0.0, 1.0)).unwrap();
        let (up, on, down) = (v(5.0, 0.0, 3.0), v(1.0, 1.0, 1.0), v(0.0, 2.0, 0.5));
        assert_eq!(all_ahead(&plane, &[up, up], 1e-6), Some(true));
        assert_eq!(all_ahead(&plane, &[down], 1e-6), Some(false));
        for none in [&[up, down][..], &[up, on], &[on, up], &[]] {
            assert_eq!(all_ahead(&plane, none, 1e-6), None, "{none:?}");
        }
        // 0.5 behind the plane is within a tolerance of 1.
        assert_eq!(all_ahead(&plane, &[down], 1.0), None);
    }

    #[test]
    fn a_way_runs_off_a_plane_by_its_share() {
        let plane = Plane::from_normal(Vec3::ZERO, v(0.0, 0.0, 1.0)).unwrap();
        let from = [v(-1.0, 0.0, 0.0), v(1.0, 0.0, 0.0)];
        // Sideways at most 1.5 * (1 + 3) = 6, 8 off the plane: 8 of 10.
        for up in [8.0, -8.0] {
            let to = [v(3.0, 0.0, up), v(-3.0, 0.0, up)];
            assert!(runs_off(&plane, &from, &to, 0.79) && !runs_off(&plane, &from, &to, 0.81));
        }
        assert!(!runs_off(&plane, &from, &[], 0.1) && !runs_off(&plane, &[], &from, 0.1));
        assert!(!runs_off(&plane, &from, &from, 0.0));
    }

    #[test]
    fn each_core_gives_its_nearest_point() {
        let z = UnitVec3::Z;
        assert_eq!(
            Core::Point(v(1.0, 2.0, 3.0)).nearest(v(9.0, 9.0, 9.0)),
            Some(v(1.0, 2.0, 3.0))
        );
        let line = Core::Line {
            origin: v(1.0, 2.0, 3.0),
            axis: z,
        };
        assert_eq!(line.nearest(v(4.0, 6.0, 10.0)), Some(v(1.0, 2.0, 10.0)));
        // On the line itself: the point is its own nearest.
        assert_eq!(line.nearest(v(1.0, 2.0, -5.0)), Some(v(1.0, 2.0, -5.0)));
        let plane = Core::Plane {
            point: v(0.0, 0.0, -100.0),
            normal: z,
        };
        assert_eq!(plane.nearest(v(4.0, 6.0, 10.0)), Some(v(4.0, 6.0, -100.0)));
        let ring = Core::Ring {
            center: v(0.0, 0.0, 1.0),
            axis: z,
            radius: 10.0,
        };
        // (3, 4) is 5 from the axis: the ring's point on that side is (6, 8).
        let near = ring.nearest(v(3.0, 4.0, 7.0)).unwrap();
        assert!(near.dist(v(6.0, 8.0, 1.0)) < 1e-12, "{near:?}");
        assert_eq!(ring.nearest(v(0.0, 0.0, 7.0)), None);
    }

    /// A torus's tube of radius 2 round a ring of radius 10 about (0, 0, 1), square to a 2-3-6
    /// direction: every ball is 10 from the centre and square to the axis, and half a turn on lies
    /// across the centre.
    #[test]
    fn a_rings_balls_go_round_at_its_radius() {
        let center = v(0.0, 0.0, 1.0);
        let axis = UnitVec3::new(v(2.0, 3.0, 6.0)).unwrap();
        let ring = Spine::Ring {
            center,
            axis,
            radius: 10.0,
            ball: 2.0,
        };
        assert_eq!(ring.range(), [0.0, std::f64::consts::TAU]);
        for turn in [0.0, 0.7, 2.0, 4.5] {
            let (p, ball) = ring.ball(turn).unwrap();
            assert_eq!(ball, 2.0);
            assert!((p.dist(center) - 10.0).abs() < 1e-12, "{turn}: {p:?}");
            assert!((p - center).dot(axis.vec()).abs() < 1e-12, "{turn}: {p:?}");
            let (across, _) = ring.ball(turn + std::f64::consts::PI).unwrap();
            assert!(((p + across) * 0.5).dist(center) < 1e-12, "{turn}: {p:?}");
        }
    }

    /// A ring of radius 1000 whose axis leans by about 1e-6 from -Z, each way: a ball that went
    /// round -Z itself would be up to 1000 * 1e-6 = 1e-3 out of the ring's plane. All of them are
    /// in it, a quarter turn is square to the start, and they go round the axis the right way.
    #[test]
    fn a_rings_balls_stay_in_its_plane_when_its_axis_is_nearly_minus_z() {
        let center = v(5.0, -7.0, 2.0);
        for lean in [(1e-6, 0.0), (0.0, 1e-6), (-6e-7, 8e-7), (0.0, 0.0)] {
            let axis = UnitVec3::new(v(lean.0, lean.1, -1.0)).unwrap();
            let ring = Spine::Ring {
                center,
                axis,
                radius: 1000.0,
                ball: 2.0,
            };
            let out = |turn: f64| ring.ball(turn).unwrap().0 - center;
            for turn in [0.0, 0.7, 2.0, 4.5] {
                let p = out(turn);
                assert!(p.dot(axis.vec()).abs() < 1e-9, "{lean:?}, {turn}: {p:?}");
                assert!((p.len() - 1000.0).abs() < 1e-9, "{lean:?}, {turn}: {p:?}");
            }
            let quarter = out(0.0).cross(out(std::f64::consts::FRAC_PI_2)) * 1e-6;
            assert!(quarter.dist(axis.vec()) < 1e-12, "{lean:?}: {quarter:?}");
        }
    }

    /// A cone 3 wide for each 4 up, its lines 3-4-5: at height 16 its circle has radius 12. The
    /// line square to the cone there meets the axis at height 25, as (12, 9) is square to (3, -4)
    /// turned up, and is √(12² + 9²) = 15 long. At height 8 it is half of that. A cylinder's balls
    /// have its own radius.
    #[test]
    fn an_axis_has_the_balls_that_touch_the_surface_all_round() {
        let near = |a: (Vec3, f64), b: (Vec3, f64)| {
            assert!(a.0.dist(b.0) < 1e-12 && (a.1 - b.1).abs() < 1e-12, "{a:?}");
        };
        let axis = UnitVec3::new(v(0.0, 0.0, 1.0)).unwrap();
        let half_angle = 0.75_f64.det_atan2(1.0);
        // Points of the cone at heights 16 and 8 from its apex: how far out they are doesn't matter.
        let on_cone = [[12.0, 0.0, 17.0], [0.0, -6.0, 9.0], [0.0, 9.0, 13.0]];
        let cone = Spine::of_cone(v(0.0, 0.0, 1.0), axis, half_angle, &on_cone).unwrap();
        assert_eq!(cone.range(), [0.0, 1.0]);
        near(cone.ball(0.0).unwrap(), (v(0.0, 0.0, 13.5), 7.5));
        near(cone.ball(1.0).unwrap(), (v(0.0, 0.0, 26.0), 15.0));
        near(cone.ball(0.5).unwrap(), (v(0.0, 0.0, 19.75), 11.25));
        let origin = v(1.0, 0.0, 0.0);
        let ends = [[4.0, 0.0, 6.0], [1.0, 3.0, -2.0]];
        let cylinder = Spine::of_cylinder(origin, axis, 3.0, &ends).unwrap();
        near(cylinder.ball(0.25).unwrap(), (v(1.0, 0.0, 0.0), 3.0));
        assert_eq!(Spine::of_cylinder(origin, axis, 3.0, &[]), None);
        assert_eq!(Spine::of_cone(origin, axis, 0.5, &[[f64::NAN; 3]]), None);
    }

    /// The point nearest `p` of the 90° cone that opens up from the origin: a point `r` out and `z`
    /// up is nearest the cone's line on its side at `(r + z) / 2` out and as far up.
    fn on_countersink(p: Vec3) -> Option<Vec3> {
        let r = (p.x * p.x + p.y * p.y).sqrt();
        let to = 0.5 * (r + p.z);
        (r > 0.0).then(|| v(p.x * to / r, p.y * to / r, to))
    }

    /// A rim of radius 6 at height 6.02 whose centre is 0.01 to one side in a 90° countersink comes
    /// nearest it on that side, 6.01 out: at (6.01 + 6.02) / 2 = 6.015 out and up, (6.02 - 6.01) /
    /// √2 = 0.01 / √2 away.
    #[test]
    fn a_rim_in_a_countersink_faces_it_on_the_side_it_is_moved_to() {
        for (x, y) in [(1.0, 0.0), (-0.6, 0.8), (0.28, -0.96)] {
            let rim = |t: f64| {
                let (s, c) = t.det_sin_cos();
                Some((v(0.01 * x + 6.0 * c, 0.01 * y + 6.0 * s, 6.02), 0.0))
            };
            let turn = [0.0, std::f64::consts::TAU];
            let at = nearest_to_balls(&rim, turn, 32, &on_countersink, 1e-9);
            // The nearest of them: the rim's start may be given as well.
            let gap = |q: &Vec3| q.dist(rim_point_facing(*q, (0.01 * x, 0.01 * y)));
            let near = at.iter().min_by(|p, q| gap(p).total_cmp(&gap(q))).unwrap();
            // The least of a gap that changes by 1e-2 over the turn is known to about
            // √(1e-16 / 1e-2) = 1e-7 of a turn, 1e-6 along the rim.
            let want = v(6.015 * x, 6.015 * y, 6.015);
            assert!(near.dist(want) < 1e-5, "({x}, {y}): {near:?}");
            assert!(
                (gap(near) - 0.01 * 0.5_f64.sqrt()).abs() < 1e-12,
                "({x}, {y}): {near:?}"
            );
        }
    }

    /// The point nearest `q` of the rim of radius 6 at height 6.02 about `center`.
    fn rim_point_facing(q: Vec3, center: (f64, f64)) -> Vec3 {
        let (x, y) = (q.x - center.0, q.y - center.1);
        let r = (x * x + y * y).sqrt();
        v(center.0 + 6.0 * x / r, center.1 + 6.0 * y / r, 6.02)
    }

    /// A rod of radius 2 along Z from 0 to 10, and a point 5 out at height 4: it faces the rod from
    /// where it is. A point 1 out is inside the rod by 1, and faces it nowhere.
    #[test]
    fn what_reaches_into_the_balls_faces_them_nowhere() {
        let rod = Spine::of_cylinder(
            Vec3::ZERO,
            UnitVec3::Z,
            2.0,
            &[[2.0, 0.0, 0.0], [2.0, 0.0, 10.0]],
        )
        .unwrap();
        let faces = |p: Vec3, inside: f64| {
            nearest_to_balls(&|t| rod.ball(t), rod.range(), 32, &|_| Some(p), inside)
        };
        assert_eq!(
            faces(v(3.0, 4.0, 4.0), 1e-9),
            [v(3.0, 4.0, 4.0)],
            "outside, 3 away"
        );
        assert!(faces(v(1.0, 0.0, 4.0), 1e-9).is_empty());
        assert_eq!(faces(v(1.0, 0.0, 4.0), 1.5).len(), 1, "no deeper than that");
        // On the rod to rounding is not in it.
        assert_eq!(faces(v(2.0 - 1e-12, 0.0, 4.0), 1e-9).len(), 1);
    }

    #[test]
    fn growing_steps_reach_the_top_of_a_ring_along_a_rod() {
        // A rod of radius 50 whose axis runs along Y, 100 above the ring's middle circle at
        // (300, 0, 0): the rod's point nearest that circle is its underside there, (300, 0, 50).
        let ring = Core::Ring {
            center: v(0.0, 0.0, 0.0),
            axis: UnitVec3::Z,
            radius: 300.0,
        };
        let on_rod = |p: Vec3, calls: u32| {
            let axis = v(300.0, p.y, 100.0);
            UnitVec3::new(p - axis).map(|out| (axis + out * 50.0, calls + 1))
        };
        let start = v(300.0, 45.0, 50.0);
        // Plain rounds are still a tenth of the way off after 32 of them, and more.
        let mut p = start;
        for _ in 0..32 {
            p = on_rod(ring.nearest(p).unwrap(), 0).unwrap().0;
        }
        assert!(p.y > 5.0, "{p:?}");
        let end = stride(&ring, (start, 0), 800.0, 32, on_rod).unwrap();
        assert!(end.dist(v(300.0, 0.0, 50.0)) < 1.0, "{end:?}");
        // The rod is 50 from the circle: the gap to a ring of tube radius 50 is 0.
        let off = ring.nearest(end).unwrap().dist(end);
        assert!((off - 50.0).abs() < 1e-10, "{off}");
        // Already there, or where the feature has no nearest point: nothing nearer is found.
        assert_eq!(
            stride(&ring, (v(300.0, 0.0, 50.0), 0), 800.0, 32, on_rod),
            None
        );
        assert_eq!(stride(&ring, (start, 0), 800.0, 32, |_, _| None), None);
    }

    #[test]
    fn the_way_round_turns_where_the_features_cross() {
        let gap = v(0.0, 0.0, 0.5);
        assert!(same_way_round(v(0.0, 0.0, 1.0), v(0.1, 0.0, 0.0), gap));
        assert!(!same_way_round(v(0.0, 0.0, -1.0), v(0.1, 0.0, 0.0), gap));
        assert!(!same_way_round(v(1.0, 1.0, 1.0), v(1.0, 1.0, 1.0), gap));
    }

    #[test]
    fn a_path_turns_a_corner_from_the_angle_on() {
        let x = v(3.0, 0.0, 0.0);
        // Straight on, whatever the lengths, and 1e-4 rad off it: no corner.
        assert!(!turns_a_corner(x, v(0.5, 0.0, 0.0), 1e-3));
        assert!(!turns_a_corner(x, v(1.0, 1e-4, 0.0), 1e-3));
        // 1e-2 rad off, square to it, and straight back: a corner.
        assert!(turns_a_corner(x, v(1.0, 1e-2, 0.0), 1e-3));
        assert!(turns_a_corner(x, v(0.0, 0.0, 2.0), 1e-3));
        assert!(turns_a_corner(x, v(-1.0, 0.0, 0.0), 1e-3));
        // No tangent, no corner.
        assert!(!turns_a_corner(x, v(0.0, 0.0, 0.0), 1e-3));
    }

    #[test]
    fn walls_lean_alike_from_the_face_they_share() {
        // A square top with its edges run anticlockwise, the top on their left: along y at its x side,
        // then along -x at its y side.
        let (x, y, up) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0));
        let alike = |a: Vec3, b: Vec3, tops: [(Vec3, bool); 2]| {
            let at = |normal, along, beside| Wall {
                normal,
                along,
                beside,
            };
            let (a, b) = (at(a, v(0.0, 2.0, 0.0), &tops[..1]), at(b, -x, &tops[1..]));
            lean_alike(a, b, 0.999, 1e-6)
        };
        let under = [(up, true), (up, true)];
        // Two upright walls going down, and two that lean by the same angle (0.6, 0.8).
        assert!(alike(x, y, under));
        let (leans, leans_too) = (v(0.6, 0.0, 0.8), v(0.0, 0.6, 0.8));
        assert!(alike(leans, leans_too, under));
        // One upright and one leaning, as a wall beside a chamfer, and one going down and one going up.
        assert!(!alike(x, leans_too, under));
        assert!(!alike(x, -y, under));
        assert!(!alike(leans, v(0.0, -0.6, 0.8), under));
        // The second edge told from the other side of it: the top on its right, so -y goes down there.
        assert!(alike(x, -y, [(up, true), (up, false)]));
        // No face that runs on into the other's.
        assert!(!alike(x, y, [(up, true), (x, true)]));
    }

    #[test]
    fn normals_agree_down_to_the_least_cosine() {
        let x = v(1.0, 0.0, 0.0);
        assert!(normals_agree(x, x, 1.0));
        // (0.6, 0.8, 0) is a unit vector: its cosine with x is 1 * 0.6 = 0.6.
        let turned = v(0.6, 0.8, 0.0);
        assert!(normals_agree(x, turned, 0.5));
        assert!(!normals_agree(x, turned, 0.99));
        // Opposite normals have a cosine of -1.
        assert!(!normals_agree(x, v(-1.0, 0.0, 0.0), 0.99));
    }
}
