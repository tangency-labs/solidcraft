//! One wall of a corner moved or drafted where an end face of the part changes slope at that corner: the
//! crease stays where it was at both ends (tangency-labs/solidcraft#39608). Every volume is by
//! hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::prism::extrude_planar_regions;
use solidcore_ops::{draft, offset_faces, Body, BooleanOp, CheckLevel};
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

/// The corner's x, and that of every crease.
const S: f64 = 20.0;
/// The part runs from x = 0 to here,
const END: f64 = 40.0;
/// and from its two walls to y = here.
const BACK: f64 = 30.0;

/// The solid over the polygon `points` of `plane`, from `start` to `end` along its normal.
fn prism(plane: &Plane, points: &[[f64; 2]], start: f64, end: f64) -> Body {
    let corners: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let region = Region2 {
        outer: Loop2::polygon(&corners),
        holes: vec![],
    };
    extrude_planar_regions(plane, &[region], start, end).unwrap()
}

/// The height over `base` at `x` of a face that has the slope `left` before the crease and
/// `right` after it.
fn height(base: f64, [left, right]: [f64; 2], x: f64) -> f64 {
    base + (x - S) * if x < S { left } else { right }
}

/// The part: walls y = 0 (x < 20) and y = `slope` (x - 20) in front, y = 30 behind, between a
/// lower face through z = 0 and an upper one through z = 40 at x = 20 with the slopes `lower`
/// and `upper`.
fn part(slope: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    part_to(40.0, slope, lower, upper)
}

/// [`part`] with its upper face through z = `top` at x = 20.
fn part_to(top: f64, slope: f64, lower: [f64; 2], upper: [f64; 2]) -> Body {
    let far = slope * (END - S);
    let plan = [[0.0, 0.0], [S, 0.0], [END, far], [END, BACK], [0.0, BACK]];
    let block = prism(&Plane::XY, &plan, -60.0, 100.0);
    let mut side = Vec::new();
    for x in [-5.0, S, END + 5.0] {
        if x != S || lower[0] != lower[1] {
            side.push([x, height(0.0, lower, x)]);
        }
    }
    for x in [END + 5.0, S, -5.0] {
        if x != S || upper[0] != upper[1] {
            side.push([x, height(top, upper, x)]);
        }
    }
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0, 0.0, 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let between = prism(&upright, &side, -100.0, 100.0);
    boolean(block, between, BooleanOp::Intersect)
        .unwrap()
        .unwrap()
}

/// The volume of [`part`] with the front walls moved out by `out`. Over x the part is
/// `30 - front(x)` deep and `upper(x) - lower(x)` high, where `front` is the lower of the two
/// walls' lines at an inside corner (`slope < 0`) and the higher at an outside one, a wall of
/// slope m moved out by d being `d sqrt(1 + m^2)` lower. Between the crease and the walls' new
/// corner both are straight in x, so Simpson's rule on each piece is exact.
fn by_hand(slope: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    by_hand_to(40.0, slope, lower, upper, out)
}

/// [`by_hand`] for [`part_to`].
fn by_hand_to(top: f64, slope: f64, lower: [f64; 2], upper: [f64; 2], out: [f64; 2]) -> f64 {
    let second = out[1] * (1.0 + slope * slope).sqrt();
    let lines = |x: f64| (-out[0], slope * (x - S) - second);
    let front = |x: f64| {
        let (a, b) = lines(x);
        if slope < 0.0 {
            a.min(b)
        } else {
            a.max(b)
        }
    };
    let corner = S + (second - out[0]) / slope;
    let section = |x: f64| (BACK - front(x)) * (height(top, upper, x) - height(0.0, lower, x));
    let piece =
        |a: f64, b: f64| (b - a) / 6.0 * (section(a) + 4.0 * section((a + b) / 2.0) + section(b));
    let (first, last) = (S.min(corner), S.max(corner));
    piece(0.0, first) + piece(first, last) + piece(last, END)
}

