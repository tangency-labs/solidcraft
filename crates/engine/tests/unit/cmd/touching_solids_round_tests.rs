//! Rounds and moved sides on bodies whose shells touch (tangency-labs/solidcraft#43775): each solid
//! counts as material, and a real hollow stays a hollow.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

use crate::Session;

type Block = ([f64; 3], [f64; 3]);

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn block(s: &mut Session, name: &str, (corner, [length, width, height]): Block) {
    let p = json!({"corner": corner, "length": length, "width": width, "height": height, "operation": "new", "body_name": name});
    run(s, "solid.box", p);
}

/// The bodies `names` taken apart into `faces` sheets, all of them stitched to the one body "Sewn".
fn sew(s: &mut Session, names: &[&str], faces: usize) {
    for name in names {
        run(s, "surface.unstitch", json!({"body": name}));
    }
    let sheets: Vec<String> = (1..=faces).map(|k| format!("Body{k}")).collect();
    run(s, "surface.stitch", json!({"bodies": sheets, "body_name": "Sewn"}));
}

/// The volume of the one body is `want`, a value worked out by hand.
fn assert_volume(s: &mut Session, want: f64, what: &str) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{what}");
    let got = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-6 * want, "{what}: {got}, by hand {want}");
}

/// What a round of radius `r` takes off a straight square edge of this length.
fn taken(r: f64, length: f64) -> f64 {
    (1.0 - std::f64::consts::FRAC_PI_4) * r * r * length
}

fn volume([a, b, c]: [f64; 3]) -> f64 {
    a * b * c
}

fn round(s: &mut Session, edge: [f64; 3], r: f64) {
    run(s, "solid.fillet", json!({"body": "Sewn", "edges": [edge], "radius": r}));
}

/// Two boxes, the upper one standing on the lower one flush with its front. The lower box's front
/// top edge is rounded all along. The upper box was counted as a hollow: too small by twice it.
#[test]
fn a_round_beside_a_standing_box_keeps_both_boxes_solid() {
    let parts: [(Block, Block, f64, f64); 3] = [
        (([0.0; 3], [100.0, 57.1, 38.0]), ([25.8, 0.0, 38.0], [48.5, 22.1, 34.9]), 12.9, 1.14),
        (([0.0; 3], [100.0, 56.5, 21.0]), ([10.2, 0.0, 21.0], [79.6, 44.8, 20.7]), 5.1, 0.63),
        (([0.0; 3], [40.0, 29.0, 17.8]), ([0.0, 0.0, 17.8], [22.7, 10.8, 6.4]), 36.0, 0.53),
    ];
    for (lower, upper, x, r) in parts {
        let mut s = crate::session();
        block(&mut s, "P", lower);
        block(&mut s, "Q", upper);
        sew(&mut s, &["P", "Q"], 12);
        let sewn = volume(lower.1) + volume(upper.1);
        assert_volume(&mut s, sewn, "sewn");
        let [length, _, height] = lower.1;
        round(&mut s, [x, 0.0, height], r);
        assert_volume(&mut s, sewn - taken(r, length), &format!("rounded beside {upper:?}"));
    }
}

/// The same with the stack turned over and its upper box's own front edge rounded: here a whole
/// shell, not a piece of one, was put on the wrong side of the shell it touches.
#[test]
fn a_round_on_the_standing_box_keeps_both_boxes_solid() {
    let mut s = crate::session();
    let (lower, upper) = ([40.0, 25.8, 17.8], [26.9, 11.2, 4.1]);
    block(&mut s, "P", ([0.0, 0.0, -17.8], lower));
    block(&mut s, "Q", ([0.0, 0.0, -21.9], upper));
    sew(&mut s, &["P", "Q"], 12);
    let sewn = volume(lower) + volume(upper);
    assert_volume(&mut s, sewn, "sewn");
    round(&mut s, [13.45, 0.0, -21.9], 0.53);
    assert_volume(&mut s, sewn - taken(0.53, 26.9), "rounded");
}

