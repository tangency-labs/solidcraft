//! solidcraft#46116: a wall drafted or moved beside a top or a floor made of two halves that run
//! smoothly into each other on a line through the wall's corner with the next one.

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use super::{all_fixes, order, split_by_plane, through, turned_to, volume};
use crate::boolean::{boolean, BooleanOp};
use crate::offset::{draft, offset_faces};
use crate::prism::extrude_planar_regions;
use crate::{make_box, Body, CheckLevel, Error};

/// One half of a top or a floor: its slope at the fold, and its curvature (1/mm).
type Half = [f64; 2];

/// The part: x between `ends`, y from two walls to 30, z from the floor to the top. The first wall is
/// y = 0 up to the corner at x = 20, the second goes on from there and climbs `climb` in y for each
/// 1 in x. The top and the floor are each a height at x = 20 and the halves to the left and the
/// right of it, one face where they are one plane.
#[derive(Clone, Copy)]
struct Part {
    top: (f64, [Half; 2]),
    floor: (f64, [Half; 2]),
    climb: f64,
    ends: [f64; 2],
}

/// How the walls move: drafted by the slope about a height, or in by a distance.
#[derive(Clone, Copy, Debug)]
enum Move {
    Draft { tangent: f64, about: f64 },
    Offset(f64),
}

impl Move {
    /// The same from the wall's other side.
    fn reversed(self) -> Move {
        match self {
            Move::Draft { tangent, about } => Move::Draft {
                tangent: -tangent,
                about,
            },
            Move::Offset(d) => Move::Offset(-d),
        }
    }
}

const FLAT: [Half; 2] = [[0.0, 0.0]; 2];
/// The issue's part: a top of two planes that fall 3 and 2.8 over 26.
const ISSUE: Part = Part {
    top: (32.0, [[-3.0 / 26.0, 0.0], [-2.8 / 26.0, 0.0]]),
    floor: (0.0, FLAT),
    climb: 0.25,
    ends: [0.0, 40.0],
};
/// tan 10 degrees.
const TAN_TEN: f64 = 0.176_326_980_708_464_98;
/// Drafted in from low on the walls, as in the issue.
const IN: Move = Move::Draft {
    tangent: TAN_TEN,
    about: 4.0,
};
/// Drafted out from half way up.
const OUT: Move = Move::Draft {
    tangent: -TAN_TEN,
    about: 16.0,
};

/// The centre of the arc a curved half is, and its radius.
fn circle(z0: f64, [slope, bend]: Half) -> ([f64; 2], f64) {
    let long = slope.hypot(1.0) * bend;
    ([20.0 - slope / long, z0 + 1.0 / long], 1.0 / bend.abs())
}

fn height(z0: f64, half: Half, x: f64) -> f64 {
    if half[1] == 0.0 {
        return z0 + half[0] * (x - 20.0);
    }
    let ([cx, cz], r) = circle(z0, half);
    cz - half[1].signum() * (r * r - (x - cx).powi(2)).sqrt()
}

impl Part {
    fn heights(&self, x: f64) -> [f64; 2] {
        let at = usize::from(x > 20.0);
        [self.floor, self.top].map(|(z0, halves)| height(z0, halves[at], x))
    }

    fn faces(&self) -> usize {
        let of = |halves: [Half; 2]| if one_plane(halves) { 1 } else { 2 };
        5 + of(self.top.1) + of(self.floor.1)
    }

