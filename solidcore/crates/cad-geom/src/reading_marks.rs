//! Where a measured value is drawn on the model: a diameter or a radius of something round
//! ([`across_round`], [`tube_centre`]), the arc of an angle ([`angle_mark`], [`sweep_mark`]) or of
//! a round wall ([`wall_sweep`]) and,
//! on the screen, a dimension line beside an edge ([`beside_line`]) and the label past the end of
//! a line ([`label_past`]).
//!
//! Every point comes from the exact shape the value was measured on.

use cad_values::{Plane, Vec2, Vec3};

use crate::det;
use crate::plane_geom::PlaneGeom;
use crate::round_reach::Round;
use crate::vec_geom::{EPS, Vec2Geom, Vec3Geom};

/// How far (mm) two lines may pass each other and still meet, for lines up to a metre away; more
/// in proportion farther out.
const MEETS: f64 = 1e-6;

/// How far (mm, for a unit radius) arcs of one rim may be off each other.
const RIM_SLACK: f64 = 1e-6;

/// How far (radians) a pair of directions may be from the measured angle and still show it.
const SAME_ANGLE: f64 = 1e-6;

/// `v` made unit, if it is longer than `least`.
fn unit_above(v: Vec3, least: f64) -> Option<Vec3> {
    if v.len() > least {
        v.normalized()
    } else {
        None
    }
}

/// The angle (radians, 0 to π) between two directions.
fn opening(a: Vec3, b: Vec3) -> f64 {
    det::atan2(a.cross(b).len(), a.dot(b))
}

/// The two ends of the line straight across `round` through its axis, the last one on the side of
/// `toward` and, along the axis, level with it (kept within the round thing). Without a point, or
/// with one on the axis, the line runs halfway between the axes of the round thing's plane, which
/// none of the standard views looks along. `None` for numbers that make no circle.
#[must_use]
pub fn across_round(round: &Round, toward: Option<Vec3>) -> Option<[Vec3; 2]> {
    let axis = round.axis.normalized()?;
    let plane = Plane::from_normal(round.center, axis)?;
    let lean = |p: Vec3| {
        let from = p - round.center;
        let along = from.dot(axis);
        let level = along.max(round.lo).min(round.hi);
        (level, (from - axis * along).normalized())
    };
    let (level, out) = toward.map_or((0.0, None), lean);
    let out = out.unwrap_or_else(|| (plane.x + plane.y) * std::f64::consts::FRAC_1_SQRT_2);
    let centre = round.center + axis * level;
    let ends = [centre - out * round.radius, centre + out * round.radius];
    (round.radius > 0.0 && ends.iter().all(|p| p.is_finite())).then_some(ends)
}

/// The two ends of the line across the ball of radius `radius` about `centre`, the last one on
/// the side of `toward`. `None` where `toward` is the centre.
#[must_use]
pub fn across_ball(centre: Vec3, radius: f64, toward: Vec3) -> Option<[Vec3; 2]> {
    let out = (toward - centre).normalized()?;
    let ends = [centre - out * radius, centre + out * radius];
    (radius > 0.0 && ends.iter().all(|p| p.is_finite())).then_some(ends)
}

/// The centre of the tube of a ring (a torus) level with `at`: the ring runs at `major` round the
/// axis through `centre` along `axis`. A negative `major` puts it across the axis from `at`.
/// `None` for a point on the axis.
#[must_use]
pub fn tube_centre(centre: Vec3, axis: Vec3, major: f64, at: Vec3) -> Option<Vec3> {
    let axis = axis.normalized()?;
    let from = at - centre;
    Some(centre + (from - axis * from.dot(axis)).normalized()? * major)
}

/// The lines a slot's width and its overall length are drawn as: across it between its end
/// centres `centres`, and along it from end to end. `normal`: the slot's plane's.
#[must_use]
pub fn slot_lines(centres: [Vec3; 2], normal: Vec3, width: f64) -> Option<[[Vec3; 2]; 2]> {
    let [a, b] = centres;
    let along = (b - a).normalized()?;
    let (out, side) = (
        along * (width * 0.5),
        normal.cross(along).normalized()? * (width * 0.5),
    );
    let middle = (a + b) * 0.5;
    Some([[middle - side, middle + side], [a - out, b + out]])
}

