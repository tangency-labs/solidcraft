//! The way a curve crosses what it meets, and one chosen crossing followed as the curves change.
//!
//! A line through a cylinder goes in on one side and out on the other, and it does so wherever the
//! line and the cylinder are moved: the way a crossing goes through tells the two apart, where
//! their places along the line or the distance to where one was would not (one of them may be gone,
//! or the other may now be nearer).
//!
//! Which way two curves cross depends on the side they are seen from: a sketch turned over shows
//! the same crossing the other way round. So the side is saved with the crossing
//! ([`KeptMeet::facing`]), and where only one of the two has been turned over, which leaves open
//! what is the same way, the crossing counts as gone rather than being taken for another one.
//!
//! Closed curves can cross the same way at several places, and a point can be straight over a face
//! at several. Which one was chosen is told by where it is on the curves or the face themselves
//! ([`Meet::own`]): that stays as it is wherever they are moved or turned to. Only where it says
//! nothing, as after an edit that has a closed curve start elsewhere, does the place in space count.

use cad_values::Vec3;
use cad_values::curve_query::{KeptMeet, Meet, Meets};

use crate::det::hypot;
use crate::vec_geom::Vec3Geom;

/// The sine of the angle between a curve and what it meets below which the two count as touching.
/// A touch is found to within the model's tolerance `e`, which leaves an angle of about
/// `sqrt(2 e / r)` at a radius `r`: 0.0045 for `e` = 1e-5 mm at 1 mm. A crossing this flat that
/// counts as a touch loses nothing: it is still found, and only its way through is left open.
const TOUCH: f64 = 1e-2;

/// Whether a curve running `along` only touches a second curve running along `across`, or, with
/// `on_surface`, a surface with the normal `across` (all of unit length).
#[must_use]
pub fn touches(along: Vec3, across: Vec3, on_surface: bool) -> bool {
    let sine = if on_surface {
        along.dot(across).abs()
    } else {
        along.cross(across).len()
    };
    sine <= TOUCH
}

/// The cosine below which two unit directions say nothing of the side they lie to: rounding.
const NO_SIDE: f64 = 1e-6;

/// Whether the unit direction `now` points against `before`; a zero one never does.
fn turned(now: Vec3, before: Vec3) -> bool {
    now.dot(before) < -NO_SIDE
}

/// `direction`, turned round where it runs more than a right angle away from `before`: for a line
/// whose own direction says nothing.
#[must_use]
pub fn towards(direction: Vec3, before: Vec3) -> Vec3 {
    if direction.dot(before) < 0.0 {
        -direction
    } else {
        direction
    }
}

/// How a picked curve lies.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lie {
    /// Whether it is one straight line.
    pub straight: bool,
    /// The unit normal of the plane it is drawn in or bends in, where it is known.
    pub normal: Option<Vec3>,
}

/// [`Meets::facing`] of two curves that lie as `lies` say, `kept` being the crossing chosen before.
/// A line turned about itself is the same line, so it lies as the curve it crosses does. A curve
/// with no plane (a freeform edge) is taken to lie as it did.
#[must_use]
pub fn facing(lies: [Lie; 2], kept: Option<&KeptMeet>) -> [Vec3; 2] {
    let [a, b] = lies;
    let one = |own: Lie, other: Lie, before: Option<Vec3>| {
        let bent = |lie: Lie| lie.normal.filter(|_| !lie.straight);
        let shared = bent(other).or(own.normal).or(other.normal);
        let found = match bent(own) {
            Some(normal) => Some(normal),
            None if own.straight => shared,
            None => before.or(shared),
        };
        found.unwrap_or(Vec3::ZERO)
    };
    [
        one(a, b, kept.map(|k| k.facing[0])),
        one(b, a, kept.map(|k| k.facing[1])),
    ]
}

/// Whether the curves of `meets` cross at `m` to the same side as they did at `kept`: seen from
/// each side they lie to, or, where they lie to none, in space.
fn same_side(meets: &Meets, m: &Meet, kept: &KeptMeet) -> bool {
    let (now, before) = (m.along.cross(m.across), kept.along.cross(kept.across));
    let mut told = false;
    for (n, k) in meets.facing.into_iter().zip(kept.facing) {
        let (n, k) = (n.dot(now), k.dot(before));
        if n.abs() <= NO_SIDE || k.abs() <= NO_SIDE {
            continue;
        }
        if (n > 0.0) != (k > 0.0) {
            return false;
        }
        told = true;
    }
    told || now.dot(before) > 0.0
}

