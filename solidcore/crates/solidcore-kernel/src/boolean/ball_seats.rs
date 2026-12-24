//! Not upstream (tangency-labs/solidcraft#33616): two whole balls whose surfaces meet in a
//! circle beside a pole of either, or that lie a hair apart, are turned about their own centres
//! for the boolean, so that the poles of both lie on the line through the centres
//! ([`BallPair`]).
//!
//! **The case.** Two balls of radius 5, the second moved `d` along y, their poles on z. Their
//! surfaces meet in the circle in the plane `y = d / 2`, which passes `d / 2` from all four
//! poles and runs as near to both seams from end to end (each seam is a half great circle in
//! `y = 0` or `y = d`). At `d = 3e-5` the circle's intervals ended on one pole of each ball,
//! 3e-5 apart and so never one vertex (`find_or_create_proto_vertex_crossing`,
//! `topology/proto_topology/p3.rs`, a rule that is right), and no piece of the circle was
//! imprinted. At other distances from 1.02e-5 to 1e-3 the circle became an edge beside the
//! seams, or its image in the sphere's parameters turned half a turn within `d` of a pole, and
//! the body failed the check. The same two balls moved apart along z, the poles' own line, are
//! built right at every one of these distances.
//!
//! **Why turning is right.** A ball turned about its centre is the same ball: its poles and its
//! seam are where the surface's parameters start and end, not features of the body
//! (docs/booleans.md, "Seams and poles"). So the operands, and with them the exact answer, are
//! unchanged, and which way the balls lie apart no longer decides what the boolean sees. With
//! the poles of both on the centre line the circle is a circle of latitude on each: it keeps its
//! distance from every pole, and it crosses each seam once, square to it. Both seams are put in
//! one half-plane through the line. The line is oriented by its direction alone, not by which
//! ball comes first, so either order gives the same two seats.
//!
//! **When.** Only two operands that are each one whole ball ([`whole_ball`]), and only where
//! the circle needs it ([`seats_on_the_centre_line`]); every other pair keeps its seams. A pair a
//! hair apart is turned first. Where only the circle passes beside a pole, many pairs build as
//! they lie, and turned their neck is in fewer edges: a fillet a saved design has on one of them
//! then finds no edge. So those are built as they lie first, and turned only where that is
//! refused or its result is not the one wanted ([`BallPair::judge`]).
//!
//! | Rust | What |
//! |------|------|
//! | [`BallPair`] | a pair of the case: how to lay the balls, and whether a result is right |
//! | [`whole_ball`] | a B-rep that is one whole sphere and nothing else |
//! | [`MeetingCircle`] | the circle two spheres meet in, in closed form |
//! | [`seats_on_the_centre_line`] | whether the balls are turned, and to what |
//!
//! Deviations: none (not a port). No recursion.

use crate::error::Result;
use crate::geom::a_object::BooleanOperation;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::tol::{UNINIT_TOL, USE_DEFAULT};
use crate::kernel::Kernel;
use crate::mass::integrator::properties::brep_volume_default;
use crate::math::{det, Point3, Vec3, PI};
use crate::query::face::p1::probe;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p3::brep_copy;
use crate::topology::brep::p5;
use crate::topology::brep::validation::{check_brep, update_tolerances_after_boolean, CheckLevel};
use crate::topology::{edge, vertex, Brep};

/// How many tolerances two balls may lie apart, everywhere, to count as a hair apart. The
/// intersector works at two tolerances and the merge reads an edge within the edge's and the
/// face's, so a few tolerances apart the balls' surfaces are still taken for one another over
/// wide patches. Balls of radius 5 apart in directions near the plane square to their poles, the
/// circle well clear of the poles, failed the check up to three tolerances apart; this is far
/// past that, and still nothing to the size of a ball.
const HAIR: f64 = 64.0;

