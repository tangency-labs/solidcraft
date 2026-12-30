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

use cad_values::Vec3;
use cad_values::curve_query::{KeptMeet, Meet, Meets};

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
    };
    let alike = alike(meets, &kept);
    kept.place = alike.iter().position(|&i| i == index)?;
    kept.of = alike.len();
    Some(kept)
}

/// The place of `meets` that `kept` is now: the one crossed the same way, and of several the one
/// at its place among them. Along a closed curve, whose start says nothing, and where there are
/// more of them than there were, it is the one nearest where `kept` was. `None` when none is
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
    let far = |i: usize| {
        meets
            .points
            .get(i)
            .map_or(f64::INFINITY, |m| m.at.dist(kept.at))
    };
    alike.into_iter().min_by(|&a, &b| far(a).total_cmp(&far(b)))
}

/// [`follow`] for a place a point projects to, which nothing goes through: the one where the face
/// lies most as it did there, by its normal. That says it wherever the point and the face are moved
/// to together, and as the point moves past the middle between two places. Of two that lie the same
/// way it is the one nearer to where `kept` was.
fn follow_foot(meets: &Meets, kept: &KeptMeet) -> Option<usize> {
    if meets.points.len() < kept.of {
        return None;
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
}