/// Whether the curve of `meets` goes through the surface at `m` the way it did at `kept`: both out
/// of it or both into it. A plane has no inside, so one that faces the other way (its normal
/// reversed) is the same plane, unless the curve was turned over with it. A curve turned over by
/// itself goes no way that can be told from the other.
fn same_through(meets: &Meets, m: &Meet, kept: &KeptMeet) -> bool {
    let [curve, plane] = meets.facing;
    let [curve_before, plane_before] = kept.facing;
    let reversed = match (turned(curve, curve_before), turned(plane, plane_before)) {
        (true, false) => return false,
        (false, reversed) => reversed,
        (true, true) => false,
    };
    ((m.along.dot(m.across) > 0.0) != reversed) == (kept.along.dot(kept.across) > 0.0)
}

/// The places of `meets` crossed the same way as `kept`, by their index. A touch goes either way.
fn alike(meets: &Meets, kept: &KeptMeet) -> Vec<usize> {
    let same = |m: &Meet| {
        m.touch
            || touches(kept.along, kept.across, meets.on_surface)
            || if meets.on_surface {
                same_through(meets, m, kept)
            } else {
                same_side(meets, m, kept)
            }
    };
    (0..meets.points.len())
        .filter(|&i| meets.points.get(i).is_some_and(same))
        .collect()
}

/// Place `index` of `meets` as it is saved; `None` past its places. A zero is saved without a
/// sign, which moving the place into another frame and back would lose.
#[must_use]
pub fn keep(meets: &Meets, index: usize) -> Option<KeptMeet> {
    let m = meets.points.get(index)?;
    let mut kept = KeptMeet {
        at: m.at + Vec3::ZERO,
        along: m.along + Vec3::ZERO,
        across: m.across + Vec3::ZERO,
        place: 0,
        of: 0,
        facing: meets.facing.map(|n| n + Vec3::ZERO),
        own: Some(m.own.map(|x| x + 0.0)),
    };
    let alike = alike(meets, &kept);
    kept.place = alike.iter().position(|&i| i == index)?;
    kept.of = alike.len();
    Some(kept)
}

/// The place of `meets` that `kept` is now: the one crossed the same way, and of several the one
/// at its place among them. Along a closed curve, whose order can start elsewhere, and where there
/// are more of them than there were, it is the one at the same place of the curves ([`on_the_same`]),
/// and where that says nothing the one nearest where `kept` was. `None` when none is
/// crossed that way, or fewer than there were: the chosen one may be the one that is gone. Two that
/// can meet at one place only meet at the one there is.
#[must_use]
pub fn follow(meets: &Meets, kept: &KeptMeet) -> Option<usize> {
    if meets.once && meets.points.len() == 1 {
        return Some(0);
    }
    if kept.along == Vec3::ZERO {
        return follow_foot(meets, kept);
    }
    let alike = alike(meets, kept);
    if alike.len() < kept.of {
        return None;
    }
    if alike.len() == kept.of && !meets.closed {
        return alike.get(kept.place).copied();
    }
    if let Some(same) = on_the_same(meets, &alike, kept) {
        return Some(same);
    }
    let far = |i: usize| {
        meets
            .points
            .get(i)
            .map_or(f64::INFINITY, |m| m.at.dist(kept.at))
    };
    alike.into_iter().min_by(|&a, &b| far(a).total_cmp(&far(b)))
}

/// How much nearer than the next one a place has to be to the kept one, on the curves or the face
/// themselves, to be the same: a quarter as far.
const NEARER: f64 = 0.25;

/// The part of a curve or a face below which two places on it are as near as each other: well above
/// what the model's tolerance leaves open.
const OWN: f64 = 1e-4;