/// The arc an angle is drawn as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcMark {
    /// The point the two directions leave from.
    pub centre: Vec3,
    /// The first direction (unit).
    pub from: Vec3,
    /// The way the arc turns out of `from`: a unit direction square to it, in the arc's plane.
    pub across: Vec3,
    /// How far it turns (radians).
    pub angle: f64,
}

impl ArcMark {
    /// The direction `turn` radians round from the first one.
    #[must_use]
    pub fn direction(&self, turn: f64) -> Vec3 {
        self.from * det::cos(turn) + self.across * det::sin(turn)
    }

    /// The point `radius` away from the centre, the share `along` (0 to 1) of the arc round.
    #[must_use]
    pub fn at(&self, along: f64, radius: f64) -> Vec3 {
        self.centre + self.direction(self.angle * along) * radius
    }

    /// The arc of radius `radius` as points at most `steps` apart round it, both ends included.
    #[must_use]
    pub fn points(&self, radius: f64, steps: u32) -> Vec<Vec3> {
        let steps = steps.max(1);
        (0..=steps)
            .map(|i| self.at(f64::from(i) / f64::from(steps), radius))
            .collect()
    }
}

/// The arc about `centre` that begins at `start` and turns through `angle` about `axis`.
#[must_use]
pub fn sweep_mark(centre: Vec3, axis: Vec3, start: Vec3, angle: f64) -> Option<ArcMark> {
    let axis = axis.normalized()?;
    let from = start - centre;
    let from = (from - axis * from.dot(axis)).normalized()?;
    (angle.is_finite() && angle > 0.0).then_some(ArcMark {
        centre,
        from,
        across: axis.cross(from),
        angle,
    })
}

/// One arc of the rims that end a round wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimArc {
    /// The centre of its circle.
    pub centre: Vec3,
    /// The unit axis it turns about.
    pub axis: Vec3,
    /// Where it begins.
    pub start: Vec3,
    /// How far it turns (radians).
    pub angle: f64,
}

impl RimArc {
    fn end(&self) -> Option<Vec3> {
        let mark = sweep_mark(self.centre, self.axis, self.start, self.angle)?;
        Some(mark.at(1.0, self.centre.dist(self.start)))
    }

    /// The same arc turning about `axis`, from its other end where it turned the other way.
    fn about(self, axis: Vec3) -> Option<RimArc> {
        if self.axis.dot(axis) >= 0.0 {
            return Some(self);
        }
        Some(RimArc {
            start: self.end()?,
            axis: -self.axis,
            ..self
        })
    }
}

/// The arcs of radius `radius` on the circle whose centre is nearest `near`, by their place in
/// `arcs`: one rim of a round wall, however many edges it is cut into.
#[must_use]
pub fn nearest_rim(arcs: &[RimArc], radius: f64, near: Vec3) -> Vec<usize> {
    let slack = RIM_SLACK * (1.0 + radius);
    let of_wall = || {
        let arcs = arcs.iter().enumerate();
        arcs.filter(|(_, arc)| (arc.centre.dist(arc.start) - radius).abs() <= slack)
    };
    let nearest = of_wall()
        .min_by(|(_, a), (_, b)| a.centre.dist(near).total_cmp(&b.centre.dist(near)))
        .map(|(_, arc)| arc.centre);
    let Some(centre) = nearest else {
        return Vec::new();
    };
    of_wall()
        .filter(|(_, arc)| arc.centre.dist(centre) <= slack)
        .map(|(i, _)| i)
        .collect()
}

/// The arc a round wall of radius `radius` turns through, on its rim nearest `near` that turns
/// `angle` in all, to within `slack` radians. The rim may be cut into arcs that follow one
/// another.
#[must_use]
pub fn wall_sweep(
    arcs: &[RimArc],
    radius: f64,
    (angle, slack): (f64, f64),
    near: Vec3,
) -> Option<ArcMark> {
    let mut left = arcs.to_vec();
    // Each turn takes one rim out, so this ends.
    while !left.is_empty() {
        let rim = nearest_rim(&left, radius, near);
        if rim.is_empty() {
            return None;
        }
        let pieces: Vec<RimArc> = rim.iter().filter_map(|i| left.get(*i).copied()).collect();
        if let Some(whole) =
            joined_arc(&pieces, radius).filter(|arc| (arc.angle - angle).abs() <= slack)
        {
            return sweep_mark(whole.centre, whole.axis, whole.start, whole.angle);
        }
        // Not the whole of it, such as a rim with a notch: one piece may still turn as far.
        if let Some(arc) = pieces.iter().find(|arc| (arc.angle - angle).abs() <= slack) {
            return sweep_mark(arc.centre, arc.axis, arc.start, arc.angle);
        }
        let mut i = 0;
        left.retain(|_| {
            i += 1;
            !rim.contains(&(i - 1))
        });
    }
    None
}