/// How near a circle on a sphere may pass a pole, as a part of the radius, before its image in
/// the sphere's parameters has too tight a turn. The image depends on that ratio alone: at a
/// distance `p` it runs through half a turn of longitude while its latitude changes by about
/// `p / r`. Circles at `1e-4 r` failed the check (`SmBSplineCurve` Test #13) at radii of 5, 50
/// and 500 alike, those at `2e-4 r` passed; this is a little over twice that.
const POLE_REACH: f64 = 1.0 / 2048.0;

/// Sines and unit vectors' differences up to this count as none: rounding, for directions.
const ALIGNED: f64 = 1.0e-9;

/// The accuracy a result's volume is measured to ([`BallPair::judge`]), as a part of it.
const MEASURED: f64 = 1.0e-9;

/// How far a right result may measure off its closed form, as a part of the larger ball: its
/// faces are the exact spheres, so only the edges, each within its tolerance, can be off.
const VOLUME_SLACK: f64 = 1.0e-6;

/// A whole ball: its sphere, and where its poles and its seam lie.
#[derive(Debug, Clone, Copy)]
struct Ball {
    /// The centre.
    centre: Point3,
    /// The radius, above zero.
    radius: f64,
    /// The frame at the centre with its poles on z and its seam in the half-plane of x.
    seat: Axis2Placement,
}

impl Ball {
    /// Its volume.
    fn volume(&self) -> f64 {
        4.0 / 3.0 * PI * self.radius * self.radius * self.radius
    }
}

/// The circle two spheres meet in.
///
/// With centres `a` and `b`, radii `r` and `s` and `d = |b - a| > 0`, a point at height `h`
/// above `a` along the unit vector `n` from `a` to `b`, and `q` from the line, is on both
/// spheres exactly where `h² + q² = r²` and `(h - d)² + q² = s²`. Subtracting,
/// `h = (d² + r² - s²) / 2d`, one plane square to `n`; and `q² = r² - h²`. So they meet in a
/// circle about the line where `|h| < r`, and touch or miss each other elsewhere. The height
/// is found as `((r - s)(r + s) / d + d) / 2` and `q²` as `(r - h)(r + h)`, without the
/// difference of two squares, which would lose the digits a hair's distance is in.
#[derive(Debug, Clone, Copy)]
struct MeetingCircle {
    /// The unit vector from the first centre to the second, the circle's axis.
    axis: Vec3,
    /// The distance between the centres.
    between: f64,
    /// The height of the circle's plane along `axis` above each centre.
    heights: [f64; 2],
    /// The circle's radius.
    radius: f64,
}

impl MeetingCircle {
    /// The circle of `balls`, `None` where their surfaces do not meet in one.
    fn of(balls: &[Ball; 2]) -> Option<Self> {
        let [a, b] = balls;
        let line = b.centre - a.centre;
        let between = line.length();
        if !(between > 0.0 && between.is_finite()) {
            return None;
        }
        let lead = (a.radius - b.radius) * ((a.radius + b.radius) / between);
        let heights = [0.5 * (lead + between), 0.5 * (lead - between)];
        let square = (a.radius - heights[0]) * (a.radius + heights[0]);
        if !(square > 0.0 && square.is_finite()) {
            return None;
        }
        Some(Self {
            axis: line / between,
            between,
            heights,
            radius: square.sqrt(),
        })
    }

    /// The volume of `operation` of `balls`, this circle's, whose boundary is the two spheres'.
    ///
    /// The part in both is the cap of the first ball past the circle's plane, `r - h` high for
    /// the plane's height `h` above its centre along `axis`, and the cap of the second before it,
    /// `s + h'` high for `h'` above its own. A cap `t` high of a ball of radius `r` holds
    /// `pi t^2 (3 r - t) / 3`.
    fn volume(&self, balls: &[Ball; 2], operation: BooleanOperation) -> f64 {
        let cap = |radius: f64, height: f64| PI * height * height * (3.0 * radius - height) / 3.0;
        let [a, b] = balls;
        let both =
            cap(a.radius, a.radius - self.heights[0]) + cap(b.radius, b.radius + self.heights[1]);
        match operation {
            BooleanOperation::Union => a.volume() + b.volume() - both,
            BooleanOperation::Difference => a.volume() - both,
            _ => both,
        }
    }