/// The one of the places `among` that is where `kept` was on the picks themselves ([`Meet::own`]).
/// Two curves each say it by themselves: one of them may have been drawn anew or turned about its own
/// centre. `None` where neither does, where they do not agree, and where `kept` has no such place.
fn on_the_same(meets: &Meets, among: &[usize], kept: &KeptMeet) -> Option<usize> {
    let own = kept.own?;
    let apart = |m: &Meet| {
        let mut out = [0.0; 2];
        for (((out, now), before), round) in out.iter_mut().zip(m.own).zip(own).zip(meets.round) {
            let far = (now - before).abs();
            *out = if round { far.min(1.0 - far) } else { far };
        }
        out
    };
    let nearest = |by: fn([f64; 2]) -> f64| {
        let far = |&i: &usize| Some((i, by(apart(meets.points.get(i)?)) + OWN));
        let mut all: Vec<(usize, f64)> = among.iter().filter_map(far).collect();
        all.sort_by(|a, b| a.1.total_cmp(&b.1));
        match all.as_slice() {
            [(only, _)] => Some(*only),
            [(first, near), (_, next), ..] if *near <= NEARER * next => Some(*first),
            _ => None,
        }
    };
    if meets.on_surface {
        return nearest(|[a, b]| hypot(a, b));
    }
    match (nearest(|[a, _]| a), nearest(|[_, b]| b)) {
        (Some(a), Some(b)) if a != b => None,
        (a, b) => a.or(b),
    }
}

/// [`follow`] for a place a point projects to, which nothing goes through: the one at the same
/// place of the face ([`on_the_same`]), wherever the face is moved or turned to. Where that says
/// nothing it is the one where the face lies most as it did there, by its normal. That says it
/// wherever the point and the face are moved to together, and as the point moves past the middle
/// between two places. Of two that lie the same way it is the one nearer to where `kept` was.
fn follow_foot(meets: &Meets, kept: &KeptMeet) -> Option<usize> {
    if meets.points.len() < kept.of {
        return None;
    }
    let all: Vec<usize> = (0..meets.points.len()).collect();
    if let Some(same) = on_the_same(meets, &all, kept) {
        return Some(same);
    }
    let mut best: Option<(usize, f64, f64)> = None;
    for (i, m) in meets.points.iter().enumerate() {
        let (lies, far) = (m.across.dot(kept.across), m.at.dist(kept.at));
        let better = best.is_none_or(|(_, by, nearest)| {
            lies > by + NO_SIDE || (lies >= by - NO_SIDE && far < nearest)
        });
        if better {
            best = Some((i, lies, far));
        }
    }
    best.map(|(i, ..)| i)
}