/// Arcs of one circle that follow one another, as one arc. `None` where there is a gap.
fn joined_arc(arcs: &[RimArc], radius: f64) -> Option<RimArc> {
    let slack = RIM_SLACK * (1.0 + radius);
    let axis = arcs.first()?.axis;
    let mut left = arcs
        .iter()
        .map(|arc| arc.about(axis))
        .collect::<Option<Vec<_>>>()?;
    let ends = left.iter().map(RimArc::end).collect::<Option<Vec<_>>>()?;
    let follows = |arc: &RimArc| ends.iter().any(|end| end.dist(arc.start) <= slack);
    let first = left.iter().position(|arc| !follows(arc)).unwrap_or(0);
    let mut whole = left.swap_remove(first);
    while !left.is_empty() {
        let end = whole.end()?;
        let next = left.iter().position(|arc| arc.start.dist(end) <= slack)?;
        whole.angle += left.swap_remove(next).angle;
    }
    Some(whole)
}

/// What one side of a measured angle is, by its unit direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slope {
    /// A straight line along it.
    Line(Vec3),
    /// A plane square to it.
    Plane(Vec3),
}

/// One side of a measured angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AngleSide {
    /// Its direction.
    pub slope: Slope,
    /// A point of its line or plane, best on the thing itself.
    pub through: Vec3,
    /// Where it was picked: a point of the thing itself.
    pub picked: Vec3,
}

/// Where the angle `angle` (radians) between `a` and `b` is drawn, and whether that is where the
/// two meet. They meet for the eye only near what was picked: no farther from either pick than the
/// two things reach from each other, which `ends` are the farthest points of (`None`: one of them
/// runs on for ever). Otherwise the arc stands at the first pick. Of the directions along the two that
/// open by `angle`, the arc takes the ones that lie on the picked things. `None` where the numbers
/// make no angle.
#[must_use]
pub fn angle_mark(
    a: &AngleSide,
    b: &AngleSide,
    angle: f64,
    ends: Option<(Vec3, Vec3)>,
) -> Option<(ArcMark, bool)> {
    let reach = ends.map(|(p, q)| p.dist(q));
    let near = |p: &Vec3| {
        let within =
            |side: &AngleSide| reach.is_none_or(|reach| p.dist(side.picked) <= reach + MEETS);
        p.is_finite() && within(a) && within(b)
    };
    let meeting = meeting_point(a, b).filter(near);
    let centre = meeting.unwrap_or(a.picked);
    let (first, second) = ways(a, b)?;
    // Which way each picked thing lies from there. One picked just where they meet says it by
    // another point of its own.
    let lies = |side: &AngleSide| {
        let from = |p: Vec3| meeting.and_then(|meeting| unit_above(p - meeting, MEETS));
        from(side.picked)
            .or_else(|| from(side.through))
            .unwrap_or(Vec3::ZERO)
    };
    let (on_a, on_b) = (lies(a), lies(b));
    let pairs = [(1.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0)]
        .map(|(s, t)| (first * s, second * t))
        .map(|(from, to)| {
            let off = (opening(from, to) - angle).abs();
            (from, to, off, from.dot(on_a) + to.dot(on_b))
        });
    let closest = pairs.iter().map(|p| p.2).fold(f64::INFINITY, f64::min);
    let (from, to, ..) = pairs
        .into_iter()
        .filter(|p| p.2 <= closest + SAME_ANGLE)
        .reduce(|best, p| if p.3 > best.3 + EPS { p } else { best })?;
    let turn = to - from * to.dot(from);
    // Along one line the two say nothing of the arc's plane: it stands out of the first plane, or
    // anywhere round a line.
    let across = if turn.len() > SAME_ANGLE {
        turn.normalized()?
    } else {
        match a.slope {
            Slope::Plane(normal) => normal.normalized()?,
            Slope::Line(_) => from.any_perp(),
        }
    };
    let mark = ArcMark {
        centre,
        from,
        across,
        angle,
    };
    (centre.is_finite() && angle.is_finite()).then_some((mark, meeting.is_some()))
}