    /// The distance from the nearer pole of `ball` to the circle, its plane at `height` above
    /// the ball's centre.
    ///
    /// A pole at height `p` and `t` from the circle's axis lies in a plane through the axis,
    /// which the circle crosses at `(height, radius)` and its mirror image. Of a circle's
    /// points the nearest to a point is the one in that point's own half-plane through the
    /// axis, so the distance is `hypot(p - height, t - radius)`. The poles lie at `± r z`, `z`
    /// the ball's pole direction: `p = ± r (z · axis)` and `t = r |z × axis|`.
    fn pole_gap(&self, ball: &Ball, height: f64) -> f64 {
        let z = ball.seat.z_axis();
        let along = ball.radius * z.dot(self.axis);
        let across = ball.radius * z.cross(self.axis).length();
        let off = across - self.radius;
        det::hypot(along - height, off).min(det::hypot(-along - height, off))
    }

    /// [`Self::pole_gap`] of a ball of `radius` with its poles on the circle's axis: there
    /// `p = ± r` and `t = 0`.
    fn seated_gap(&self, radius: f64, height: f64) -> f64 {
        det::hypot(radius - height.abs(), self.radius)
    }
}

/// How far a point of either sphere of `balls`, which meet in `circle`, lies from the other at
/// most: `d + |r - s|` ([`seats_on_the_centre_line`]).
fn farthest_apart(circle: &MeetingCircle, balls: &[Ball; 2]) -> f64 {
    let [a, b] = balls;
    circle.between + (a.radius - b.radius).abs()
}

/// The seats that put the poles of both `balls` on the line through their centres and their
/// seams in one half-plane through it, at tolerance `tol`; `None` where the balls stay as they
/// are.
///
/// They are turned where their surfaces meet in a circle ([`MeetingCircle`]) and one of these
/// holds:
///
/// - They lie a hair apart everywhere. A point of the first sphere is between `|d - r|` and
///   `d + r` from the second centre and takes both values, so no point of either sphere lies
///   farther than `d + |r - s|` from the other (`d < r` here), and one point does. That is
///   more than `tol` (within it the two are one sphere, which the coincident faces settle) and
///   at most [`HAIR`] times it. The circle must also lie within half a radius of the middle of
///   the ball: nearer to its end the piece past the circle is a shallow cap, for which seats on
///   the line are no better than others.
/// - The circle passes beside a pole of either: farther than `tol`, where it does not meet the
///   pole, and within [`POLE_REACH`] of the radius or a hair. On the line, the poles of both
///   must be farther from it than that.
///
/// Balls whose poles and seams are already so placed stay as they are.
fn seats_on_the_centre_line(balls: &[Ball; 2], tol: f64) -> Option<[Axis2Placement; 2]> {
    let circle = MeetingCircle::of(balls)?;
    let [a, b] = balls;
    let hair = HAIR * tol;
    let farthest = farthest_apart(&circle, balls);
    if farthest.is_nan() || farthest <= tol {
        return None;
    }
    let with_heights = || balls.iter().zip(circle.heights);
    let wanted = if farthest <= hair {
        with_heights().all(|(ball, height)| height.abs() <= 0.5 * ball.radius)
    } else {
        let reach = |ball: &Ball| hair.max(POLE_REACH * ball.radius);
        with_heights().any(|(ball, height)| {
            let gap = circle.pole_gap(ball, height);
            gap > tol && gap <= reach(ball)
        }) && with_heights()
            .all(|(ball, height)| circle.seated_gap(ball.radius, height) > reach(ball))
    };
    if !wanted {
        return None;
    }
    let seated = balls
        .iter()
        .all(|ball| ball.seat.z_axis().cross(circle.axis).length() <= ALIGNED)
        && (a.seat.x_axis() - b.seat.x_axis()).length() <= ALIGNED;
    if seated {
        return None;
    }
    // the line's direction, whichever ball comes first, and across it the coordinate axis
    // farthest from it, so that the seats depend on the line alone
    let z = circle.axis.unit_axis_direction(0.0)?;
    let mut across = Vec3::new(1.0, 0.0, 0.0);
    let mut least = z.x.abs();
    for (size, axis) in [
        (z.y.abs(), Vec3::new(0.0, 1.0, 0.0)),
        (z.z.abs(), Vec3::new(0.0, 0.0, 1.0)),
    ] {
        if size < least {
            (least, across) = (size, axis);
        }
    }
    let x = (across - z * z.dot(across)).unitize().ok()?;
    let y = z.cross(x);
    Some([a, b].map(|ball| Axis2Placement::new(ball.centre, x, y)))
}