/// Whether the faces of slopes `end` lean by 45 degrees: a crease there may be refused, as its
/// corner looks like a leaning step's, but never comes out wrong.
fn steep(end: [f64; 2]) -> bool {
    end.iter().any(|s| s.abs() >= 1.0)
}

/// Each wall in turn moved out and in, at an inside and an outside corner, under an upper face
/// that dips or peaks there and over a flat or a creased lower one.
///
/// Where both the walls' edge and the crease are inside edges, two of the four edges at the
/// corner are inside and two outside, by turns. The four faces no longer meet in one point once
/// a wall has moved, and each edge was ended at the nearer of its two cuts, which let the sloped
/// face at one end run on past the crease with no message.
#[test]
fn a_crease_at_a_corner_stays_when_a_wall_beside_it_moves() {
    let flat = [0.0, 0.0];
    let ends = [
        (flat, [-0.3, 0.4]),
        (flat, [0.0, 0.5]),
        (flat, [0.3, -0.4]),
        ([0.5, -0.25], flat),
        ([-0.5, 0.25], flat),
        ([1.0, -1.0], [0.6, 0.0]),
        ([0.4, -0.2], [-0.2, 0.7]),
    ];
    let (mut wrong, mut refused) = (Vec::new(), 0);
    for slope in [-0.5, 0.5] {
        for (lower, upper) in ends {
            let start = part(slope, lower, upper);
            let got = start.volume(1e-10).unwrap();
            let want = by_hand(slope, lower, upper, [0.0; 2]);
            assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
            for d in [-1.5, -0.3, 0.3, 1.5] {
                for (wall, out) in [[d, 0.0], [0.0, d]].into_iter().enumerate() {
                    let what = format!("slope {slope}, {lower:?} {upper:?}, wall {wall} by {d}");
                    let b = start.copy().unwrap();
                    let order = b.to_record().unwrap().1;
                    let at = [[10.0, 0.0, 20.0], [30.0, 10.0 * slope, 20.0]];
                    let f = b.face_at(&order, at.into_iter().nth(wall).unwrap(), 1e-3);
                    if let Err(e) = offset_faces(&b, &order, &[f.unwrap().expect("a wall")], d) {
                        if steep(lower) || steep(upper) {
                            refused += 1;
                        } else {
                            wrong.push(format!("{what}: {e}"));
                        }
                        continue;
                    }
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{what}: {}", report.text);
                    let got = b.volume(1e-10).unwrap();
                    let want = by_hand(slope, lower, upper, out);
                    if (got - want).abs() > 1e-8 * want {
                        wrong.push(format!("{what}: {got}, not {want}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(refused <= 4, "{refused} moves under a steep roof refused");
}

/// The first wall moved in 3.454 at an inside corner where both end faces change slope. At the upper
/// end the creases are told from the walls' edge; at the lower one a sloped face lies nearly level
/// with the one across, and none are. With the creases run on at the upper end alone the part came
/// out 16.6 mm3 too small of 60000, with no message. It is refused, or right.
#[test]
fn a_crease_is_never_told_at_one_end_of_the_corner_alone() {
    let (slope, d) = (-0.504_2, -3.454);
    let lower = [0.858_935_616_681_496_9, 0.243_756_931_775_214_32];
    let upper = [-0.469_729_296_610_077_9, 0.674_951_721_163_841_4];
    let b = part(slope, lower, upper);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
    if offset_faces(&b, &order, &[f.expect("a wall")], d).is_ok() {
        let want = by_hand(slope, lower, upper, [d, 0.0]);
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
    }
}

/// The second wall, 66 degrees round from the first, moved out 2.901 on a low part whose upper face
/// climbs at 72 degrees beside it: the wall and that face turn by 29 degrees only, less than either
/// crease, so the sum of the turns names the wrong pair. The part was right before the creases
/// were told, and stays so.
#[test]
fn a_steep_wall_beside_a_steep_face_is_no_crease() {
    let (slope, lower, upper) = (-2.302, [0.15, 0.15], [-0.182, 3.057]);
    let b = part_to(8.799, slope, lower, upper);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [30.0, 10.0 * slope, 20.0], 1e-3).unwrap();
    offset_faces(&b, &order, &[f.expect("a wall")], 2.901).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let want = by_hand_to(8.799, slope, lower, upper, [0.0, 2.901]);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
}

/// The first wall moved out 9 at an inside corner where the upper face falls 2.9 before the crease:
/// carried on to the walls' new corner at x = 38 that half lies at z = -12.2, below the lower face,
/// and the other half at z = 41.8. The corner's edge ends at 41.8, the cut it reaches last from
/// below, though the other is further from its middle.
#[test]
fn a_crease_stays_where_a_steep_face_would_pass_the_corner_s_other_end() {
    let (lower, upper) = ([0.0, 0.0], [-2.9, 0.1]);
    let b = part(-0.5, lower, upper);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
    offset_faces(&b, &order, &[f.expect("a wall")], 9.0).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let want = by_hand(-0.5, lower, upper, [9.0, 0.0]);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
}

/// The first wall drafted 3 degrees each way about z = 0 at an inside corner where both end faces
/// change slope.
///
/// With `t` the angle's tangent the wall is y = t z, so at (x, z) the front is the lower of `t z`
/// and the other wall's `w = -(x - 20) / 2`; they cross at `z = w / t`. Over the height at x the
/// front adds up in closed form, a square in x between the crease and where that crossing passes
/// an end face, so Simpson's rule on each piece is exact.
#[test]
fn a_crease_at_a_corner_stays_when_a_wall_beside_it_is_drafted() {
    let (slope, lower, upper) = (-0.5, [0.4, -0.2], [-0.2, 0.7]);
    let up = [0.0, 0.0, 1.0];
    for angle in [3.0_f64.to_radians(), -3.0_f64.to_radians()] {
        let b = part(slope, lower, upper);
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
        draft(&b, &order, &[f.expect("a wall")], [0.0; 3], up, up, angle).unwrap();
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);

        let t = angle.tan();
        let section = |x: f64| {
            let (low, high) = (height(0.0, lower, x), height(40.0, upper, x));
            let w = slope * (x - S);
            let c = (w / t).clamp(low, high);
            let front = if t > 0.0 {
                t * (c * c - low * low) / 2.0 + w * (high - c)
            } else {
                w * (c - low) + t * (high * high - c * c) / 2.0
            };
            BACK * (high - low) - front
        };
        let mut ends = vec![0.0, S, END];
        for (base, slopes) in [(0.0, lower), (40.0, upper)] {
            for (k, half) in slopes.into_iter().zip([0.0..S, S..END]) {
                // slope (x - 20) = t (base + k (x - 20))
                let x = S + t * base / (slope - t * k);
                if half.contains(&x) {
                    ends.push(x);
                }
            }
        }
        ends.sort_by(f64::total_cmp);
        let mut want = 0.0;
        for piece in ends.windows(2) {
            let (p, q) = (piece[0], piece[1]);
            want += (q - p) / 6.0 * (section(p) + 4.0 * section((p + q) / 2.0) + section(q));
        }
        let got = b.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-8 * want,
            "{angle}: {got}, not {want}"
        );
    }
}

/// The same corners as a pocket's: the part of [`part`] cut out of a block and open behind, each
/// wall moved both ways. The inside edges are the outside ones here and the other way about. A
/// wall of the pocket moved out by `d` makes the hollow less by what [`by_hand`] gives for `-d`.
#[test]
fn a_crease_at_a_pocket_s_corner_stays_when_a_wall_beside_it_moves() {
    let flat = [0.0, 0.0];
    let ends = [
        (flat, [-0.3, 0.4]),
        (flat, [0.0, 0.5]),
        (flat, [0.3, -0.4]),
        ([0.5, -0.25], flat),
        ([-0.5, 0.25], flat),
        ([1.0, -1.0], [0.6, 0.0]),
        ([0.4, -0.2], [-0.2, 0.7]),
    ];
    let whole = 60.0 * 70.0 * 160.0;
    let (mut wrong, mut refused, mut right, mut unread) = (Vec::new(), Vec::new(), 0, 0);
    for slope in [-0.5, 0.5] {
        for (lower, upper) in ends {
            let plan = [[-10.0, -40.0], [50.0, -40.0], [50.0, BACK], [-10.0, BACK]];
            let block = prism(&Plane::XY, &plan, -60.0, 100.0);
            let start = boolean(block, part(slope, lower, upper), BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let got = start.volume(1e-10).unwrap();
            let want = whole - by_hand(slope, lower, upper, [0.0; 2]);
            assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
            for d in [-1.5, -0.3, 0.3, 1.5] {
                for (wall, out) in [[-d, 0.0], [0.0, -d]].into_iter().enumerate() {
                    let what = format!("slope {slope}, {lower:?} {upper:?}, wall {wall} by {d}");
                    let b = start.copy().unwrap();
                    let order = b.to_record().unwrap().1;
                    let at = [[10.0, 0.0, 20.0], [30.0, 10.0 * slope, 20.0]];
                    let f = b.face_at(&order, at.into_iter().nth(wall).unwrap(), 1e-3);
                    if let Err(e) = offset_faces(&b, &order, &[f.unwrap().expect("a wall")], d) {
                        if steep(lower) || steep(upper) {
                            unread += 1;
                        } else {
                            refused.push(format!("REFUSED {what}: {e}"));
                        }
                        continue;
                    }
                    let valid = b.check(CheckLevel::All).unwrap().is_valid();
                    let got = b.volume(1e-10).unwrap();
                    let want = whole - by_hand(slope, lower, upper, out);
                    if !valid || (got - want).abs() > 1e-8 * want {
                        wrong.push(format!("WRONG {what}: {got}, not {want}, valid {valid}"));
                    } else {
                        right += 1;
                    }
                }
            }
        }
    }
    let sums = format!(
        "POCKET right {right} wrong {} refused {}",
        wrong.len(),
        refused.len()
    );
    let list = [wrong.join("\n"), refused.join("\n")].join("\n");
    assert!(wrong.is_empty() && refused.is_empty(), "{sums}\n{list}");
    assert!(unread <= 4, "{unread} moves under a steep roof refused");
}

/// Two blocks, one on the other and each over half of it: at the middle a step up lies level with
/// a step down, their edges inside and outside by turns. The lower block's step (z = 0 over
/// x < 0, y > 0) drafted along x and along y about lines on and beside it, then drafted once more,
/// and moved up and down. Its height `h` over z = 0 is linear, so the volume changes by the
/// 100 mm2 of the step times `h` at its middle. Refused on every stepped block since
/// tangency-labs/solidcraft#39690.
#[test]
fn a_step_level_with_a_step_across_the_corner_moves() {
    let block = |x: [f64; 2], y: [f64; 2], z: [f64; 2]| {
        let plan = [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
        prism(&Plane::XY, &plan, z[0], z[1])
    };
    let steps = || {
        let low = block([-10.0, 0.0], [-10.0, 10.0], [-10.0, 0.0]);
        let high = block([-10.0, 10.0], [-10.0, 0.0], [0.0, 10.0]);
        boolean(low, high, BooleanOp::Union).unwrap().unwrap()
    };
    let (mut wrong, mut refused, mut right) = (Vec::new(), Vec::new(), 0);
    let mut judge = |what: String, b: &Body, done: Result<(), String>, want: f64| {
        if let Err(e) = done {
            refused.push(format!("REFUSED {what}: {e}"));
            return;
        }
        let valid = b.check(CheckLevel::All).unwrap().is_valid();
        let got = b.volume(1e-10).unwrap();
        if !valid || (got - want).abs() > 1e-8 * want {
            wrong.push(format!("WRONG {what}: {got}, not {want}, valid {valid}"));
        } else {
            right += 1;
        }
    };
    for d in [-3.0, -0.4, 0.4, 3.0] {
        let b = steps();
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [-5.0, 5.0, 0.0], 1e-3).unwrap();
        let done = offset_faces(&b, &order, &[f.expect("the step")], d);
        judge(
            format!("moved {d}"),
            &b,
            done.map(drop).map_err(|e| e.to_string()),
            4000.0 + 100.0 * d,
        );
    }
    for (pull, middle) in [([1.0, 0.0, 0.0], -5.0), ([0.0, 1.0, 0.0], 5.0)] {
        for hinge in [-8.0, -5.0, -2.0, 0.0, 3.0, 5.0, 8.0] {
            for degrees in [-5.0_f64, -2.0, -0.4, 0.4, 2.0, 5.0] {
                for again in [0.0, 1.0, -1.0] {
                    let b = steps();
                    let origin = pull.map(|p| p * hinge);
                    let turn = |angle: f64, z: f64| {
                        let order = b.to_record().map_err(|e| e.to_string())?.1;
                        let f = b
                            .face_at(&order, [-5.0, 5.0, z], 1e-3)
                            .map_err(|e| e.to_string())?
                            .ok_or("no step")?;
                        draft(&b, &order, &[f], origin, pull, pull, angle.to_radians())
                            .map_err(|e| e.to_string())
                    };
                    let height = |angle: f64| -(middle - hinge) * angle.to_radians().tan();
                    let mut done = turn(degrees, 0.0);
                    if done.is_ok() && again != 0.0 {
                        done = turn(again, height(degrees));
                    }
                    let what = format!("pull {pull:?}, hinge {hinge}, {degrees} then {again}");
                    judge(what, &b, done, 4000.0 + 100.0 * height(degrees + again));
                }
            }
        }
    }
    let sums = format!(
        "STEPS right {right} wrong {} refused {}",
        wrong.len(),
        refused.len()
    );
    // 24 of the second drafts are refused: they turn the step back past level by less than the
    // first turned it, and an edge of the step closes to nothing on the way
    let list = [wrong.join("\n"), refused.join("\n")].join("\n");
    assert!(wrong.is_empty() && right >= 232, "{sums}\n{list}");
}

/// Each wall in turn moved out or in and back by as much, where both ends of the corner have a
/// crease and where one has: the part is as it was, with as many faces.
///
/// After the first move a short edge stands at each creased end, and the move back closes it to
/// a point. The wall closes one at each end, which was refused as an edge that vanishes
/// (tangency-labs/solidcraft#39955).
#[test]
fn a_wall_moved_beside_creases_goes_back() {
    let flat = [0.0, 0.0];
    let ends = [
        ([0.4, -0.2], [-0.2, 0.7]),
        ([-0.3, 0.1], [0.25, 0.45]),
        ([0.0, 0.5], [-0.4, 0.0]),
        (flat, [0.3, -0.4]),
        ([-0.5, 0.25], flat),
    ];
    let mut wrong = Vec::new();
    for slope in [-0.5_f64, 0.5] {
        let length = (1.0 + slope * slope).sqrt();
        let out = [[0.0, -1.0], [slope / length, -1.0 / length]];
        for (lower, upper) in ends {
            let start = part(slope, lower, upper);
            let faces = start.to_record().unwrap().0.faces.len();
            for d in [-1.5, -0.3, 0.3, 3.0] {
                for (wall, [x, y]) in out.into_iter().enumerate() {
                    let what = format!("slope {slope}, {lower:?} {upper:?}, wall {wall} by {d}");
                    let b = start.copy().unwrap();
                    let at = [[5.0, 0.0, 20.0], [35.0, 15.0 * slope, 20.0]];
                    let [px, py, pz] = at.into_iter().nth(wall).unwrap();
                    let moved = [px + d * x, py + d * y, pz];
                    let mut done = Ok(());
                    for (at, by) in [([px, py, pz], d), (moved, -d)] {
                        let order = b.to_record().unwrap().1;
                        let f = b.face_at(&order, at, 1e-3).unwrap().expect("a wall");
                        done = done.and_then(|()| offset_faces(&b, &order, &[f], by));
                    }
                    if let Err(e) = done {
                        wrong.push(format!("{what}: {e}"));
                        continue;
                    }
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{what}: {}", report.text);
                    let got = b.volume(1e-10).unwrap();
                    let want = by_hand(slope, lower, upper, [0.0; 2]);
                    let left = b.to_record().unwrap().0.faces.len();
                    if (got - want).abs() > 1e-8 * want || left != faces {
                        wrong.push(format!(
                            "{what}: {got} and {left} faces, not {want} and {faces}"
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A part cut 18.4 high out of a block of 1000: its wall is a small piece of the plane it lies
/// on, of which the search for room behind the wall found one point, beside an edge, and moving
/// the wall back in after it had moved out 0.827 was refused for want of room
/// (tangency-labs/solidcraft#39955).
///
/// The lower face falls by half of the way past the crease, so the volume is the plan's area
/// times the height, and half the first moment of the plan's piece past the crease.
#[test]
fn a_wall_that_is_a_small_piece_of_its_plane_goes_back() {
    let top = 18.448_392_965_707_612;
    let along = [0.961_799_568_742_818_8, -0.273_754_615_606_984_4];
    let plan = [
        [-17.432_492_503_388_04, 0.0],
        [0.0, 0.0],
        [33.132_722_541_690_17, -20.523_647_087_161_37],
        [33.646_674_145_920_56, 44.113_496_572_961_33],
        [-17.067_069_384_602_384, 44.113_496_572_961_33],
    ];
    let block = prism(&Plane::XY, &plan, -500.0, 500.0);
    let upright = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(along[0], along[1], 0.0),
        y: Vec3::new(0.0, 0.0, 1.0),
    };
    let side = [
        [-250.0, 0.0],
        [0.0, 0.0],
        [250.0, -125.0],
        [250.0, top],
        [-250.0, top],
    ];
    let b = boolean(
        block,
        prism(&upright, &side, -350.0, 350.0),
        BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();

    // a polygon's area, and its first moment over the way past the crease
    let past = |p: [f64; 2]| p[0] * along[0] + p[1] * along[1];
    let sums = |points: &[[f64; 2]]| {
        let next = points.iter().cycle().skip(1);
        points
            .iter()
            .zip(next)
            .fold([0.0; 2], |[area, moment], (&p, &q)| {
                let twice = p[0] * q[1] - q[0] * p[1];
                [
                    area + twice / 2.0,
                    moment + twice * (past(p) + past(q)) / 6.0,
                ]
            })
    };
    let mut beyond = Vec::new();
    for (&p, &q) in plan.iter().zip(plan.iter().cycle().skip(1)) {
        let (a, b) = (past(p), past(q));
        if a >= 0.0 {
            beyond.push(p);
        }
        if a * b < 0.0 {
            let t = a / (a - b);
            beyond.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
        }
    }
    let want = sums(&plan)[0] * top + sums(&beyond)[1] / 2.0;
    for (y, d) in [(0.0, 0.827), (-0.827, -0.827)] {
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [-8.7, y, 9.2], 1e-3).unwrap();
        offset_faces(&b, &order, &[f.expect("the wall")], d).unwrap();
    }
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let got = b.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
}