/// The unit directions along `a` and along `b` whose angle is the one between the two, up to
/// which way round each runs.
fn ways(a: &AngleSide, b: &AngleSide) -> Option<(Vec3, Vec3)> {
    let in_plane = |normal: Vec3, v: Vec3| unit_above(v - normal * v.dot(normal), SAME_ANGLE);
    let toward = b.picked - a.picked;
    Some(match (a.slope, b.slope) {
        (Slope::Line(d), Slope::Line(e)) => (d.normalized()?, e.normalized()?),
        (Slope::Plane(n), Slope::Plane(m)) => {
            let (n, m) = (n.normalized()?, m.normalized()?);
            if let Some(line) = unit_above(n.cross(m), SAME_ANGLE) {
                (n.cross(line), m.cross(line))
            } else {
                let along = in_plane(n, toward).unwrap_or_else(|| n.any_perp());
                (along, along)
            }
        }
        (Slope::Line(d), Slope::Plane(n)) => {
            let (d, n) = (d.normalized()?, n.normalized()?);
            let along = in_plane(n, d).or_else(|| in_plane(n, toward));
            (d, along.unwrap_or_else(|| n.any_perp()))
        }
        (Slope::Plane(_), Slope::Line(_)) => {
            let (line, plane) = ways(b, a)?;
            (plane, line)
        }
    })
}

/// Where two lines cross, a line goes through a plane, or two planes meet, there beside the middle
/// of the two picks. `None` for two that run past each other or side by side.
fn meeting_point(a: &AngleSide, b: &AngleSide) -> Option<Vec3> {
    match (a.slope, b.slope) {
        (Slope::Line(d), Slope::Line(e)) => {
            let (d, e) = (d.normalized()?, e.normalized()?);
            let square = d.cross(e);
            let size = square.len2();
            if size <= SAME_ANGLE * SAME_ANGLE {
                return None;
            }
            let apart = b.through - a.through;
            let on_a = a.through + d * (apart.cross(e).dot(square) / size);
            let on_b = b.through + e * (apart.cross(d).dot(square) / size);
            let far = 1.0 + on_a.dist(a.picked) * 1e-3;
            (on_a.dist(on_b) <= MEETS * far).then_some(on_a)
        }
        (Slope::Plane(n), Slope::Plane(m)) => {
            let (n, m) = (n.normalized()?, m.normalized()?);
            let line = n.cross(m);
            let size = line.len2();
            if size <= SAME_ANGLE * SAME_ANGLE {
                return None;
            }
            let middle = (a.picked + b.picked) * 0.5;
            let (to_a, to_b) = ((a.through - middle).dot(n), (b.through - middle).dot(m));
            Some(middle + (m.cross(line) * to_a - n.cross(line) * to_b) * (1.0 / size))
        }
        (Slope::Line(d), Slope::Plane(n)) => {
            let (d, n) = (d.normalized()?, n.normalized()?);
            let into = d.dot(n);
            if into.abs() <= SAME_ANGLE {
                return None;
            }
            Some(a.through + d * ((b.through - a.through).dot(n) / into))
        }
        (Slope::Plane(_), Slope::Line(_)) => meeting_point(b, a),
    }
}

/// The way an edge's dimension line stands off it, away from the material: between the outward
/// normals `normals` of the faces beside it, square to the edge from `start` to `end`. `None` for
/// an edge in the middle of a flat face or between two faces back to back.
#[must_use]
pub fn off_edge(start: Vec3, end: Vec3, normals: &[Vec3]) -> Option<Vec3> {
    let along = (end - start).normalized()?;
    let sum = normals.iter().fold(Vec3::ZERO, |sum, n| sum + *n);
    unit_above(sum - along * sum.dot(along), 1e-9)
}

/// On the screen: the line from `a` to `b` moved `gap` square to itself, to the side `out` points
/// to (upwards for a side it doesn't tell). A line seen end on moves along `out`, or up.
#[must_use]
pub fn beside_line(a: Vec2, b: Vec2, out: Vec2, gap: f64) -> [Vec2; 2] {
    // The screen's y grows downwards.
    let up = Vec2::new(0.0, -1.0);
    let side = match (b - a).unit_above(1e-3) {
        Some(along) => {
            let square = along.perp();
            let told = square.dot(out);
            let told = if told.abs() > 1e-3 {
                told
            } else {
                square.dot(up)
            };
            if told < 0.0 { square * -1.0 } else { square }
        }
        None => out.unit_above(1e-3).unwrap_or(up),
    };
    [a + side * gap, b + side * gap]
}