/// The ball `b` is, `None` when it is anything else: one face, on a sphere without a definition
/// of its own, bounded by nothing but the sphere's seam (every edge a seam with that face on
/// both sides, every vertex an end of one). Such a face is the whole sphere, and turning the
/// body about the centre leaves every point of it on the sphere it was.
///
/// # Errors
///
/// Those of the topology queries.
fn whole_ball(k: &Kernel, b: &mut Brep) -> Result<Option<Ball>> {
    let &[face] = b.face_list() else {
        return Ok(None);
    };
    let Some(surface) = b.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    if surface.procedural_definition().is_some() {
        return Ok(None);
    }
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(None);
    };
    let radius = sphere.radius();
    let position = *sphere.base().position();
    // the seam: longitude at the start of the domain, in degrees from x
    let start = sphere.base().anal_uv_domain.u_interval().min().to_radians();
    if !(radius > 0.0 && radius.is_finite() && start.is_finite()) {
        return Ok(None);
    }
    let edges = b.edge_list().to_vec();
    if edges.is_empty() {
        return Ok(None);
    }
    for e in edges {
        if edge::faces(b, e, None)?.as_slice() != [face] || !edge::is_seam(k, b, e)? {
            return Ok(None);
        }
    }
    for &v in b.vertex_list() {
        if vertex::edges(b, v, None)?.is_empty() {
            return Ok(None);
        }
    }
    let (sin, cos) = det::sin_cos(start);
    let x = position.x_axis() * cos + position.y_axis() * sin;
    let centre = position.origin();
    Ok(Some(Ball {
        centre,
        radius,
        seat: Axis2Placement::new(centre, x, position.z_axis().cross(x)),
    }))
}

/// Sets how the spheres of `b`'s faces take a point's latitude
/// ([`crate::surface::sphere::Sphere::set_latitude_from_axis`]).
fn set_latitudes_from_axis(b: &mut Brep, on: bool) -> Result<()> {
    for f in b.face_list().to_vec() {
        if let Some(surface) = b.face_mut(f)?.surface.as_mut() {
            // (asked first: `kind_mut` is for a surface about to change)
            if matches!(surface.kind(), SurfaceKind::Sphere(_)) {
                if let SurfaceKind::Sphere(sphere) = surface.kind_mut() {
                    sphere.set_latitude_from_axis(on);
                }
            }
        }
    }
    Ok(())
}

/// Whether `b`'s first face is on a sphere that takes a point's latitude from its axis.
fn latitude_from_axis(b: &Brep) -> Result<bool> {
    let Some(&face) = b.face_list().first() else {
        return Ok(false);
    };
    Ok(b.face(face)?.surface.as_ref().is_some_and(
        |s| matches!(s.kind(), SurfaceKind::Sphere(sphere) if sphere.latitude_from_axis),
    ))
}

