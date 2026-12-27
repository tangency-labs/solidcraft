//! One wall of a corner moved or drafted where an end face of the part changes slope at that corner: the
//! crease stays where it was at both ends (tangency-labs/solidcraft#39608). Every volume is by
//! hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use solidcore_ops::body::make_cylinder;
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

/// The volume of [`part`] with its first wall drafted by `angle` about z = 0.
///
/// With `t` the angle's tangent the wall is y = t z, so at (x, z) the front is the lower of `t z`
/// and the other wall's `w = slope (x - 20)`; they cross at `z = w / t`. Over the height at x the
/// front adds up in closed form, a square in x between the crease and where that crossing passes
/// an end face, so Simpson's rule on each piece is exact.
fn by_hand_drafted(slope: f64, lower: [f64; 2], upper: [f64; 2], angle: f64) -> f64 {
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
    let piece =
        |p: f64, q: f64| (q - p) / 6.0 * (section(p) + 4.0 * section((p + q) / 2.0) + section(q));
    ends.windows(2).map(|e| piece(e[0], e[1])).sum()
}

/// The first wall of [`part`] drafted by `angle` about z = 0: the volume, or what is wrong.
fn drafted(slope: f64, lower: [f64; 2], upper: [f64; 2], angle: f64) -> Result<f64, String> {
    let up = [0.0, 0.0, 1.0];
    let b = part(slope, lower, upper);
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, [10.0, 0.0, 20.0], 1e-3).unwrap();
    let wall = [f.expect("a wall")];
    draft(&b, &order, &wall, [0.0; 3], up, up, angle).map_err(|e| e.to_string())?;
    let report = b.check(CheckLevel::All).unwrap();
    if !report.is_valid() {
        return Err(report.text);
    }
    Ok(b.volume(1e-10).unwrap())
}

/// The first wall drafted 3 degrees each way about z = 0 at an inside corner where both end faces
/// change slope.
#[test]
fn a_crease_at_a_corner_stays_when_a_wall_beside_it_is_drafted() {
    let (slope, lower, upper) = (-0.5, [0.4, -0.2], [-0.2, 0.7]);
    for angle in [3.0_f64.to_radians(), -3.0_f64.to_radians()] {
        let got = drafted(slope, lower, upper, angle).unwrap();
        let want = by_hand_drafted(slope, lower, upper, angle);
        assert!(
            (got - want).abs() < 1e-8 * want,
            "{angle}: {got}, not {want}"
        );
    }
}