    /// The section run along y, cut by the plan run along z.
    fn build(&self) -> Body {
        let [left, right] = [self.ends[0] - 6.0, self.ends[1] + 6.0];
        let run = |(z0, halves): (f64, [Half; 2]), back: bool| {
            let mut pieces = if one_plane(halves) {
                vec![(halves[0], [left, right])]
            } else {
                vec![(halves[0], [left, 20.0]), (halves[1], [20.0, right])]
            };
            if back {
                pieces.reverse();
                for (_, [a, b]) in &mut pieces {
                    std::mem::swap(a, b);
                }
            }
            pieces
                .into_iter()
                .map(move |(half, [a, b])| piece(z0, half, [a, b]))
        };
        let corner = |(z0, halves): (f64, [Half; 2]), x: f64| {
            Vec2::new(x, height(z0, halves[usize::from(x > 20.0)], x))
        };
        let mut segs: Vec<Seg2> = run(self.floor, false).collect();
        segs.push(Seg2::Line {
            a: corner(self.floor, right),
            b: corner(self.top, right),
        });
        segs.extend(run(self.top, true));
        segs.push(Seg2::Line {
            a: corner(self.top, left),
            b: corner(self.floor, left),
        });
        let plane = Plane {
            origin: Vec3::new(0.0, 0.0, 0.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
        };
        let section = prism(&plane, segs);
        let [left, right] = self.ends;
        let plan = [
            [left, 0.0],
            [20.0, 0.0],
            [right, self.climb * (right - 20.0)],
            [right, 30.0],
            [left, 30.0],
        ]
        .map(|[x, y]| Vec2::new(x, y));
        let plan = prism(&Plane::XY, Loop2::polygon(&plan).segs);
        boolean(section, plan, BooleanOp::Intersect)
            .unwrap()
            .unwrap()
    }

    /// The part with `walls` (1, 2 or both) moved.
    fn moved(&self, b: &Body, walls: &[usize], by: Move) -> Result<(), Error> {
        let o = order(b);
        let picked: Vec<usize> = walls
            .iter()
            .map(|&wall| match wall {
                1 => through(b, &o, [10.0, 0.0, 16.0]),
                _ => through(b, &o, [30.0, 10.0 * self.climb, 16.0]),
            })
            .collect();
        match by {
            Move::Draft { tangent, about } => {
                let z = [0.0, 0.0, 1.0];
                draft(b, &o, &picked, [0.0, 0.0, about], z, z, tangent.atan())
            }
            Move::Offset(d) => offset_faces(b, &o, &picked, -d),
        }
    }

    /// The moved part's volume: over x by Simpson's rule on either side of the fold, over z
    /// exactly, as both walls' y is linear in z. At an outside corner the part begins at the one
    /// farther in, at an inside corner at the other.
    fn by_hand(&self, walls: &[usize], by: Move) -> f64 {
        let in_by = |z: f64| match by {
            Move::Draft { tangent, about } => (z - about) * tangent,
            Move::Offset(d) => d,
        };
        let k = self.climb;
        let moves = |wall| if walls.contains(&wall) { 1.0 } else { 0.0 };
        let first = |z: f64| moves(1) * in_by(z);
        let second = |x: f64, z: f64| k * (x - 20.0) + moves(2) * k.hypot(1.0) * in_by(z);
        let over_z = |x: f64| {
            let [low, high] = self.heights(x);
            // how much farther in the second wall is, below and above
            let ahead = [low, high].map(|z| (second(x, z) - first(z)) * k.signum());
            let [most, least] = [ahead[0].max(ahead[1]), ahead[0].min(ahead[1])];
            let past = if least >= 0.0 {
                (most + least) / 2.0
            } else if most <= 0.0 {
                0.0
            } else {
                most * most / (2.0 * (most - least))
            };
            let first = (first(low) + first(high)) / 2.0;
            (high - low) * (30.0 - first - k.signum() * past)
        };
        let simpson = |a: f64, b: f64| {
            let h = (b - a) / 20_000.0;
            let inner: f64 = (1..20_000)
                .map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * over_z(a + h * f64::from(i)))
                .sum();
            h / 3.0 * (over_z(a) + inner + over_z(b))
        };
        simpson(self.ends[0], 20.0) + simpson(20.0 + 1e-12, self.ends[1])
    }
}

/// Whether the two halves are one plane.
fn one_plane([left, right]: [Half; 2]) -> bool {
    left[1] == 0.0 && left == right
}