/// How the balls of a [`BallPair`] are laid for one try at the boolean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lay {
    /// As they are.
    AsGiven,
    /// As they are, every latitude taken from the distance to the sphere's axis, which a boolean
    /// refused with the other latitudes may build with.
    LatitudeFromAxis,
    /// Turned about their centres, their poles on the line through them.
    Turned,
}

/// What a try's result is ([`BallPair::judge`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Valid, with the volume the two balls give.
    Right,
    /// One of the balls given back whole, where the result is another body.
    GivenBack,
    /// Neither.
    Wrong,
}

/// Two whole balls of the module's case: they lie a hair apart, or meet in a circle that passes
/// beside a pole of either.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BallPair {
    /// The balls as they lie.
    balls: [Ball; 2],
    /// The circle they meet in.
    circle: MeetingCircle,
    /// Their seats on the line through their centres.
    seats: [Axis2Placement; 2],
    /// Whether they lie a hair apart everywhere.
    hair: bool,
    /// Whether they are given with their latitudes taken from the axis already.
    from_axis: bool,
}

impl BallPair {
    /// The pair `first` and `second` are, `None` for any other operands, and for balls that
    /// cannot be read: trying them turned only ever helps the boolean.
    ///
    /// # Errors
    ///
    /// A cancellation.
    pub(crate) fn of(k: &Kernel, first: &mut Brep, second: &mut Brep) -> Result<Option<Self>> {
        // one face each, before anything is read
        if first.face_list().len() != 1 || second.face_list().len() != 1 {
            return Ok(None);
        }
        let (Some(Some(a)), Some(Some(b))) =
            (probe(whole_ball(k, first))?, probe(whole_ball(k, second))?)
        else {
            return Ok(None);
        };
        let own = [first.tolerance(), second.tolerance()]
            .into_iter()
            .filter(|t| t.is_finite() && *t > UNINIT_TOL && *t != USE_DEFAULT)
            .fold(0.0, f64::max);
        let tol = if own > 0.0 {
            own
        } else {
            k.tolerances.zone_tol_3d
        };
        let balls = [a, b];
        let (Some(circle), Some(seats)) = (
            MeetingCircle::of(&balls),
            seats_on_the_centre_line(&balls, tol),
        ) else {
            return Ok(None);
        };
        Ok(Some(Self {
            balls,
            circle,
            seats,
            hair: farthest_apart(&circle, &balls) <= HAIR * tol,
            from_axis: latitude_from_axis(first)? || latitude_from_axis(second)?,
        }))
    }