/// The first wall drafted beside the folds of `a_steep_fold_beside_a_corner_stays_whichever_wall_moves`:
/// it leans, so at the fold it moves by the height there times the angle's tangent.
#[test]
fn a_steep_fold_stays_when_a_wall_beside_it_is_drafted() {
    let tan = |degrees: f64| degrees.to_radians().tan();
    let flat = [0.0, 0.0];
    let folds = [
        [-35.0, 35.0],
        [-56.0, 56.0],
        [-70.0, 70.0],
        [0.0, 68.0],
        [-68.0, 0.0],
        [20.0, 60.0],
        [-60.0, -20.0],
    ];
    let mut wrong = Vec::new();
    for turn in [15.0, 26.565] {
        for fold in folds {
            for degrees in [-3.0_f64, -0.5, 0.5, 3.0] {
                let (slope, upper, angle) = (-tan(turn), fold.map(tan), degrees.to_radians());
                let want = by_hand_drafted(slope, flat, upper, angle);
                match drafted(slope, flat, upper, angle) {
                    Ok(got) if (got - want).abs() < 1e-8 * want => {}
                    other => wrong.push(format!(
                        "turn {turn}, fold {fold:?}, {degrees} degrees: {other:?}, not {want}"
                    )),
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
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

/// Moves the wall `wall` of `start` (0: y = 0, 1: the leaning one) by `d` and gives the volume, or
/// what is wrong.
fn moved(start: &Body, slope: f64, z: f64, wall: usize, d: f64) -> Result<f64, String> {
    let b = start.copy().unwrap();
    let order = b.to_record().unwrap().1;
    let at = if wall == 0 {
        [10.0, 0.0, z]
    } else {
        [30.0, 10.0 * slope, z]
    };
    let f = b.face_at(&order, at, 1e-3).unwrap().expect("a wall");
    offset_faces(&b, &order, &[f], d).map_err(|e| e.to_string())?;
    let report = b.check(CheckLevel::All).unwrap();
    if !report.is_valid() {
        return Err(report.text);
    }
    Ok(b.volume(1e-10).unwrap())
}

/// The part of tangency-labs/solidcraft#41176: 40 + 1.5 |x - 20| high, its first wall moved out 3.
/// The walls then meet at x = 26. The part is 33 deep up to there and 30 + (x - 20) / 2 beyond:
/// `33 (20 * 55 + 6 * 44.5) + 30576 = 36300 + 8811 + 30576 = 75687`. Its two halves are cut at
/// equal distances from the old corner, 9 above and 9 below, and the lower cut left 54 mm3 out.
#[test]
fn a_steep_fold_stays_when_a_wall_beside_it_moves_out() {
    let (flat, upper) = ([0.0, 0.0], [-1.5, 1.5]);
    let got = moved(&part(-0.5, flat, upper), -0.5, 20.0, 0, 3.0).unwrap();
    assert!((got - 75_687.0).abs() < 1e-4, "{got}");
    let want = by_hand(-0.5, flat, upper, [3.0, 0.0]);
    assert!((want - 75_687.0).abs() < 1e-9, "{want}");
}

/// Folds from 35 to 70 degrees each way beside walls that turn by 15 to 45 degrees, on one side of
/// the corner, on both or falling through it, on a solid and as a pocket's, each wall moved both
/// ways. Two folds are left out at 45 degrees: the corner is one of two steps that lean each its own
/// way too (`a_leaning_step_is_no_fold`).
#[test]
fn a_steep_fold_beside_a_corner_stays_whichever_wall_moves() {
    let tan = |degrees: f64| degrees.to_radians().tan();
    let (top, flat) = (40.0, [0.0, 0.0]);
    let folds = [
        [-35.0, 35.0],
        [-56.0, 56.0],
        [-70.0, 70.0],
        [0.0, 68.0],
        [-68.0, 0.0],
        [20.0, 60.0],
        [-60.0, -20.0],
    ];
    let whole = 60.0 * 130.0 * 500.0;
    let mut wrong = Vec::new();
    for turn in [15.0, 26.565, 45.0] {
        let slope = -tan(turn);
        for fold in folds {
            if turn == 45.0 && fold[0] <= -60.0 && fold[1] <= 0.0 {
                continue;
            }
            let upper = fold.map(tan);
            let solid = part_to(top, slope, flat, upper);
            let plan = [[-10.0, -100.0], [50.0, -100.0], [50.0, BACK], [-10.0, BACK]];
            let block = prism(&Plane::XY, &plan, -200.0, 300.0);
            let pocket = boolean(block, solid.copy().unwrap(), BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            for d in [-2.0, -0.3, 0.3, 2.0] {
                for (wall, side) in [[1.0, 0.0], [0.0, 1.0]].into_iter().enumerate() {
                    let what = format!("turn {turn}, fold {fold:?}, wall {wall} by {d}");
                    let want = by_hand_to(top, slope, flat, upper, side.map(|s| s * d));
                    match moved(&solid, slope, 20.0, wall, d) {
                        Ok(got) if (got - want).abs() < 1e-8 * want => {}
                        other => wrong.push(format!("{what}: {other:?}, not {want}")),
                    }
                    let want = whole - by_hand_to(top, slope, flat, upper, side.map(|s| -s * d));
                    match moved(&pocket, slope, 20.0, wall, d) {
                        Ok(got) if (got - want).abs() < 1e-8 * want => {}
                        other => wrong.push(format!("pocket, {what}: {other:?}, not {want}")),
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

/// The plane through the origin that falls by the slopes `p` along x and `q` along y, and how much
/// larger than its shadow on z = 0 a piece of it is.
fn leaning([p, q]: [f64; 2]) -> (Plane, f64) {
    let long = (1.0 + p * p).sqrt();
    let area = (1.0 + p * p + q * q).sqrt();
    // x along the plane, y = normal x x
    let plane = Plane {
        origin: Vec3::new(0.0, 0.0, 0.0),
        x: Vec3::new(1.0 / long, 0.0, -p / long),
        y: Vec3::new(-p * q / long / area, long / area, -q / long / area),
    };
    (plane, area)
}

/// The prism over the rectangle `x` by `y`, from `z[0]` to `z[1]`.
fn block(x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> Body {
    let plan = [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]];
    prism(&Plane::XY, &plan, z[0], z[1])
}

/// Two steps of one block, up and down, that meet in a corner: x < 0 below a tread that rises
/// towards the block's middle by `lean` degrees along x and y, and y < 0 above an underside that
/// leans by `under` the same way. The corner has two inside and two outside edges by turns too, and
/// a fold as steep looks much like it. Each is a prism's end, its walls upright, so moving it by `d`
/// adds its area times `d`.
#[test]
fn a_leaning_step_is_no_fold() {
    let (mut wrong, mut refused) = (Vec::new(), 0);
    for (lean, under) in [
        ([0.0, 0.0], [0.0, 0.0]),
        ([20.0, 0.0], [0.0, 0.0]),
        ([0.0, 35.0], [0.0, 0.0]),
        ([35.0, 15.0], [0.0, 0.0]),
        ([45.0, 0.0], [0.0, 0.0]),
        ([60.0, 0.0], [0.0, 0.0]),
        ([0.0, 60.0], [0.0, 0.0]),
        ([60.0, 30.0], [0.0, 0.0]),
        ([30.0, 60.0], [0.0, 0.0]),
        // both lean, each its own way: 15 against 27, and up to 50
        ([33.0, 39.0], [20.0, 0.0]),
        ([38.0, 27.0], [28.0, 0.0]),
        ([41.0, 42.0], [0.0, 20.0]),
        ([0.0, -49.0], [-6.0, 0.0]),
        ([47.0, 14.0], [27.0, 0.0]),
    ] {
        let tan = |lean: [f64; 2]| lean.map(|a: f64| a.to_radians().tan());
        let ([p, q], [a, c]) = (tan(lean), tan(under));
        let sheet = [
            [-200.0, -200.0],
            [200.0, -200.0],
            [200.0, 200.0],
            [-200.0, 200.0],
        ];
        let (tread, tread_area) = leaning([p, q]);
        let (bottom, bottom_area) = leaning([a, c]);
        let cut = |b: Body, by: Body| boolean(b, by, BooleanOp::Intersect).unwrap().unwrap();
        let low = cut(
            block([-10.0, 0.0], [0.0, 10.0], [-60.0, 60.0]),
            prism(&tread, &sheet, -300.0, 0.0),
        );
        let high = cut(
            block([0.0, 10.0], [-10.0, 0.0], [-30.0, 60.0]),
            prism(&bottom, &sheet, 0.0, 300.0),
        );
        let both = block([-10.0, 0.0], [-10.0, 0.0], [-60.0, 60.0]);
        let join = |b: Body, by: Body| boolean(b, by, BooleanOp::Union).unwrap().unwrap();
        let steps = join(join(both, low), high);
        // the tread's prism is 60 + 5 p - 5 q high in the middle, the underside's 60 + 5 a - 5 c
        let was = 12_000.0 + 100.0 * (120.0 + 5.0 * (p - q + a - c));
        let got = steps.volume(1e-10).unwrap();
        assert!(
            (got - was).abs() < 1e-8 * was,
            "{lean:?} {under:?}: {got}, not {was}"
        );
        let faces = [
            ([-5.0, 5.0, 5.0 * (p - q)], tread_area),
            ([5.0, -5.0, 5.0 * (c - a)], bottom_area),
        ];
        for (at, area) in faces {
            for d in [-1.0, -0.2, 0.2, 1.0] {
                let b = steps.copy().unwrap();
                let order = b.to_record().unwrap().1;
                let f = b.face_at(&order, at, 1e-3).unwrap().expect("a step");
                let done = offset_faces(&b, &order, &[f], d);
                let want = was + 100.0 * area * d;
                let got = b.volume(1e-10).unwrap();
                // where both lean, the upper one moved up may be refused, but never comes out wrong
                if done.is_err() && under != [0.0, 0.0] && d > 0.0 {
                    refused += 1;
                } else if done.is_err()
                    || !b.check(CheckLevel::All).unwrap().is_valid()
                    || (got - want).abs() > 1e-8 * want
                {
                    wrong.push(format!(
                        "{lean:?} {under:?} at {at:?} by {d}: {got}, not {want}, {done:?}"
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(refused <= 2, "{refused} moves of two leaning steps refused");
}

/// The same steps with a tread that is part of a cylinder along x, hollow or domed: at the corner it
/// has the slope of `lean` degrees, and its radius is 40 or 66. The other step leans along x. The tread,
/// the underside and the lower block's wall are moved in turn. Read as flat faces only, the corner
/// was a fold's.
///
/// With `u = y - y0` from the axis the arc is `z0 +- sqrt(r^2 - u^2)`, and the area under the root is
/// `(u sqrt(r^2 - u^2) + r^2 asin(u / r)) / 2`; moving the tread changes `r` alone.
#[test]
fn a_step_with_a_curved_top_moves() {
    let (mut wrong, mut right) = (Vec::new(), 0);
    for domed in [true, false] {
        for radius in [40.0_f64, 66.0] {
            for lean in [-35.0_f64, -22.0, -10.0, 10.0, 22.0, 35.0] {
                // (a hollow tread that climbs from the corner is refused or cut wrong, as it was
                // before the creases were told)
                if !domed && lean > 0.0 {
                    continue;
                }
                let side = if domed { 1.0 } else { -1.0 };
                // z = z0 + side sqrt(r^2 - (y - y0)^2) passes the corner y = z = 0 at the slope
                let (sin, cos) = lean.to_radians().sin_cos();
                let (y0, z0) = (side * radius * sin, -side * radius * cos);
                let under = |r: f64| {
                    let root = |y: f64| {
                        let u = y - y0;
                        (u * (r * r - u * u).sqrt() + r * r * (u / r).asin()) / 2.0
                    };
                    10.0 * z0 + side * (root(10.0) - root(0.0))
                };
                let axis = Plane {
                    origin: Vec3::new(0.0, y0, z0),
                    x: Vec3::new(0.0, 1.0, 0.0),
                    y: Vec3::new(0.0, 0.0, 1.0),
                };
                let rod = make_rod(&axis, radius);
                let low = block(
                    [-10.0, 0.0],
                    [0.0, 10.0],
                    [-20.0, if domed { 20.0 } else { z0 }],
                );
                let op = if domed {
                    BooleanOp::Intersect
                } else {
                    BooleanOp::Subtract
                };
                let low = boolean(low, rod, op).unwrap().unwrap();
                let slope = UNDER.to_radians().tan();
                let (bottom, bottom_area) = leaning([slope, 0.0]);
                let sheet = [[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
                let high = boolean(
                    block([-10.0, 10.0], [-10.0, 0.0], [-20.0, 30.0]),
                    prism(&bottom, &sheet, 0.0, 100.0),
                    BooleanOp::Intersect,
                )
                .unwrap()
                .unwrap();
                let foot = block([-10.0, 0.0], [-10.0, 0.0], [-20.0, 10.0]);
                let back = boolean(high, foot, BooleanOp::Union).unwrap().unwrap();
                let steps = boolean(back, low, BooleanOp::Union).unwrap().unwrap();
                let was = 8_000.0 + 500.0 * slope + 10.0 * (200.0 + under(radius));
                let got = steps.volume(1e-10).unwrap();
                assert!(
                    (got - was).abs() < 1e-8 * was,
                    "{lean} {radius}: {got}, not {was}"
                );
                let middle = z0 + side * (radius * radius - (5.0 - y0).powi(2)).sqrt();
                for d in [-0.7, -0.1, 0.1, 0.7] {
                    let tread = 10.0 * (under(radius + side * d) - under(radius));
                    let wall = d * (200.0 - 5.0 * slope * d + 200.0 + under(radius));
                    for (at, adds) in [
                        ([-5.0, 5.0, middle], tread),
                        ([5.0, -5.0, -5.0 * slope], 100.0 * bottom_area * d),
                        ([0.0, 5.0, -15.0], wall),
                    ] {
                        let b = steps.copy().unwrap();
                        let order = b.to_record().unwrap().1;
                        let f = b.face_at(&order, at, 1e-3).unwrap().expect("a face");
                        let done = offset_faces(&b, &order, &[f], d);
                        let want = was + adds;
                        let got = b.volume(1e-10).unwrap();
                        let what = format!("domed {domed} r {radius} lean {lean} at {at:?} by {d}");
                        if done.is_err() {
                            wrong.push(format!("REFUSED {what}: {done:?}"));
                        } else if !b.check(CheckLevel::All).unwrap().is_valid()
                            || (got - want).abs() > 1e-8 * want
                        {
                            wrong.push(format!("WRONG {what}: {got}, not {want}"));
                        } else {
                            right += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "right {right}\n{}", wrong.join("\n"));
}

/// How far the underside beside the curved tread leans, in degrees.
const UNDER: f64 = 5.0;

/// The cylinder of `radius` about the normal of `plane` through its origin, 30 long each way.
fn make_rod(plane: &Plane, radius: f64) -> Body {
    let rod = make_cylinder([0.0, 0.0, -30.0], radius, 60.0).unwrap();
    let (x, y, o) = (plane.x, plane.y, plane.origin);
    let n = [
        x.y * y.z - x.z * y.y,
        x.z * y.x - x.x * y.z,
        x.x * y.y - x.y * y.x,
    ];
    rod.transform(&[
        [x.x, x.y, x.z, 0.0],
        [y.x, y.y, y.z, 0.0],
        [n[0], n[1], n[2], 0.0],
        [o.x, o.y, o.z, 1.0],
    ])
    .unwrap();
    rod
}