/// A box with a hollow, alone, with a loose solid in the hollow (free, on its floor, in a corner of
/// its floor) and with a solid standing on it: the hollow stays empty and the solids stay solid.
#[test]
fn a_hollow_stays_a_hollow_and_a_solid_in_it_a_solid() {
    let (outer, hollow, small) = ([40.0, 30.0, 20.0], [12.0, 9.0, 7.0], [5.0, 4.0, 3.0]);
    let with: [(&str, Option<Block>); 5] = [
        ("nothing", None),
        ("free in the hollow", Some(([12.0, 10.0, 7.0], small))),
        ("on the hollow's floor", Some(([12.0, 10.0, 5.0], small))),
        ("in a corner of the hollow", Some(([10.0, 8.0, 5.0], small))),
        ("on top", Some(([0.0, 0.0, 20.0], [20.0, 15.0, 8.0]))),
    ];
    for (what, solid) in with {
        let mut s = crate::session();
        block(&mut s, "P", ([0.0; 3], outer));
        let cut = json!({"corner": [10, 8, 5], "length": 12, "width": 9, "height": 7, "operation": "cut", "targets": ["P"]});
        run(&mut s, "solid.box", cut);
        let mut want = volume(outer) - volume(hollow);
        if let Some(solid) = solid {
            block(&mut s, "Q", solid);
            want += volume(solid.1);
            sew(&mut s, &["P", "Q"], 18);
        } else {
            sew(&mut s, &["P"], 12);
        }
        assert_volume(&mut s, want, what);
        round(&mut s, [40.0, 0.0, 10.0], 2.0);
        assert_volume(&mut s, want - taken(2.0, 20.0), what);
    }
}

/// The STEP text of a box from the origin with a hollow from `near` to `hollow`, the first `walls`
/// of its near sides brought to the box's own. No command makes one, so the hollow is cut clear of
/// the walls and those coordinates of its near sides are then written as 0.
fn flush_hollow(outer: [f64; 3], near: [f64; 3], hollow: [f64; 3], walls: usize, path: &str) {
    let mut s = crate::session();
    block(&mut s, "P", ([0.0; 3], outer));
    let [length, width, height] = std::array::from_fn(|k| hollow[k] - near[k]);
    let cut = json!({"corner": near, "length": length, "width": width, "height": height, "operation": "cut", "targets": ["P"]});
    run(&mut s, "solid.box", cut);
    run(&mut s, "file.export_step", json!({"path": path}));
    let text = std::fs::read_to_string(path).unwrap();
    let (mut moved, mut written) = ([0; 3], String::new());
    for piece in text.split_inclusive(['(', ',', ')']) {
        let number = piece.trim_end_matches(['(', ',', ')']);
        let at = number.trim().parse::<f64>().ok().and_then(|x| near[..walls].iter().position(|n| (x - n).abs() < 1e-9));
        if let Some(k) = at {
            moved[k] += 1;
            written.push_str("0.");
            written.push_str(&piece[number.len()..]);
        } else {
            written.push_str(piece);
        }
    }
    assert!(moved[..walls].iter().all(|&n| n >= 4), "each near side is written at each of its corners: {moved:?}");
    std::fs::write(path, written).unwrap();
}