    /// The ways to lay the balls, in the order they are tried. A hair apart no fillet fits on
    /// their neck, so they are turned first; elsewhere what builds as the balls lie is kept.
    pub(crate) const fn lays(&self) -> &'static [Lay] {
        match (self.hair, self.from_axis) {
            (true, _) => &[Lay::Turned, Lay::AsGiven],
            (false, true) => &[Lay::AsGiven, Lay::Turned],
            (false, false) => &[Lay::AsGiven, Lay::LatitudeFromAxis, Lay::Turned],
        }
    }

    /// Lays the balls `first` and `second`, copies of the pair's own, as `lay` says. The balls
    /// are the same point sets to rounding, their entities and attributes the same.
    ///
    /// # Errors
    ///
    /// Those of the turn.
    pub(crate) fn lay(
        &self,
        k: &mut Kernel,
        lay: Lay,
        first: &mut Brep,
        second: &mut Brep,
    ) -> Result<()> {
        match lay {
            Lay::AsGiven => Ok(()),
            Lay::LatitudeFromAxis => {
                set_latitudes_from_axis(first, true)?;
                set_latitudes_from_axis(second, true)
            }
            Lay::Turned => {
                let [a, b] = &self.balls;
                let [to_a, to_b] = &self.seats;
                let turn_a = Axis2Placement::from_to(&a.seat, to_a);
                let turn_b = Axis2Placement::from_to(&b.seat, to_b);
                p5::transform(k, first, &turn_a, None, false)?;
                p5::transform(k, second, &turn_b, None, false)
            }
        }
    }

    /// `result` of balls laid as `lay` says, its spheres taking a point's latitude as they were
    /// given.
    ///
    /// # Errors
    ///
    /// Those of reading the faces.
    pub(crate) fn lay_back(&self, lay: Lay, result: &mut Brep) -> Result<()> {
        if lay == Lay::LatitudeFromAxis {
            set_latitudes_from_axis(result, false)?;
        }
        Ok(())
    }

    /// What `result` is as `operation` of the pair. It is right where it passes the whole check
    /// with the tolerances a boolean's result gets, and measures what the two balls give
    /// ([`MeetingCircle::volume`]). A result that cannot be checked or measured is not.
    ///
    /// # Errors
    ///
    /// A cancellation.
    pub(crate) fn judge(
        &self,
        k: &mut Kernel,
        result: &Brep,
        operation: BooleanOperation,
    ) -> Result<Verdict> {
        if result.face_list().is_empty() {
            return Ok(Verdict::Wrong);
        }
        let Some(mut copy) = probe(brep_copy(k, result))? else {
            return Ok(Verdict::Wrong);
        };
        if probe(update_tolerances_after_boolean(k, &mut copy))?.is_none() {
            return Ok(Verdict::Wrong);
        }
        let Some(measured) = probe(brep_volume_default(k, &mut copy, MEASURED))? else {
            return Ok(Verdict::Wrong);
        };
        let verdict = self.of_volume(measured, operation);
        if verdict != Verdict::Right {
            return Ok(verdict);
        }
        let valid = probe(check_brep(k, &mut copy, CheckLevel::Level2))?
            .is_some_and(|check| check.is_valid());
        Ok(if valid {
            Verdict::Right
        } else {
            Verdict::Wrong
        })
    }

    /// The verdict of a result that measures `measured`: a ball given back where it is nearer to
    /// that ball's volume than to its own, and the two differ by more than is measured.
    fn of_volume(&self, measured: f64, operation: BooleanOperation) -> Verdict {
        let own = self.circle.volume(&self.balls, operation);
        let balls = self.balls.map(|ball| ball.volume());
        let larger = balls[0].max(balls[1]);
        let off = (measured - own).abs();
        let given_back = balls.into_iter().any(|ball| {
            (ball - own).abs() > 10.0 * MEASURED * larger && (measured - ball).abs() < off
        });
        if given_back {
            Verdict::GivenBack
        } else if off <= VOLUME_SLACK * larger {
            Verdict::Right
        } else {
            Verdict::Wrong
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const TOL: f64 = 1.0e-5;

    /// A ball as the primitives make it: poles on z, seam in the half-plane of x.
    fn ball(centre: Vec3, radius: f64) -> Ball {
        Ball {
            centre,
            radius,
            seat: Axis2Placement::new(centre, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        }
    }

    /// The unit direction (2, -6, 3) / 7: 4 + 36 + 9 = 49.
    fn slanted() -> Vec3 {
        Vec3::new(2.0, -6.0, 3.0) / 7.0
    }

    /// Two balls of radius 5 with centres 6 apart meet halfway, 3 from each centre, in a circle
    /// of radius 4 (3, 4, 5). Radii 5 and 4 with centres 3 apart meet in the plane through the
    /// second centre: a point there 4 from the line is 4 from the second centre and
    /// hypot(3, 4) = 5 from the first.
    #[test]
    fn the_circle_two_spheres_meet_in() {
        let a = ball(Vec3::new(1.0, 2.0, 3.0), 5.0);
        for (radius, apart, heights) in [(5.0, 6.0, [3.0, -3.0]), (4.0, 3.0, [3.0, 0.0])] {
            let b = ball(a.centre + slanted() * apart, radius);
            let c = MeetingCircle::of(&[a, b]).unwrap();
            assert!((c.axis - slanted()).length() < 1e-14);
            assert!((c.between - apart).abs() < 1e-14);
            assert!((c.heights[0] - heights[0]).abs() < 1e-13, "{c:?}");
            assert!((c.heights[1] - heights[1]).abs() < 1e-13, "{c:?}");
            assert!((c.radius - 4.0).abs() < 1e-13, "{c:?}");
        }
        // apart, one inside the other, one centre: no circle
        for (offset, radius) in [(10.5, 5.0), (0.5, 4.0), (0.0, 5.0)] {
            let b = ball(a.centre + slanted() * offset, radius);
            assert!(MeetingCircle::of(&[a, b]).is_none(), "{offset} {radius}");
        }
    }

    /// Balls of radius 5 with centres 6 apart along x: the circle (radius 4, at x = 3) passes
    /// through (3, 0, 4), 3 along x and 1 along z from the first ball's pole (0, 0, 5), so
    /// sqrt(10) from it. With the poles on x the nearer one is (5, 0, 0): 2 along x and 4
    /// across, sqrt(20).
    #[test]
    fn the_distance_from_a_pole_to_the_circle() {
        let a = ball(Vec3::ZERO, 5.0);
        let b = ball(Vec3::new(6.0, 0.0, 0.0), 5.0);
        let c = MeetingCircle::of(&[a, b]).unwrap();
        assert!((c.pole_gap(&a, c.heights[0]) - 10.0_f64.sqrt()).abs() < 1e-13);
        assert!((c.pole_gap(&b, c.heights[1]) - 10.0_f64.sqrt()).abs() < 1e-13);
        assert!((c.seated_gap(5.0, c.heights[0]) - 20.0_f64.sqrt()).abs() < 1e-13);
        // a hair apart along y the circle is d / 2 from the poles, and off by
        // 5 - sqrt(25 - d²/4), about d² / 40, across
        let d = 3.0e-5;
        let b = ball(Vec3::new(0.0, d, 0.0), 5.0);
        let c = MeetingCircle::of(&[a, b]).unwrap();
        assert!((c.pole_gap(&a, c.heights[0]) - 0.5 * d).abs() < 1e-14);
    }

    /// Two equal balls a hair apart are seated on their centre line whichever way they lie
    /// apart, and alike in both orders: poles on the line, one seam direction square to it, each
    /// centre where it was. Apart along the poles they are seated already, and stay.
    #[test]
    fn balls_a_hair_apart_are_seated_on_their_centre_line() {
        let (x, y, z) = (
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let a = ball(Vec3::new(0.0, 0.0, 5.0), 5.0);
        for d in [1.1e-5, 1.2e-5, 1.6e-5, 2e-5, 3e-5, 5e-5, 1e-4] {
            for n in [x, y, -y, slanted()] {
                let b = ball(a.centre + n * d, 5.0);
                let ab = seats_on_the_centre_line(&[a, b], TOL).unwrap();
                let ba = seats_on_the_centre_line(&[b, a], TOL).unwrap();
                for (seat, centre) in ab.iter().zip([a.centre, b.centre]) {
                    // the centres' difference is rounded at 1e-15 of about 1e-5
                    assert!(seat.z_axis().cross(n).length() < 1e-9, "{d:e} {n:?}");
                    assert!(seat.x_axis().dot(n).abs() < 1e-9, "{d:e} {n:?}");
                    assert_eq!(seat.origin(), centre);
                }
                assert_eq!(ab[0].x_axis(), ab[1].x_axis());
                assert_eq!(ab[0].canonical(), ba[1].canonical(), "{d:e} {n:?}");
                assert_eq!(ab[1].canonical(), ba[0].canonical(), "{d:e} {n:?}");
            }
            let b = ball(a.centre + z * d, 5.0);
            assert!(seats_on_the_centre_line(&[a, b], TOL).is_none(), "{d:e}");
        }
    }

    /// The step's bounds, by hand. Along y the circle passes d / 2 from the poles, so of balls
    /// of radius 5 (reach 5 / 2048 = 2.44e-3) those 4e-3 apart are turned and those 6e-3 apart
    /// stay. Within a tolerance of each other the balls are one sphere and stay. So do balls
    /// meeting in a circle well clear of the poles, and balls that do not meet.
    #[test]
    fn other_balls_stay_as_they_are() {
        let a = ball(Vec3::ZERO, 5.0);
        let along_y = |d: f64| {
            seats_on_the_centre_line(&[a, ball(Vec3::new(0.0, d, 0.0), 5.0)], TOL).is_some()
        };
        assert!(!along_y(9.0e-6));
        assert!(along_y(4.0e-3));
        assert!(!along_y(6.0e-3));
        assert!(!along_y(6.0));
        assert!(!along_y(10.5));
        // slanted 0.6, 0.8 to the poles and 2e-3 apart (more than 64 tolerances): the poles are
        // 4 above the circle's plane, far from it
        let b = ball(Vec3::new(1.2e-3, 0.0, 1.6e-3), 5.0);
        assert!(seats_on_the_centre_line(&[a, b], TOL).is_none());
        // radii 5 and 5 - 3e-5, 4.5e-5 apart: the plane is 5 * 3e-5 / 4.5e-5 = 3.3 up the first
        // ball, more than half its radius, and the piece past it a shallow cap: left alone
        let b = ball(Vec3::new(0.0, 4.5e-5, 0.0), 5.0 - 3e-5);
        assert!(seats_on_the_centre_line(&[a, b], TOL).is_none());
        // 9e-5 apart: 5 * 3e-5 / 9e-5 = 1.7 up, less than half, turned
        let b = ball(Vec3::new(0.0, 9e-5, 0.0), 5.0 - 3e-5);
        assert!(seats_on_the_centre_line(&[a, b], TOL).is_some());
    }

    /// Balls of radius 5 with centres 6 apart: each cap past the middle plane is 2 high and holds
    /// `pi 4 (15 - 2) / 3 = 52 pi / 3`, the ball `500 pi / 3`. So both hold `104 pi / 3`, the
    /// union `896 pi / 3` and a difference `396 pi / 3`. A result that measures a whole ball is
    /// one given back.
    #[test]
    fn the_volume_of_two_balls_tells_one_given_back() {
        let balls = [ball(Vec3::ZERO, 5.0), ball(Vec3::new(6.0, 0.0, 0.0), 5.0)];
        let circle = MeetingCircle::of(&balls).unwrap();
        let pair = BallPair {
            balls,
            circle,
            seats: [balls[0].seat, balls[1].seat],
            hair: false,
            from_axis: false,
        };
        for (operation, thirds) in [
            (BooleanOperation::Intersection, 104.0),
            (BooleanOperation::Union, 896.0),
            (BooleanOperation::Difference, 396.0),
        ] {
            let own = thirds * PI / 3.0;
            assert!((circle.volume(&balls, operation) - own).abs() < 1e-11 * own);
            assert_eq!(pair.of_volume(own, operation), Verdict::Right);
            assert_eq!(
                pair.of_volume(500.0 * PI / 3.0, operation),
                Verdict::GivenBack
            );
            assert_eq!(pair.of_volume(own * 1.001, operation), Verdict::Wrong);
        }
        // 1.45e-5 apart the union is `pi r^2 d` more than one ball, 2.2e-6 of it
        let b = ball(Vec3::new(1.45e-5, 0.0, 0.0), 5.0);
        let balls = [balls[0], b];
        let near = BallPair {
            balls,
            circle: MeetingCircle::of(&balls).unwrap(),
            hair: true,
            ..pair
        };
        let one = 500.0 * PI / 3.0;
        assert_eq!(
            near.of_volume(one, BooleanOperation::Union),
            Verdict::GivenBack
        );
        let union = one + PI * 25.0 * 1.45e-5;
        assert_eq!(
            near.of_volume(union, BooleanOperation::Union),
            Verdict::Right
        );
    }
}