/// The piece of a half from x = a to x = b, in the section's plane.
fn piece(z0: f64, half: Half, [a, b]: [f64; 2]) -> Seg2 {
    let end = |x: f64| Vec2::new(x, height(z0, half, x));
    if half[1] == 0.0 {
        return Seg2::Line {
            a: end(a),
            b: end(b),
        };
    }
    let ([cx, cz], radius) = circle(z0, half);
    let angle = |p: Vec2| (p.y - cz).atan2(p.x - cx);
    let (start, stop) = (angle(end(a)), angle(end(b)));
    Seg2::Arc {
        center: Vec2::new(cx, cz),
        radius,
        start,
        sweep: stop - start,
    }
}

/// The region within `segs` on `plane`, run 60 to either side of it.
fn prism(plane: &Plane, segs: Vec<Seg2>) -> Body {
    let region = Region2 {
        outer: Loop2 { segs },
        holes: vec![],
    };
    extrude_planar_regions(plane, &[region], -60.0, 60.0).unwrap()
}

/// What is wrong with `b`, which has the walls of `part`, once `walls` are moved `by`, if anything is:
/// its volume should be `want` then. A step left in front of the moved wall would be one more face.
fn wrong(part: &Part, b: &Body, walls: &[usize], by: Move, want: f64) -> Option<String> {
    let before = b.counts().unwrap()[0];
    if let Err(e) = part.moved(b, walls, by) {
        return Some(format!("walls {walls:?} {by:?}: refused: {e:?}"));
    }
    let got = volume(b);
    let report = b.check(CheckLevel::All).unwrap();
    let after = b.counts().unwrap()[0];
    let sound = b.is_manifold_solid().unwrap() && report.failures == 0;
    (!sound || after != before || (got - want).abs() > 1e-3).then(|| {
        format!(
            "walls {walls:?} {by:?}: {got}, by hand {want}, {after} faces, {} failures",
            report.failures
        )
    })
}

/// Every wall of every part moved every way, and that each comes out as by hand.
fn all_as_by_hand(parts: &[(String, Part)], walls: &[&[usize]], moves: &[Move]) {
    all_fixes();
    let mut said = Vec::new();
    for (what, part) in parts {
        for &walls in walls {
            for &by in moves {
                let b = part.build();
                assert_eq!(b.counts().unwrap()[0], part.faces(), "{what}, before");
                let want = part.by_hand(walls, by);
                said.extend(wrong(part, &b, walls, by, want).map(|why| format!("{what}, {why}")));
            }
        }
    }
    let tried = parts.len() * walls.len() * moves.len();
    assert!(
        said.is_empty(),
        "{} of {tried}:\n{}",
        said.len(),
        said.join("\n")
    );
}

/// The parts with `halves` for the top, over a flat floor, and for the floor, under a flat sloping
/// top.
fn on_top_and_below(what: &str, halves: [Half; 2], climb: f64) -> [(String, Part); 2] {
    let slope = (-5f64).to_radians().tan();
    let ends = [-10.0, 50.0];
    let top = Part {
        top: (32.0, halves),
        floor: (0.0, FLAT),
        climb,
        ends,
    };
    let below = Part {
        top: (32.0, [[slope, 0.0]; 2]),
        floor: (0.0, halves),
        climb,
        ends,
    };
    [
        (format!("top of {what}"), top),
        (format!("floor of {what}"), below),
    ]
}

/// Two planes, the left one 5 degrees down to the right, the other `bend` degrees up from it.
fn bent(bend: f64) -> [Half; 2] {
    [-5.0, bend - 5.0].map(|degrees: f64| [degrees.to_radians().tan(), 0.0])
}

const EVERY_MOVE: [Move; 4] = [IN, OUT, Move::Offset(3.0), Move::Offset(-3.0)];