/// A box with a hollow flush with one, two or three of its walls: a side moved, of the box or of the
/// hollow, leaves the hollow empty. It was filled and counted once more, the volume too large by
/// twice it, or the move was refused.
#[test]
fn a_moved_side_keeps_a_hollow_flush_with_its_walls_empty() {
    type Move = ([f64; 3], f64, f64);
    let dir = std::env::temp_dir().join(format!("solidcraft-flush-hollow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.step");
    let path = path.to_str().unwrap();
    let check = |outer: [f64; 3], near: [f64; 3], hollow: [f64; 3], walls: usize, moves: &[Move]| {
        flush_hollow(outer, near, hollow, walls, path);
        let from: [f64; 3] = std::array::from_fn(|k| if k < walls { 0.0 } else { near[k] });
        let empty = volume(outer) - volume(std::array::from_fn(|k| hollow[k] - from[k]));
        for &(face, distance, area) in moves {
            let mut s = crate::session();
            run(&mut s, "file.insert_step", json!({"path": path}));
            assert_volume(&mut s, empty, "opened");
            let body = s.model.state().bodies[0].name.clone();
            run(&mut s, "solid.offset_face", json!({"body": body, "faces": [face], "distance": distance}));
            let what = format!("{walls} walls of {outer:?}, the side at {face:?} moved by {distance}");
            assert_volume(&mut s, empty + distance * area, &what);
        }
    };
    // one wall: the hollow's side moved into it, the box's top moved in
    let (outer, near, hollow) = ([400.0, 355.389, 164.529], [14.855, 20.494, 24.557], [246.852, 255.635, 110.526]);
    let side = 246.852 * (110.526 - 24.557);
    check(outer, near, hollow, 1, &[([123.0, 255.635, 67.0], 3.29, side), ([320.0, 284.0, 164.529], -3.29, 400.0 * 355.389)]);
    // two walls: the box's top moved out, its back moved in
    let (outer, near, hollow) = ([100.0, 50.453, 64.988], [3.714, 5.123, 6.139], [61.713, 36.291, 43.657]);
    check(outer, near, hollow, 2, &[([80.0, 40.0, 64.988], 1.009, 100.0 * 50.453), ([80.0, 50.453, 52.0], -1.009, 100.0 * 64.988)]);
    // three walls: the box's top moved out, its right side moved in, the hollow's top moved down
    for (outer, hollow) in [([100.0, 96.872, 59.327], [61.713, 69.681, 39.854]), ([100.0, 90.389, 44.812], [61.713, 65.017, 30.103])] {
        let ([a, b, c], [u, v, w]) = (outer, hollow);
        let moves = [([0.8 * a, 0.8 * b, c], 0.9, a * b), ([a, 0.2 * b, 0.2 * c], -0.9, b * c), ([0.7 * u, 0.7 * v, w], 0.9, u * v)];
        check(outer, [3.171_717, 5.123_123, 6.139_139], hollow, 3, &moves);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Two boxes flush on three sides that overlap by 3.0987 mm, their faces stitched in one go: the
/// refusal says where and what to do, in the words of the app, and what it says works.
#[test]
fn solids_that_overlap_are_told_to_be_joined_with_combine() {
    let (lower, upper, overlap) = ([40.0, 24.0, 12.0], [28.0, 24.0, 12.0], 3.0987);
    let mut s = crate::session();
    block(&mut s, "P", ([0.0; 3], lower));
    block(&mut s, "Q", ([0.0, 0.0, lower[2] - overlap], upper));
    for name in ["P", "Q"] {
        run(&mut s, "surface.unstitch", json!({"body": name}));
    }
    let sheets = |from: usize| (from..from + 6).map(|k| format!("Body{k}")).collect::<Vec<_>>();
    let all = [sheets(1), sheets(7)].concat();
    let said = s.execute("surface.stitch", &json!({"bodies": all, "body_name": "Sewn"})).unwrap_err().to_string();
    assert!(said.contains("two solids would take the same space at ("), "{said}");
    assert!(said.ends_with("Stitch the faces of each solid on their own, then join them with Combine (Join)"), "{said}");
    assert!(!said.contains("solidcore") && !said.contains("SMLib"), "{said}");
    run(&mut s, "surface.stitch", json!({"bodies": sheets(1), "body_name": "Lower"}));
    run(&mut s, "surface.stitch", json!({"bodies": sheets(7), "body_name": "Upper"}));
    run(&mut s, "solid.combine", json!({"target": "Lower", "tools": ["Upper"], "operation": "join"}));
    assert_volume(&mut s, volume(lower) + volume(upper) - volume([28.0, 24.0, overlap]), "joined");
}