/// On the screen: the middle of a label of half size `half` that stands `gap` clear of the point
/// `end`, on the far side of it from `from`.
#[must_use]
pub fn label_past(from: Vec2, end: Vec2, half: Vec2, gap: f64) -> Vec2 {
    let side = |d: f64| if d < 0.0 { -1.0 } else { 1.0 };
    let out = end - from;
    let reach = Vec2::new(half.x + gap, half.y + gap);
    end + Vec2::new(side(out.x) * reach.x, side(out.y) * reach.y)
}

/// On the screen: the middle of a label of half size `half` that stands `gap` clear of the line
/// through `at` square to `out`, on the side `out` points to (up for no direction).
#[must_use]
pub fn label_off(at: Vec2, out: Vec2, half: Vec2, gap: f64) -> Vec2 {
    let out = out.unit_above(1e-3).unwrap_or(Vec2::new(0.0, -1.0));
    at + out * (out.x.abs() * half.x + out.y.abs() * half.y + gap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// Two things that reach `far` from each other.
    fn apart(far: f64) -> (Vec3, Vec3) {
        (Vec3::ZERO, v(0.0, far, 0.0))
    }

    fn face(normal: Vec3, picked: Vec3) -> AngleSide {
        AngleSide {
            slope: Slope::Plane(normal),
            through: picked,
            picked,
        }
    }

    fn edge(direction: Vec3, picked: Vec3) -> AngleSide {
        AngleSide {
            slope: Slope::Line(direction),
            through: picked,
            picked,
        }
    }

    /// The angle an arc shows is the measured one, and its two ends are as far round as it says.
    fn assert_shows(mark: &ArcMark, angle: f64) {
        assert!((mark.angle - angle).abs() < 1e-12, "{mark:?}");
        assert!((mark.from.len() - 1.0).abs() < 1e-12 && (mark.across.len() - 1.0).abs() < 1e-12);
        assert!(mark.from.dot(mark.across).abs() < 1e-12, "{mark:?}");
        assert!((opening(mark.from, mark.direction(angle)) - angle).abs() < 1e-9);
    }

    #[test]
    fn a_line_across_a_wall_is_level_with_the_pick_and_ends_on_it() {
        let wall = Round {
            center: v(30.0, 20.0, 5.0),
            axis: Vec3::Z,
            radius: 5.0,
            lo: -5.0,
            hi: 5.0,
        };
        for (pick, z) in [(v(35.0, 20.0, 8.0), 8.0), (v(35.0, 20.0, 40.0), 10.0)] {
            let [far, near] = across_round(&wall, Some(pick)).unwrap();
            assert!(near.dist(v(35.0, 20.0, z)) < 1e-12 && far.dist(v(25.0, 20.0, z)) < 1e-12);
        }
        // No pick, or one on the axis: between the plane's axes.
        for pick in [None, Some(v(30.0, 20.0, 5.0))] {
            let [far, near] = across_round(&wall, pick).unwrap();
            let half = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
            assert!(near.dist(v(30.0 + half, 20.0 + half, 5.0)) < 1e-12);
            assert!((near.dist(far) - 10.0).abs() < 1e-12);
        }
        assert!(
            across_round(
                &Round {
                    radius: f64::NAN,
                    ..wall
                },
                None
            )
            .is_none()
        );
        assert!(
            across_round(
                &Round {
                    axis: Vec3::ZERO,
                    ..wall
                },
                None
            )
            .is_none()
        );
    }

    #[test]
    fn a_tubes_and_a_balls_lines_run_through_their_centres() {
        let tube = tube_centre(v(0.0, 0.0, 1.0), Vec3::Z, 10.0, v(0.0, 12.0, 1.0)).unwrap();
        assert!(tube.dist(v(0.0, 10.0, 1.0)) < 1e-12);
        let [far, near] = across_ball(tube, 2.0, v(0.0, 12.0, 1.0)).unwrap();
        assert!(near.dist(v(0.0, 12.0, 1.0)) < 1e-12 && far.dist(v(0.0, 8.0, 1.0)) < 1e-12);
        assert!(tube_centre(Vec3::ZERO, Vec3::Z, 1.0, v(0.0, 0.0, 3.0)).is_none());
        assert!(across_ball(tube, 2.0, tube).is_none());
    }

    /// Two edges at 60° with one of them picked at the corner they share: the arc opens between the
    /// edges themselves, not across the corner.
    #[test]
    fn an_edge_picked_at_the_shared_corner_still_opens_its_own_way() {
        let slant = Vec3::new(0.5, 0.75_f64.sqrt(), 0.0);
        let side = |dir: Vec3, picked: Vec3| AngleSide {
            slope: Slope::Line(-dir),
            through: dir * 5.0,
            picked,
        };
        let (a, b) = (side(Vec3::X, Vec3::X * 3.0), side(slant, Vec3::ZERO));
        let third = std::f64::consts::FRAC_PI_3;
        let (mark, meets) = angle_mark(&a, &b, third, None).unwrap();
        assert!(meets && mark.from.dist(Vec3::X) < 1e-12);
        assert!(mark.direction(third).dist(slant) < 1e-12, "{mark:?}");
    }

    #[test]
    fn a_slots_width_and_length_run_through_its_middle() {
        let [width, length] =
            slot_lines([v(10.0, 5.0, 2.0), v(30.0, 5.0, 2.0)], Vec3::Z, 8.0).unwrap();
        assert_eq!(width, [v(20.0, 1.0, 2.0), v(20.0, 9.0, 2.0)]);
        assert_eq!(length, [v(6.0, 5.0, 2.0), v(34.0, 5.0, 2.0)]);
        assert!(slot_lines([Vec3::X, Vec3::X], Vec3::Z, 8.0).is_none());
    }

    #[test]
    fn two_faces_of_a_box_open_along_their_faces_at_the_common_edge() {
        let (top, side) = (
            face(Vec3::Z, v(30.0, 20.0, 10.0)),
            face(Vec3::X, v(60.0, 22.0, 5.0)),
        );
        let (mark, meets) = angle_mark(&top, &side, FRAC_PI_2, Some(apart(80.0))).unwrap();
        assert!(
            meets && mark.centre.dist(v(60.0, 21.0, 10.0)) < 1e-12,
            "{mark:?}"
        );
        assert!(
            mark.from.dist(v(-1.0, 0.0, 0.0)) < 1e-12
                && mark.across.dist(v(0.0, 0.0, -1.0)) < 1e-12
        );
        assert_shows(&mark, FRAC_PI_2);
        // The other way round it starts on the side.
        let (mark, _) = angle_mark(&side, &top, FRAC_PI_2, Some(apart(80.0))).unwrap();
        assert!(mark.from.dist(v(0.0, 0.0, -1.0)) < 1e-12, "{mark:?}");
    }

    #[test]
    fn a_chamfers_angle_is_the_one_measured_not_the_one_beside_it() {
        // Its normal leans 45° from the top's: the faces open by 135° through the material.
        let slope = v(1.0, 0.0, 1.0) * std::f64::consts::FRAC_1_SQRT_2;
        let (top, chamfer) = (
            face(Vec3::Z, v(30.0, 20.0, 10.0)),
            face(slope, v(58.0, 20.0, 9.0)),
        );
        let (mark, meets) = angle_mark(&top, &chamfer, FRAC_PI_4, Some(apart(80.0))).unwrap();
        assert!(
            meets && mark.centre.dist(v(57.0, 20.0, 10.0)) < 1e-9,
            "{mark:?}"
        );
        assert_shows(&mark, FRAC_PI_4);
        assert!(
            mark.direction(FRAC_PI_4).dot(slope).abs() < 1e-9,
            "along the chamfer: {mark:?}"
        );
        let (mark, _) = angle_mark(&top, &chamfer, 3.0 * FRAC_PI_4, Some(apart(80.0))).unwrap();
        assert_shows(&mark, 3.0 * FRAC_PI_4);
    }

    #[test]
    fn directions_that_do_not_meet_near_the_picks_open_at_the_first_pick() {
        let first = v(30.0, 0.0, 5.0);
        // Two sides back to back, two that run side by side, and two that meet a kilometre away.
        for (a, b, angle) in [
            (
                face(v(0.0, -1.0, 0.0), first),
                face(v(0.0, 1.0, 0.0), v(30.0, 40.0, 5.0)),
                PI,
            ),
            (
                face(v(0.0, 1.0, 0.0), first),
                face(v(0.0, 1.0, 0.0), v(30.0, 40.0, 5.0)),
                0.0,
            ),
            (
                face(v(0.0, 1.0, 0.0), first),
                face(v(det::sin(4e-5), det::cos(4e-5), 0.0), v(30.0, 40.0, 5.0)),
                4e-5,
            ),
            // Two edges that pass each other 10 apart, and two side by side.
            (
                edge(Vec3::X, first),
                edge(Vec3::Y, v(30.0, 0.0, 15.0)),
                FRAC_PI_2,
            ),
            (edge(Vec3::X, first), edge(Vec3::X, v(30.0, 40.0, 5.0)), 0.0),
            // An edge along a face.
            (
                edge(Vec3::X, first),
                face(Vec3::Z, v(30.0, 20.0, 10.0)),
                0.0,
            ),
        ] {
            let (mark, meets) = angle_mark(&a, &b, angle, Some(apart(80.0))).unwrap();
            assert!(!meets && mark.centre == first, "{a:?} {b:?}: {mark:?}");
            assert_shows(&mark, angle);
        }
    }

    #[test]
    fn an_edge_opens_from_the_face_it_stands_on() {
        let (up, floor) = (
            edge(Vec3::Z, v(10.0, 10.0, 4.0)),
            face(Vec3::Z, v(20.0, 10.0, 0.0)),
        );
        let (mark, meets) = angle_mark(&up, &floor, FRAC_PI_2, Some(apart(50.0))).unwrap();
        assert!(
            meets && mark.centre.dist(v(10.0, 10.0, 0.0)) < 1e-12,
            "{mark:?}"
        );
        assert!(
            mark.from.dist(Vec3::Z) < 1e-12 && mark.across.dist(Vec3::X) < 1e-12,
            "{mark:?}"
        );
    }

    #[test]
    fn a_corners_edges_open_between_them() {
        let (a, b) = (
            edge(Vec3::X, v(20.0, 0.0, 0.0)),
            edge(v(0.0, -1.0, 0.0), v(0.0, 30.0, 0.0)),
        );
        let (mark, meets) = angle_mark(&a, &b, FRAC_PI_2, Some(apart(60.0))).unwrap();
        assert!(meets && mark.centre.len() < 1e-12, "{mark:?}");
        assert!(
            mark.from.dist(Vec3::X) < 1e-12 && mark.across.dist(Vec3::Y) < 1e-12,
            "{mark:?}"
        );
    }

    #[test]
    fn a_sweep_begins_at_the_arcs_start_and_ends_at_its_end() {
        let (centre, start) = (v(55.0, 35.0, 10.0), v(60.0, 35.0, 10.0));
        let mark = sweep_mark(centre, Vec3::Z, start, FRAC_PI_2).unwrap();
        let points = mark.points(5.0, 8);
        assert_eq!(points.len(), 9);
        assert!(points[0].dist(start) < 1e-12 && points[8].dist(v(55.0, 40.0, 10.0)) < 1e-12);
        // More than half round too.
        let mark = sweep_mark(centre, Vec3::Z, start, 1.5 * PI).unwrap();
        assert!(mark.at(1.0, 5.0).dist(v(55.0, 30.0, 10.0)) < 1e-12);
        assert!(sweep_mark(centre, Vec3::Z, centre, 1.0).is_none());
    }

    #[test]
    fn a_dimension_line_stands_off_on_the_side_away_from_the_material() {
        let out = off_edge(Vec3::ZERO, v(60.0, 0.0, 0.0), &[Vec3::Z, v(0.0, -1.0, 0.0)]).unwrap();
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!(out.dist(v(0.0, -half, half)) < 1e-12);
        assert!(off_edge(Vec3::ZERO, v(60.0, 0.0, 0.0), &[Vec3::Z, v(0.0, 0.0, -1.0)]).is_none());

        let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0));
        assert_eq!(
            beside_line(a, b, Vec2::new(0.3, 2.0), 20.0),
            [Vec2::new(0.0, 20.0), Vec2::new(100.0, 20.0)]
        );
        assert_eq!(
            beside_line(b, a, Vec2::new(0.3, -2.0), 20.0),
            [Vec2::new(100.0, -20.0), Vec2::new(0.0, -20.0)]
        );
        // Told nothing: up. Seen end on: along `out`, or up.
        assert_eq!(
            beside_line(a, b, Vec2::new(5.0, 0.0), 20.0)[0],
            Vec2::new(0.0, -20.0)
        );
        assert_eq!(
            beside_line(a, a, Vec2::new(5.0, 0.0), 20.0),
            [Vec2::new(20.0, 0.0); 2]
        );
        assert_eq!(beside_line(a, a, a, 20.0), [Vec2::new(0.0, -20.0); 2]);
    }

    #[test]
    fn a_label_off_a_line_touches_none_of_it() {
        let (at, half) = (Vec2::new(50.0, 50.0), Vec2::new(30.0, 10.0));
        assert_eq!(
            label_off(at, Vec2::new(0.0, -7.0), half, 6.0),
            Vec2::new(50.0, 34.0)
        );
        assert_eq!(
            label_off(at, Vec2::new(7.0, 0.0), half, 6.0),
            Vec2::new(86.0, 50.0)
        );
        assert_eq!(
            label_off(at, Vec2::new(0.0, 0.0), half, 6.0),
            Vec2::new(50.0, 34.0)
        );
        // Leaning: the label's nearest corner is as far off the line.
        let out = Vec2::new(0.6, -0.8);
        let middle = label_off(at, out, half, 6.0);
        let nearest = middle + Vec2::new(-half.x, half.y);
        assert!(((nearest - at).dot(out) - 6.0).abs() < 1e-12);
    }

    #[test]
    fn a_label_past_an_end_leaves_the_line_clear() {
        let half = Vec2::new(30.0, 10.0);
        assert_eq!(
            label_past(Vec2::new(0.0, 0.0), Vec2::new(40.0, -40.0), half, 6.0),
            Vec2::new(76.0, -56.0)
        );
        assert_eq!(
            label_past(Vec2::new(0.0, 0.0), Vec2::new(-40.0, 40.0), half, 6.0),
            Vec2::new(-76.0, 56.0)
        );
    }

    /// A 270° wall of radius 5 about z, both rims cut into 90° and 180°, one piece the other way.
    #[test]
    fn a_wall_turns_as_far_as_the_pieces_of_its_rim_together() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let z = Vec3::new(0.0, 0.0, 1.0);
        let up = |h: f64| Vec3::new(0.0, 0.0, h);
        let rim = |h: f64| {
            let quarter = RimArc {
                centre: up(h),
                axis: z,
                start: Vec3::new(5.0, 0.0, h),
                angle: FRAC_PI_2,
            };
            let half = RimArc {
                centre: up(h),
                axis: -z,
                start: Vec3::new(0.0, -5.0, h),
                angle: PI,
            };
            [half, quarter]
        };
        let hole = RimArc {
            centre: up(9.0),
            axis: z,
            start: Vec3::new(1.0, 0.0, 9.0),
            angle: 1.5 * PI,
        };
        let arcs = [rim(0.0).as_slice(), &rim(10.0), &[hole]].concat();
        assert_eq!(nearest_rim(&arcs, 5.0, up(9.0)), [2, 3]);
        let mark = wall_sweep(&arcs, 5.0, (1.5 * PI, 1e-3), up(9.0)).unwrap();
        let ends = [mark.at(0.0, 5.0), mark.at(1.0, 5.0)];
        let wanted = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(0.0, -5.0, 10.0)];
        let joins = |[a, b]: [Vec3; 2]| a.dist(ends[0]) < 1e-9 && b.dist(ends[1]) < 1e-9;
        assert!(joins(wanted) || joins([wanted[1], wanted[0]]), "{ends:?}");
        assert!(
            mark.at(0.5, 5.0)
                .dist(Vec3::new(-5.0 * 0.5_f64.sqrt(), 5.0 * 0.5_f64.sqrt(), 10.0))
                < 1e-9
        );
        // A piece left out: the other rim, which is whole.
        let mark = wall_sweep(&arcs[..3], 5.0, (1.5 * PI, 1e-3), up(9.0)).unwrap();
        assert!(mark.centre.dist(up(0.0)) < 1e-12, "{mark:?}");
        assert!(wall_sweep(&arcs, 5.0, (1.0, 1e-3), up(9.0)).is_none());
        assert!(
            wall_sweep(&arcs[2..4], 5.0, (PI, 1e-3), up(9.0)).is_some(),
            "one piece alone"
        );
        assert!(wall_sweep(&[], 5.0, (1.0, 1e-3), up(9.0)).is_none());
    }
}