/// The issue's part, one of a comment on it, and the issue's with the two slopes changed over: a
/// ridge in place of a valley, whose draft was refused. In the valley the draft left a step in front
/// of the wall, 2.12 mm^3 on the first part: the edge between the two walls ran up to the left half
/// of the top, carried on past the fold, and a strip of that half closed the gap to the right one.
#[test]
fn a_wall_drafted_at_a_corner_under_a_slight_fold_leaves_no_step() {
    let second = Part {
        top: (31.0, [[-3.0 / 26.0, 0.0], [-2.8 / 26.0, 0.0]]),
        climb: 0.35,
        ..ISSUE
    };
    for (part, want) in [(ISSUE, 35_022.478), (second, 33_529.096)] {
        let got = part.by_hand(&[1], IN);
        assert!((got - want).abs() < 1e-3, "{got}, not {want} as reported");
    }
    let ridge = Part {
        top: (32.0, [ISSUE.top.1[1], ISSUE.top.1[0]]),
        ..ISSUE
    };
    let parts = [
        ("the issue's", ISSUE),
        ("a second", second),
        ("a ridge", ridge),
    ]
    .map(|(what, part)| (what.to_string(), part));
    all_as_by_hand(&parts, &[&[1]], &[IN]);
}

/// One wall or both drafted in and out and moved in and out at an outside corner on a fold within
/// the tangency tolerance (0.5 degrees), in the top and in the floor.
#[test]
fn a_wall_moved_at_an_outside_corner_ends_on_the_half_it_lies_on() {
    let parts: Vec<(String, Part)> = [-0.49, -0.1, 0.1, 0.49]
        .into_iter()
        .flat_map(|bend| on_top_and_below(&format!("planes bent {bend}"), bent(bend), 0.25))
        .collect();
    all_as_by_hand(&parts, &[&[1], &[2], &[1, 2]], &EVERY_MOVE);
}

/// A wall moved by less than a micron. The edge that the corner opens along is too short for the
/// checks then, and the corner stays on the fold, as it did before.
#[test]
fn a_wall_moved_by_less_than_a_micron_on_a_slight_fold_is_still_moved() {
    let parts = [-0.3, -0.1, 0.3, 0.45]
        .map(|bend| on_top_and_below(&format!("planes bent {bend}"), bent(bend), 0.25)[0].clone());
    let moves = [Move::Offset(0.0006), Move::Offset(0.0008)];
    all_as_by_hand(&parts, &[&[2]], &moves);
}

/// The second wall moved over a folded floor: out by less than a micron, and drafted about a height
/// just above the corner, where it goes out by 0.0005. Over a floor folded by more than the tangency
/// tolerance the corner opens there as it did before. Over one folded by less, the corner on the floor
/// has to open beside its edge while the one on the top stays. The body has a face more than it had.
#[test]
fn a_wall_moved_by_little_at_a_slight_fold_is_still_moved_over_a_folded_floor() {
    all_fixes();
    let over = |bend: f64| Part {
        top: (32.0, bent(-0.3)),
        floor: (
            0.0,
            [2.0, 2.0 + bend].map(|d: f64| [d.to_radians().tan(), 0.0]),
        ),
        climb: 0.25,
        ends: [-10.0, 50.0],
    };
    let drafted = Move::Draft {
        tangent: TAN_TEN,
        about: 32.003,
    };
    let by_hand = over(5.0).by_hand(&[2], drafted);
    assert!((by_hand - 55_041.017).abs() < 1e-3, "{by_hand}");
    let by_hand = over(-0.4).by_hand(&[2], drafted);
    assert!((by_hand - 56_299.896).abs() < 1e-3, "{by_hand}");
    let out = [5.0, -3.0, 0.8]
        .into_iter()
        .flat_map(|bend| [0.0006, 0.0008].map(|d| (bend, Move::Offset(-d))));
    let mut said = Vec::new();
    for (bend, by) in out.chain([(5.0, drafted), (-0.4, drafted)]) {
        let part = over(bend);
        let b = part.build();
        let made = part.moved(&b, &[2], by);
        let (got, want) = (volume(&b), part.by_hand(&[2], by));
        if made.is_err() || (got - want).abs() > 1e-3 {
            said.push(format!(
                "floor bent {bend}, {by:?}: {made:?}, {got}, by hand {want}"
            ));
        }
        b.check_solid().unwrap();
    }
    assert!(said.is_empty(), "{}", said.join("\n"));
}