/// A line over an interval of its parameter (0 at the first of `ends`, 1 at the second) turned
/// round where it runs more than a right angle away from `before`: the same part of the same line,
/// for an edge or an axis whose own direction says nothing.
#[must_use]
pub fn run_along(ends: [Vec3; 2], interval: [f64; 2], before: Vec3) -> ([Vec3; 2], [f64; 2]) {
    let ([start, end], [from, to]) = (ends, interval);
    if (end - start).dot(before) < 0.0 {
        ([end, start], [1.0 - to, 1.0 - from])
    } else {
        (ends, interval)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// The places where the line along +x at height `y` meets a circle or cylinder of radius `r`
    /// about `(cx, 0)`, by hand: `cx ± sqrt(r² - y²)`, the normal pointing away from the centre.
    fn through(cx: f64, r: f64, y: f64) -> Meets {
        let half = r * r - y * y;
        let xs = if half < 0.0 {
            vec![]
        } else if half == 0.0 {
            vec![0.0]
        } else {
            vec![-half.sqrt(), half.sqrt()]
        };
        let points = xs
            .into_iter()
            .map(|x| {
                let across = Vec3::new(x / r, y / r, 0.0);
                Meet {
                    at: Vec3::new(cx + x, y, 0.0),
                    along: Vec3::X,
                    across,
                    touch: touches(Vec3::X, across, true),
                    own: [0.0; 2],
                }
            })
            .collect();
        Meets {
            points,
            on_surface: true,
            ..Meets::default()
        }
    }

    #[test]
    fn the_way_out_stays_the_way_out() {
        let mut six = through(0.0, 10.0, 6.0);
        six.points[1].across.z = -0.0;
        let kept = keep(&six, 1).unwrap();
        assert_eq!((kept.at.x, kept.place, kept.of), (8.0, 0, 1));
        let signs = [kept.at, kept.along, kept.across].map(|v| [v.x, v.y, v.z].map(f64::to_bits));
        assert!(
            !signs.as_flattened().contains(&(-0.0_f64).to_bits()),
            "{kept:?}"
        );
        let x = |m: &Meets| follow(m, &kept).map(|i| m.points[i].at.x);
        assert_eq!(x(&through(0.0, 10.0, 8.0)), Some(6.0));
        assert_eq!(x(&through(0.0, 10.0, 10.0)), Some(0.0), "a touch is both");
        assert_eq!(x(&through(0.0, 10.0, 11.0)), None);
        // moved by 20, the way in (12) is nearer to where the way out was (8)
        assert_eq!(x(&through(20.0, 10.0, 6.0)), Some(28.0));
        // the line ends inside: only the way in is left, which was not chosen
        let mut short = through(0.0, 10.0, 6.0);
        short.points.pop();
        assert_eq!(x(&short), None);
    }

    #[test]
    fn of_several_ways_out_the_place_counts() {
        // through two rings of one surface: in, out, in, out
        let two = |gap: f64| {
            let mut m = through(0.0, 10.0, 6.0);
            m.points.extend(through(gap, 10.0, 6.0).points);
            m
        };
        let kept = keep(&two(40.0), 3).unwrap();
        assert_eq!((kept.place, kept.of), (1, 2));
        let now = two(100.0);
        assert_eq!(follow(&now, &kept), Some(3));
        // one of the two is gone: it may be the chosen one
        assert_eq!(follow(&through(40.0, 10.0, 6.0), &kept), None);
        // a closed curve starts anywhere, so the nearest one is taken
        let mut turned = two(40.0);
        turned.points.rotate_left(2);
        turned.closed = true;
        assert_eq!(follow(&turned, &kept), Some(1));
    }

    /// The line along +x through the circle of radius 10 about the origin at (x, y), the circle
    /// running anticlockwise seen from `up` (+z or -z): its tangent is `up × (x, y)`.
    fn on_circle(x: f64, y: f64, up: Vec3) -> Meet {
        Meet {
            at: Vec3::new(x, y, 0.0),
            along: Vec3::X,
            across: up.cross(Vec3::new(x / 10.0, y / 10.0, 0.0)),
            touch: x == 0.0,
            own: [0.0; 2],
        }
    }

    fn in_plane(points: Vec<Meet>, facing: [Vec3; 2]) -> Meets {
        Meets {
            points,
            facing,
            ..Meets::default()
        }
    }

    #[test]
    fn curves_cross_to_one_side_or_the_other() {
        let at = |x: f64, y: f64| on_circle(x, y, Vec3::Z);
        for facing in [[Vec3::ZERO; 2], [Vec3::Z; 2]] {
            let meets = |points: Vec<Meet>| in_plane(points, facing);
            let kept = keep(&meets(vec![at(-8.0, 6.0), at(8.0, 6.0)]), 1).unwrap();
            assert_eq!((kept.place, kept.of), (0, 1));
            assert_eq!(
                follow(&meets(vec![at(-6.0, 8.0), at(6.0, 8.0)]), &kept),
                Some(1)
            );
            assert_eq!(follow(&meets(vec![at(0.0, 10.0)]), &kept), Some(0));
            assert_eq!(follow(&meets(vec![at(-6.0, 8.0)]), &kept), None);
        }
    }

    #[test]
    fn a_crossing_stays_where_the_sketch_is_turned_over() {
        let both = |y: f64, up: Vec3, facing: [Vec3; 2]| {
            in_plane(vec![on_circle(-8.0, y, up), on_circle(8.0, y, up)], facing)
        };
        let kept = keep(&both(6.0, Vec3::Z, [Vec3::Z; 2]), 1).unwrap();
        // half a turn about x takes (8, 6) to (8, -6), and what faced +z faces -z
        let over = both(-6.0, -Vec3::Z, [-Vec3::Z; 2]);
        assert_eq!(follow(&over, &kept), Some(1));
        // of two bent curves only the second is turned over: which way is the same is open
        let one = both(6.0, -Vec3::Z, [Vec3::Z, -Vec3::Z]);
        assert_eq!(follow(&one, &kept), None);
        // a quarter turn about x, to (8, 0, 6) with the normal -y
        let mut quarter = both(6.0, Vec3::Z, [-Vec3::Y; 2]);
        for m in &mut quarter.points {
            m.at = Vec3::new(m.at.x, 0.0, m.at.y);
            m.across = Vec3::new(m.across.x, 0.0, m.across.y);
        }
        assert_eq!(follow(&quarter, &kept), Some(1));
    }

    #[test]
    fn a_plane_facing_the_other_way_is_the_same_plane() {
        // the circle of radius 10 about the origin, anticlockwise from `up`, through y = 0
        let meets = |up: Vec3, normal: Vec3| Meets {
            points: [10.0, -10.0]
                .map(|x| Meet {
                    at: Vec3::new(x, 0.0, 0.0),
                    along: up.cross(Vec3::new(x / 10.0, 0.0, 0.0)),
                    across: normal,
                    touch: false,
                    own: [0.0; 2],
                })
                .to_vec(),
            on_surface: true,
            closed: true,
            facing: [up, normal],
            ..Meets::default()
        };
        let kept = keep(&meets(Vec3::Z, Vec3::Y), 0).unwrap();
        for (up, normal, want) in [
            (Vec3::Z, -Vec3::Y, Some(0)),
            // half a turn about x turns both over and leaves (10, 0, 0) where it is
            (-Vec3::Z, -Vec3::Y, Some(0)),
            (-Vec3::Z, Vec3::Y, None),
        ] {
            assert_eq!(follow(&meets(up, normal), &kept), want, "{up:?} {normal:?}");
        }
    }

    #[test]
    fn two_lines_meet_at_the_same_place_whichever_way_they_run() {
        let meets = |along: Vec3, across: Vec3| Meets {
            points: vec![Meet {
                at: Vec3::ZERO,
                along,
                across,
                touch: false,
                own: [0.0; 2],
            }],
            once: true,
            ..Meets::default()
        };
        let kept = keep(&meets(Vec3::X, Vec3::Y), 0).unwrap();
        assert_eq!(follow(&meets(-Vec3::X, Vec3::Y), &kept), Some(0));
        assert_eq!(
            follow(
                &Meets {
                    once: true,
                    ..Meets::default()
                },
                &kept
            ),
            None
        );
    }

    /// The places (±x, z) of the trough z = x² / 40 a point over it projects to, moved by `by`: the
    /// normal there is along (∓x / 20, 1).
    #[test]
    fn a_place_a_point_projects_to_is_told_by_the_way_the_face_lies() {
        let foot = |x: f64, by: f64| {
            let long = (1.0 + x * x / 400.0).sqrt();
            Meet {
                at: Vec3::new(x + by, 0.0, x * x / 40.0),
                along: Vec3::ZERO,
                across: Vec3::new(-x / 20.0 / long, 0.0, 1.0 / long),
                touch: true,
                own: [0.0; 2],
            }
        };
        let meets = |points: Vec<Meet>| Meets {
            points,
            on_surface: true,
            ..Meets::default()
        };
        let kept = keep(&meets(vec![foot(-10.0, 0.0), foot(10.0, 0.0)]), 1).unwrap();
        assert_eq!((kept.place, kept.of), (1, 2));
        // the other one is nearer now and comes first
        let moved = meets(vec![foot(-10.8, 0.0), foot(9.0, 0.0)]);
        assert_eq!(follow(&moved, &kept), Some(1));
        let swapped = meets(vec![foot(10.8, 0.0), foot(-9.0, 0.0)]);
        assert_eq!(follow(&swapped, &kept), Some(0));
        // moved by 100 with the face, the other one (90) is nearer to where it was (10)
        let far = meets(vec![foot(-10.0, 100.0), foot(10.0, 100.0)]);
        assert_eq!(follow(&far, &kept), Some(1));
        assert_eq!(follow(&meets(vec![foot(10.0, 0.0)]), &kept), None);
    }

    #[test]
    fn a_line_lies_as_the_curve_it_crosses() {
        let line = |normal| Lie {
            straight: true,
            normal,
        };
        let bent = |normal| Lie {
            straight: false,
            normal,
        };
        let (y, z) = (Some(Vec3::Y), Some(Vec3::Z));
        assert_eq!(facing([line(y), bent(z)], None), [Vec3::Z; 2]);
        assert_eq!(facing([bent(y), bent(z)], None), [Vec3::Y, Vec3::Z]);
        // a freeform edge has no plane: it is taken to lie as it did
        let edge = facing([line(z), bent(None)], None);
        assert_eq!(edge, [Vec3::Z; 2]);
        let kept = KeptMeet {
            facing: edge,
            ..keep(&through(0.0, 10.0, 6.0), 0).unwrap()
        };
        let turned = facing([line(Some(-Vec3::Z)), bent(None)], Some(&kept));
        assert_eq!(turned, [-Vec3::Z, Vec3::Z]);
        assert_eq!(facing([line(None), bent(None)], None), [Vec3::ZERO; 2]);
    }

    #[test]
    fn a_line_is_turned_to_run_the_way_it_did() {
        let ends = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
        assert_eq!(run_along(ends, [0.0, 0.25], Vec3::X), (ends, [0.0, 0.25]));
        // x from 0 to 2.5 along +x is, along -x from 10, the parameter from 0.75 to 1
        let turned = run_along(ends, [0.0, 0.25], -Vec3::X);
        assert_eq!(turned, ([ends[1], ends[0]], [0.75, 1.0]));
        let whole = [f64::NEG_INFINITY, f64::INFINITY];
        assert_eq!(run_along(ends, whole, -Vec3::X).1, whole);
    }

    /// The elliptic wall of radii 20 and 10 about z, turned by `deg`, seen from its axis: the ends of
    /// the short axis, a quarter and three quarters along the ellipse from the long axis, half way up.
    #[test]
    fn a_place_stays_on_a_wall_that_turns() {
        let feet = |deg: f64| {
            let (s, c) = crate::det::sin_cos(deg.to_radians());
            let foot = |n: Vec3, on: f64| Meet {
                at: n * 10.0,
                along: Vec3::ZERO,
                across: n,
                touch: true,
                own: [on, 0.5],
            };
            let n = Vec3::new(-s, c, 0.0);
            Meets {
                points: vec![foot(n, 0.25), foot(-n, 0.75)],
                on_surface: true,
                round: [true, false],
                ..Meets::default()
            }
        };
        for index in [0, 1] {
            let kept = keep(&feet(0.0), index).unwrap();
            for deg in [45.0, 89.0, 91.0, 180.0, 270.0] {
                assert_eq!(follow(&feet(deg), &kept), Some(index), "{index} by {deg}");
            }
            // saved without the place on the face, it is told by the way the face lies
            let older = KeptMeet { own: None, ..kept };
            assert_eq!(follow(&feet(89.0), &older), Some(index));
        }
    }

    /// x²/4 + y² = 1 and x² + y²/4 = 1, anticlockwise from their ends on +x, cross at (±r, ±r) with
    /// r = √0.8: at the angle atan2(r, r / 2) = 63.43° of the first and atan2(r / 2, r) = 26.57° of
    /// the second, and so on round. Moved by (d, d) with d > r the opposite crossing is the nearer one.
    fn two_ellipses(d: f64, start: f64) -> Meets {
        let r = 0.8f64.sqrt();
        let at = [(r, r), (-r, r), (-r, -r), (r, -r)];
        let part =
            |y: f64, x: f64| (crate::det::atan2(y, x) / std::f64::consts::TAU).rem_euclid(1.0);
        let points = at.map(|(x, y)| Meet {
            at: Vec3::new(x + d, y + d, 0.0),
            along: Vec3::new(-4.0 * y, x, 0.0) / hypot(4.0 * y, x),
            across: Vec3::new(-y, 4.0 * x, 0.0) / hypot(y, 4.0 * x),
            touch: false,
            own: [(part(y, x / 2.0) + start).rem_euclid(1.0), part(y / 2.0, x)],
        });
        Meets {
            points: points.to_vec(),
            closed: true,
            round: [true; 2],
            facing: [Vec3::Z; 2],
            ..Meets::default()
        }
    }

    #[test]
    fn closed_curves_moved_together_keep_the_crossing() {
        for index in 0..4 {
            let kept = keep(&two_ellipses(0.0, 0.0), index).unwrap();
            assert_eq!(kept.of, 2);
            for d in [0.5, 0.89, 0.9, 4.0, -4.0] {
                let now = two_ellipses(d, 0.0);
                assert_eq!(follow(&now, &kept), Some(index), "{index} by {d}");
            }
            // the first ellipse starts elsewhere: the second one still says it, but where the two say
            // different things the place in space does
            for start in [0.2, 0.5] {
                let now = two_ellipses(0.1, start);
                assert_eq!(follow(&now, &kept), Some(index), "{index} from {start}");
            }
            assert_eq!(follow(&two_ellipses(4.0, 0.3), &kept), Some(index));
            // chosen right at the start of the first one, which can come out as its end
            let first = two_ellipses(0.0, 0.0).points[index].own[0];
            let kept = keep(&two_ellipses(0.0, -first), index).unwrap();
            for start in [-first, -first - 1e-12] {
                let now = two_ellipses(4.0, start);
                assert_eq!(follow(&now, &kept), Some(index), "{index} at {start}");
            }
        }
    }
}