/// Two walls drafted in, one at a corner on a slight fold, the other over a strip of the top 2 wide
/// that it takes off. Made with the corner left on the fold, the body has a step in front of the
/// first wall and as many faces as before: 50625.975. Refused the new way, it stays refused.
#[test]
fn a_draft_that_takes_a_strip_off_elsewhere_leaves_no_step_either() {
    all_fixes();
    let down = |degrees: f64, width: f64| -width * degrees.to_radians().tan();
    let fold = Vec2::new(20.0, 32.0);
    let to = |from: Vec2, degrees: f64, width: f64| {
        Vec2::new(from.x + width, from.y + down(degrees, width))
    };
    let first = to(fold, 4.7, 3.0);
    let second = to(first, 1.7, 25.0);
    let section = [
        Vec2::new(-16.0, 0.0),
        Vec2::new(56.0, 0.0),
        to(second, 25.0, 8.0),
        second,
        first,
        fold,
        to(fold, 5.0, -36.0),
    ];
    let plan = [
        [-10.0, 0.0],
        [20.0, 0.0],
        [50.0, 7.5],
        [50.0, 30.0],
        [-10.0, 30.0],
    ]
    .map(|[x, y]| Vec2::new(x, y));
    let plane = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let section = prism(&plane, Loop2::polygon(&section).segs);
    let plan = prism(&Plane::XY, Loop2::polygon(&plan).segs);
    let b = boolean(section, plan, BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    assert_eq!(b.counts().unwrap()[0], 10);
    let (before, o) = (volume(&b), order(&b));
    let picked = [[10.0, 0.0, 16.0], [50.0, 20.0, 16.0]].map(|at| through(&b, &o, at));
    let z = [0.0, 0.0, 1.0];
    let made = draft(&b, &o, &picked, [0.0, 0.0, 4.0], z, z, TAN_TEN.atan());
    let want = if made.is_ok() { 50_615.240 } else { before };
    let got = volume(&b);
    assert!((got - want).abs() < 1e-3, "{made:?}: {got}, not {want}");
    b.check_solid().unwrap();
}

/// The part askew and away from the origin, either wall drafted in.
#[test]
fn a_wall_drafted_on_a_part_that_stands_askew_ends_on_the_half_it_lies_on() {
    all_fixes();
    let mut said = Vec::new();
    for bend in [-0.49, 0.49] {
        let [(_, part), _] = on_top_and_below("planes", bent(bend), 0.25);
        for (wall, at) in [(1, [10.0, 0.0, 16.0]), (2, [30.0, 2.5, 16.0])] {
            let b = part.build();
            let (up, at) = turned_to(&b, [300.0, -200.0, 50.0], [0.0, 0.0, 1.0], at);
            let ([x, y, z], [ux, uy, uz]) = (at, up);
            // the draft is about 4 above the floor, 12 under the picked point
            let about = [x - 12.0 * ux, y - 12.0 * uy, z - 12.0 * uz];
            let o = order(&b);
            let made = draft(
                &b,
                &o,
                &[through(&b, &o, at)],
                about,
                up,
                up,
                TAN_TEN.atan(),
            );
            let (got, want) = (volume(&b), part.by_hand(&[wall], IN));
            let faces = b.counts().unwrap()[0];
            if made.is_err() || faces != part.faces() || (got - want).abs() > 1e-3 {
                said.push(format!(
                    "bent {bend}, wall {wall}: {made:?}, {got}, by hand {want}, {faces} faces"
                ));
            }
            b.check_solid().unwrap();
        }
    }
    assert!(said.is_empty(), "{}", said.join("\n"));
}

/// The same where a plane runs into an arc, or an arc into another one that bends the other way: the
/// halves part by more the farther from the fold, and the edge the corner opens along is curved.
#[test]
fn a_wall_moved_where_a_plane_runs_into_an_arc_ends_on_the_half_it_lies_on() {
    let bend = 1.0 / 150.0;
    let [down, up] = [-5f64, 3.0].map(|degrees| degrees.to_radians().tan());
    let parts: Vec<(String, Part)> = [
        ("a plane and an arc down", [[down, 0.0], [down, -bend]]),
        ("a plane and an arc up", [[down, 0.0], [down, bend]]),
        ("an arc up and one down", [[up, bend], [up, -bend]]),
        ("an arc down and one up", [[up, -bend], [up, bend]]),
    ]
    .into_iter()
    .flat_map(|(what, halves)| on_top_and_below(what, halves, 0.25))
    .collect();
    all_as_by_hand(&parts, &[&[1], &[2]], &EVERY_MOVE);
}

/// A pocket of the part's form in a block, a fold of 0.49 degrees in its floor: the three edges at the
/// corner are concave instead of convex.
#[test]
fn a_pockets_wall_moved_on_a_slight_fold_ends_on_the_half_it_lies_on() {
    all_fixes();
    let mut said = Vec::new();
    for bend in [-0.49, 0.49] {
        let [_, (_, cut)] = on_top_and_below("planes", bent(bend), 0.25);
        let void = Part {
            top: (20.0, FLAT),
            ..cut
        };
        for walls in [&[1][..], &[2]] {
            for by in EVERY_MOVE {
                let block = make_box([-20.0; 3], [80.0, 70.0, 40.0]).unwrap();
                let b = boolean(block, cut.build(), BooleanOp::Subtract)
                    .unwrap()
                    .unwrap();
                assert_eq!(b.counts().unwrap()[0], 13);
                let want = 80.0 * 70.0 * 40.0 - void.by_hand(walls, by.reversed());
                said.extend(
                    wrong(&cut, &b, walls, by, want).map(|why| format!("bent {bend}, {why}")),
                );
            }
        }
    }
    assert!(said.is_empty(), "{}", said.join("\n"));
}

/// A flat top split along the line through the corner: its halves are one plane, and the split ends
/// on the moved wall. The part is longer than the issue's: drafted in, the second wall moves the
/// corner 20.4 along the first one, past the issue's end at x = 0.
#[test]
fn a_wall_moved_under_a_split_flat_top_ends_on_it() {
    all_fixes();
    let part = Part {
        top: (32.0, FLAT),
        ends: [-10.0, 50.0],
        ..ISSUE
    };
    let mut said = Vec::new();
    for walls in [&[1][..], &[2]] {
        for by in EVERY_MOVE {
            let b = split_by_plane(
                &part.build(),
                [10.0, 15.0, 32.0],
                ([20.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            );
            assert_eq!(b.counts().unwrap()[0], part.faces() + 1);
            said.extend(wrong(&part, &b, walls, by, part.by_hand(walls, by)));
        }
    }
    assert!(said.is_empty(), "{}", said.join("\n"));
}

/// What was right before stays so: a fold of more than the tangency tolerance at an outside corner,
/// and an inside corner under a top that falls away from the fold or over a floor that rises.
#[test]
fn a_sharper_fold_and_an_inside_corner_stay_as_they_were() {
    let sharper: Vec<(String, Part)> = [-3.0, -0.51, 0.51, 3.0]
        .into_iter()
        .flat_map(|bend| on_top_and_below(&format!("planes bent {bend}"), bent(bend), 0.25))
        .collect();
    all_as_by_hand(&sharper, &[&[1], &[2]], &EVERY_MOVE);
    let inside = [-3.0, -0.51]
        .map(|bend| on_top_and_below(&format!("planes bent {bend}"), bent(bend), -0.25)[0].clone());
    all_as_by_hand(&inside, &[&[1]], &[IN, Move::Offset(3.0)]);
    let inside = [0.51, 3.0]
        .map(|bend| on_top_and_below(&format!("planes bent {bend}"), bent(bend), -0.25)[1].clone());
    all_as_by_hand(&inside, &[&[1]], &[IN, Move::Offset(3.0)]);
}
