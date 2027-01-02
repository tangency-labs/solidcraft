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

/// What the messages say to do first: "Sewn" is unstitched, and the faces of each of its two solids are
/// stitched on their own, to "One" those whose box `of_one` says are its, to "Other" the rest.
fn taken_apart(s: &mut Session, mut of_one: impl FnMut(Extent) -> bool) {
    run(s, "surface.unstitch", json!({"body": "Sewn"}));
    let (one, other): (Vec<_>, Vec<_>) = extents(s).into_iter().partition(|(_, extent)| of_one(*extent));
    for (faces, name) in [(one, "One"), (other, "Other")] {
        let faces: Vec<String> = faces.into_iter().map(|(name, _)| name).collect();
        run(s, "surface.stitch", json!({"bodies": faces, "body_name": name}));
    }
}

/// The lowest and the highest corner of a body's box.
type Extent = [[f64; 3]; 2];

/// Every body's name and box.
fn extents(s: &mut Session) -> Vec<(String, Extent)> {
    let measured = run(s, "inspect.measure", json!({}));
    let corner = |b: &Value, end: &str| [0, 1, 2].map(|i| b["bbox"][end][i].as_f64().unwrap());
    let bodies = measured["bodies"].as_array().unwrap().iter();
    bodies.map(|b| (b["name"].as_str().unwrap().to_string(), [corner(b, "min"), corner(b, "max")])).collect()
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
    assert!(said.contains("two solids meet at (") && said.contains("can't be told apart there"), "{said}");
    assert!(said.ends_with("Stitch the faces of each solid on their own, then join them with Combine (Join)"), "{said}");
    assert!(!said.contains("solidcore") && !said.contains("SMLib"), "{said}");
    run(&mut s, "surface.stitch", json!({"bodies": sheets(1), "body_name": "Lower"}));
    run(&mut s, "surface.stitch", json!({"bodies": sheets(7), "body_name": "Upper"}));
    run(&mut s, "solid.combine", json!({"target": "Lower", "tools": ["Upper"], "operation": "join"}));
    assert_volume(&mut s, volume(lower) + volume(upper) - volume([28.0, 24.0, overlap]), "joined");
}

/// Blocks cut in two by a slanted or a straight plane, both halves stitched to one body, and one flat
/// face of it moved or turned. The kernel's own move gives back one half alone, which was refused.
/// What the body holds is what the halves hold with the face moved before the Stitch, and, where the
/// face is a whole one, what its size says.
#[test]
fn a_face_moved_on_one_of_two_stitched_halves_keeps_the_other_half() {
    // a drilled block with one chamfered corner
    let drilled = |l: f64, w: f64, h: f64, (x, r): (f64, f64)| {
        vec![
            ("solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": h, "operation": "new", "body_name": "P"})),
            (
                "solid.cylinder",
                json!({"base": [x, w / 2.0, -1.0], "radius": r, "height": h + 2.0, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}),
            ),
            ("solid.chamfer", json!({"edges": [[l, w, h / 2.0]], "distance": h / 10.0, "body": "P"})),
        ]
    };
    let split = |origin: [f64; 3], normal: [f64; 3]| ("solid.split_body", json!({"body": "P", "plane": {"origin": origin, "normal": normal}}));
    let offset = |face: [f64; 3], by: f64| ("solid.offset_face", json!({"faces": [face], "distance": by}));
    let turn = |face: [f64; 3], angle: &str| {
        ("solid.transform_face", json!({"face": face, "translate": [0, 0, 0], "origin": face, "axis": [0, 0, 1], "angle": angle}))
    };

    let (l, w, h) = (40.0, 19.79319876155771, 11.156104068396125);
    let mut small = drilled(l, w, h, (20.266577912627866, 2.1089128256323315));
    small.push(split([24.42305805883648, 8.848627148217744, 5.947866882357961], [-0.036982045318801005, 0.46901092526288135, -0.1020893731007344]));
    let chamfered = [39.48144231467866, 19.196146040039437, 10.422752756941884];
    // the chamfer's two legs `c` shorten by `d` times the root of two: a prism between two triangles
    let (c, d) = (h / 10.0, 0.22312208136792497);
    let inner = c - d * std::f64::consts::SQRT_2;
    let cut_back = h / 2.0 * (c * c - inner * inner);

    let (a, b, t) = (100.0, 65.99633263509823, 56.75179680579075);
    let rounded = vec![
        ("solid.box", json!({"corner": [0, 0, 0], "length": a, "width": b, "height": t, "operation": "new", "body_name": "P"})),
        ("solid.fillet", json!({"edges": [[0.0, 0.0, t / 2.0]], "radius": 8.512769520868611, "body": "P"})),
        ("solid.chamfer", json!({"edges": [[a, b, t / 2.0]], "distance": t / 10.0, "body": "P"})),
        split([60.0694868693985, 27.314025844249883, 27.87829464710265], [0.5924601885607361, -0.4577285033408849, -0.2845531672299457]),
    ];
    // the round goes with the end, so the whole end counts
    let (end, out) = ([0.0, 48.35881035882146, 28.375898402895373], 1.135035936115823);

    let (l, w, h) = (400.0, 322.7078909234669, 280.92086522364286);
    let mut slotted = drilled(l, w, h, (263.71319991651956, 67.95324487648418));
    slotted.push((
        "solid.box",
        json!({"corner": [0.35 * l, 0.3 * w, 0.6 * h], "length": 0.3 * l, "width": 0.3 * w, "height": h, "operation": "cut", "targets": ["P"]}),
    ));
    slotted.push(split([161.41749135577115, 155.11610118429624, 133.98362008838737], [1.0, 0.0, 0.0]));
    let top = [267.88781195732975, 41.094905545435346, h];

    let cases = [
        ("a chamfer moved out", &small, 15, offset(chamfered, d), Some(cut_back)),
        ("a chamfer turned", &small, 15, turn(chamfered, "1 deg"), None),
        ("an end moved out", &rounded, 15, offset(end, out), Some(b * t * out)),
        ("an end turned", &rounded, 15, turn(end, "1 deg"), None),
        ("a top moved in", &slotted, 21, offset(top, -0.02 * h), None),
    ];
    let holds = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for (what, made, faces, (command, mv), by_hand) in cases {
        let halves = || {
            let mut s = crate::session();
            for (cmd, p) in made {
                run(&mut s, cmd, p.clone());
            }
            s
        };
        let on = |s: &mut Session, body: &str| {
            let mut p = mv.clone();
            p["body"] = json!(body);
            run(s, command, p);
        };
        let mut before = halves();
        let was = holds(&mut before);
        on(&mut before, "P");
        let want = holds(&mut before);
        if let Some(more) = by_hand {
            assert!((want - was - more).abs() < 1e-6 * was, "{what}: {} more, by hand {more}", want - was);
        }
        let mut s = halves();
        sew(&mut s, &["P", "P (1)"], faces);
        assert_volume(&mut s, was, what);
        on(&mut s, "Sewn");
        assert_volume(&mut s, want, what);
    }
}

/// A block with a plug through its hole and a collar round the plug, their faces stitched to one body
/// in eight orders, and the collar's round side moved. The collar came out as a hollow in four of the
/// orders, with no message: 134,144 where 172,855 is right. The volumes are those of the block and the
/// plug, which fills its hole, and of the ring.
#[test]
fn a_collar_round_a_plug_stays_a_solid_when_its_side_moves() {
    use std::f64::consts::PI;
    let (l, w, h, r, k, t) = (69.76, 56.88, 35.42, 14.95, 24.11, 53.87);
    let with_collar = |k: f64| l * w * h + PI * k * k * (t - h);
    let orders: [[usize; 14]; 8] = [
        [1, 10, 11, 12, 13, 14, 2, 3, 4, 5, 6, 7, 8, 9],
        [9, 6, 1, 8, 2, 14, 12, 4, 3, 7, 13, 10, 5, 11],
        [5, 12, 2, 8, 6, 3, 4, 13, 11, 14, 7, 10, 1, 9],
        [7, 8, 2, 6, 9, 1, 13, 10, 3, 14, 11, 4, 5, 12],
        [5, 8, 14, 4, 9, 6, 1, 7, 11, 3, 2, 10, 13, 12],
        [11, 12, 8, 6, 9, 10, 2, 3, 1, 4, 14, 7, 13, 5],
        [6, 2, 11, 12, 9, 14, 7, 4, 1, 13, 3, 10, 5, 8],
        [12, 7, 9, 3, 5, 13, 8, 4, 10, 1, 6, 2, 11, 14],
    ];
    for order in orders {
        let mut s = crate::session();
        block(&mut s, "P", ([0.0; 3], [l, w, h]));
        let mut cylinder = |radius: f64, z: f64, height: f64, how: Value| {
            let mut p = json!({"base": [l / 2.0, w / 2.0, z], "radius": radius, "height": height, "axis": [0, 0, 1]});
            p.as_object_mut().unwrap().extend(how.as_object().unwrap().clone());
            run(&mut s, "solid.cylinder", p);
        };
        cylinder(r, -1.0, h + 2.0, json!({"operation": "cut", "targets": ["P"]}));
        cylinder(r, 0.0, t, json!({"operation": "new", "body_name": "Q"}));
        cylinder(k, h, t - h, json!({"operation": "new", "body_name": "K"}));
        cylinder(r, h - 1.0, t - h + 2.0, json!({"operation": "cut", "targets": ["K"]}));
        for name in ["P", "Q", "K"] {
            run(&mut s, "surface.unstitch", json!({"body": name}));
        }
        run(&mut s, "surface.stitch", json!({"bodies": order.map(|n| format!("Body{n}")), "body_name": "Sewn"}));
        assert_volume(&mut s, with_collar(k), &format!("stitched, {order:?}"));
        // a point of the side away from its seam
        let side = [l / 2.0 + k * 0.6, w / 2.0 + k * 0.8, (h + t) / 2.0];
        run(&mut s, "solid.offset_face", json!({"faces": [side], "distance": -0.5, "body": "Sewn"}));
        assert_volume(&mut s, with_collar(k - 0.5), &format!("moved in, {order:?}"));
        // and out again, past where it was
        let side = [l / 2.0 + (k - 0.5) * 0.6, w / 2.0 + (k - 0.5) * 0.8, (h + t) / 2.0];
        run(&mut s, "solid.offset_face", json!({"faces": [side], "distance": 1.0, "body": "Sewn"}));
        assert_volume(&mut s, with_collar(k + 0.5), &format!("moved out, {order:?}"));
    }
}

/// A block cut in two by a slanted plane, both halves stitched to one body, and an edge along the
/// cut's rim blended: each half has its own edge there, and both are blended, as they are where each
/// half is blended before the Stitch. The pick was refused as a point where two edges meet.
#[test]
fn an_edge_two_stitched_halves_share_is_blended_on_both() {
    let halves = || {
        let mut s = crate::session();
        block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
        run(&mut s, "solid.split_body", json!({"body": "P", "plane": {"origin": [20, 15, 10], "normal": [1.0, 0.2, 0.5]}}));
        s
    };
    let holds = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    // on the top face (z = 20) the cut runs through x = 15 at y = 15: the middle of its rim there
    let rim = [15.0, 15.0, 20.0];
    let blends = [
        ("solid.fillet", json!({"edges": [rim], "radius": 1.5})),
        ("solid.fillet", json!({"edges": [rim], "radius": 1.5, "tangent_chain": false})),
        ("solid.fillet", json!({"edges": [rim], "radius": 1.5, "type": "chord"})),
        ("solid.fillet", json!({"edges": [rim], "radius": 1.5, "type": "curvature"})),
        ("solid.chamfer", json!({"edges": [rim], "distance": 1.5})),
    ];
    for (command, blend) in blends {
        let what = format!("{command} {blend}");
        let on = |s: &mut Session, body: &str| {
            let mut p = blend.clone();
            p["body"] = json!(body);
            run(s, command, p);
        };
        let mut before = halves();
        let was = holds(&mut before);
        on(&mut before, "P");
        let one = holds(&mut before);
        on(&mut before, "P (1)");
        let want = holds(&mut before);
        assert!(was - one > 1.0 && one - want > 1.0, "{what}: each half loses its edge: {was}, {one}, {want}");
        let mut s = halves();
        sew(&mut s, &["P", "P (1)"], 12);
        assert_volume(&mut s, was, &what);
        on(&mut s, "Sewn");
        assert_volume(&mut s, want, &what);
        run(&mut s, "timeline.compute_all", json!({}));
        assert_volume(&mut s, want, &format!("{what}, computed again"));
    }
    // a kind made on one solid alone says so, and what it says works
    let mut s = halves();
    sew(&mut s, &["P", "P (1)"], 12);
    let uneven = json!({"body": "Sewn", "edges": [rim], "distance": 1.5, "distance2": 2.0});
    let said = s.execute("solid.chamfer", &uneven).unwrap_err().to_string();
    assert!(said.contains("2 solids of the body touch along the edge") && !said.contains("where 2 edges meet"), "{said}");
}

/// A plate with rounded corners and a box standing on it flush with its front, one body of two solids:
/// the edge they share runs on smoothly round the plate's rim, but not on the box. A pick there is the
/// edge of both, so the plate is blended all round and the box along its foot, whatever order the faces
/// were stitched in; it was the plate alone, or only the stretch they share, and nothing said so. A pick
/// on the free rim is the plate's, and the box standing on it keeps its foot.
#[test]
fn a_shared_edge_that_runs_on_is_blended_on_both_whatever_the_order_of_the_faces() {
    use std::f64::consts::{FRAC_PI_4, PI};
    let plate = 20.0 * (40.0 * 30.0 - (4.0 - PI) * 25.0);
    let foot = 30.0 * 15.0 * 10.0;
    // What a blend takes off the plate's rim, 100 mm straight and four quarters of radius 5, and off
    // the box's foot of 30 mm: the section's area along the way its centroid goes (Pappus).
    let off = |area: f64, centroid: f64| (area * (100.0 + 2.0 * PI * (5.0 - centroid)), area * 30.0);
    let blends =
        [("solid.fillet", "radius", off(1.0 - FRAC_PI_4, (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI))), ("solid.chamfer", "distance", off(0.5, 1.0 / 3.0))];
    // the middles of the rim's four sides and of its four quarters, the shared side first
    let q = 5.0 - 5.0 / 2.0_f64.sqrt();
    let sides = [[20.0, 0.0, 20.0], [40.0, 15.0, 20.0], [20.0, 30.0, 20.0], [0.0, 15.0, 20.0]];
    let quarters = [[q, q, 20.0], [40.0 - q, q, 20.0], [40.0 - q, 30.0 - q, 20.0], [q, 30.0 - q, 20.0]];
    let rim: Vec<[f64; 3]> = sides.into_iter().chain(quarters).collect();
    for order in 0..3 {
        for (command, size, (off_plate, off_foot)) in &blends {
            let both = plate + foot - off_plate - off_foot;
            let cases = [
                ("the shared edge", json!([sides[0]]), true, both),
                ("the shared edge and the free rim", json!([sides[1], sides[0]]), true, both),
                ("every edge of the rim by itself", json!(rim), false, both),
                ("the free rim", json!([sides[1]]), true, plate + foot - off_plate),
            ];
            for (what, edges, chain, want) in cases {
                let mut s = crate::session();
                block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
                let upright = json!([[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]]);
                run(&mut s, "solid.fillet", json!({"body": "P", "edges": upright, "radius": 5}));
                block(&mut s, "Q", ([5.0, 0.0, 20.0], [30.0, 15.0, 10.0]));
                for name in ["P", "Q"] {
                    run(&mut s, "surface.unstitch", json!({"body": name}));
                }
                let mut sheets: Vec<String> = extents(&mut s).into_iter().map(|(name, _)| name).collect();
                assert_eq!(sheets.len(), 16, "the plate has 10 faces, the box 6");
                match order {
                    0 => {}
                    1 => sheets.reverse(),
                    _ => sheets.rotate_left(10),
                }
                run(&mut s, "surface.stitch", json!({"bodies": sheets, "body_name": "Sewn"}));
                let what = format!("{command}, {what}, order {order}");
                assert_volume(&mut s, plate + foot, &what);
                let mut p = json!({"body": "Sewn", "edges": edges, "tangent_chain": chain});
                p[*size] = json!(1.0);
                run(&mut s, command, p);
                assert_volume(&mut s, want, &what);
                run(&mut s, "timeline.compute_all", json!({}));
                assert_volume(&mut s, want, &format!("{what}, computed again"));
            }
        }
    }
}

/// Blocks taken apart, their sheets in one of three orders, and stitched to the one body "Sewn".
fn sew_in_order(s: &mut Session, names: &[&str], order: usize) {
    for name in names {
        run(s, "surface.unstitch", json!({"body": name}));
    }
    let mut sheets: Vec<String> = extents(s).into_iter().map(|(name, _)| name).collect();
    match order {
        0 => {}
        1 => sheets.reverse(),
        _ => sheets.rotate_left(6),
    }
    run(s, "surface.stitch", json!({"bodies": sheets, "body_name": "Sewn"}));
}

/// A round too large for the rounded box on a plate, with Reduce: the edge they share is rounded on both
/// at one radius, the one the box takes by itself. The plate's edge of 40 mm is straight, so what it
/// loses is known by hand.
#[test]
fn a_shared_edge_reduced_to_fit_has_one_radius_on_both() {
    let rounded_box = |s: &mut Session| {
        block(s, "Q", ([5.0, 0.0, 20.0], [30.0, 15.0, 10.0]));
        let upright = json!([[5, 0, 25], [35, 0, 25], [35, 15, 25], [5, 15, 25]]);
        run(s, "solid.fillet", json!({"body": "Q", "edges": upright, "radius": 3}));
    };
    let reduced = |body: &str| json!({"body": body, "edges": [[20, 0, 20]], "radius": 12, "fit": "reduce"});
    let mut alone = crate::session();
    rounded_box(&mut alone);
    let made = run(&mut alone, "solid.fillet", reduced("Q"));
    let r = made["radius_applied"].as_f64().unwrap();
    assert!(r < 12.0, "the box alone can't take 12 mm: {made}");
    let box_alone = run(&mut alone, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for order in 0..3 {
        let mut s = crate::session();
        block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
        rounded_box(&mut s);
        sew_in_order(&mut s, &["P", "Q"], order);
        let made = run(&mut s, "solid.fillet", reduced("Sewn"));
        assert_eq!(made["radius_applied"].as_f64(), Some(r), "order {order}: {made}");
        assert_volume(&mut s, 24_000.0 - taken(r, 40.0) + box_alone, &format!("order {order}"));
    }
}

/// A round with Taper where the plate has less room at one end: its front face narrows from 18 mm to 2 mm
/// under a lip, the box on it has 20 mm all along. Each of the two is rounded as it is by itself: the
/// plate's round tapers, the box's keeps 3 mm. The box's edge of 40 mm is straight, so what it loses is
/// known by hand. Before, the plate was left sharp or the round was refused.
#[test]
fn a_shared_edge_tapers_only_on_the_solid_with_less_room() {
    let plate = |s: &mut Session| {
        block(s, "P", ([0.0; 3], [40.0, 20.0, 20.0]));
        run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
        run(s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 18], [0, 2]], "closed": true}));
        run(s, "solid.extrude", json!({"distance": 15, "operation": "join", "targets": ["P"]}));
    };
    let tapered = |body: &str| json!({"body": body, "edges": [[20, 0, 20]], "radius": 3, "fit": "taper"});
    let mut alone = crate::session();
    plate(&mut alone);
    assert_volume(&mut alone, 22_000.0, "the sharp plate");
    run(&mut alone, "solid.fillet", tapered("P"));
    let plate_alone = run(&mut alone, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let lost = 22_000.0 - plate_alone;
    assert!(taken(1.8, 40.0) < lost && lost < taken(3.0, 40.0), "the plate alone tapers: {lost}");
    for order in 0..3 {
        let mut s = crate::session();
        plate(&mut s);
        block(&mut s, "Q", ([0.0, 0.0, 20.0], [40.0, 20.0, 20.0]));
        sew_in_order(&mut s, &["P", "Q"], order);
        run(&mut s, "solid.fillet", tapered("Sewn"));
        assert_volume(&mut s, plate_alone + 16_000.0 - taken(3.0, 40.0), &format!("order {order}"));
    }
}

/// A round of 6 mm with Taper where both have less room at an end, the plate 2 mm and the box 4 mm: the note
/// names the smaller end, 0.9 of the plate's 2 mm, whichever of the two is rounded first.
#[test]
fn a_taper_on_both_of_two_touching_solids_names_the_smaller_end() {
    for order in 0..3 {
        let mut s = crate::session();
        // each a block with a lip in front, `lip` the lip's outline in the plane of the front
        for (name, z, lip) in [("P", 0, [[0, 0], [40, 0], [40, 18], [0, 2]]), ("Q", 20, [[0, 24], [40, 38], [40, 40], [0, 40]])] {
            block(&mut s, name, ([0.0, 0.0, f64::from(z)], [40.0, 20.0, 20.0]));
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}}));
            run(&mut s, "sketch.line", json!({"points": lip, "closed": true}));
            run(&mut s, "solid.extrude", json!({"distance": 15, "operation": "join", "targets": [name]}));
        }
        sew_in_order(&mut s, &["P", "Q"], order);
        let made = run(&mut s, "solid.fillet", json!({"body": "Sewn", "edges": [[20, 0, 20]], "radius": 6, "fit": "taper"}));
        let said = made["warning"].as_str().unwrap_or_default();
        assert!(said.ends_with("down to 1.8 mm"), "order {order}: {said}");
    }
}

/// A wall two blocks share, moved into the upper one: the blocks become one solid, the space both then
/// take counts once, and the move says so. Moved the other way, a gap opens and nothing is joined.
/// On a plate the upper block covers by half, the plate's top grows where it is free.
#[test]
fn a_wall_moved_into_the_block_beside_it_says_that_it_joins_them() {
    let same = (([0.0, 0.0, 20.0], [40.0, 30.0, 10.0]), 36_000.0, 0.0);
    let half = (([20.0, 0.0, 20.0], [20.0, 30.0, 10.0]), 30_000.0, 20.0 * 30.0);
    for (upper, whole, free) in [same, half] {
        for order in 0..3 {
            for distance in [1.0, -1.0] {
                let what = format!("{whole}, order {order}, moved by {distance}");
                let mut s = crate::session();
                block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
                block(&mut s, "Q", upper);
                sew_in_order(&mut s, &["P", "Q"], order);
                let made = run(&mut s, "solid.offset_face", json!({"body": "Sewn", "faces": [[10, 15, 20]], "distance": distance}));
                let said = made["warning"].as_str().unwrap_or_default();
                if distance > 0.0 {
                    assert_volume(&mut s, whole + free, &what);
                    assert!(said.ends_with("it had 2 solids and has 1 now"), "{what}: {said}");
                } else {
                    assert_volume(&mut s, whole - 40.0 * 30.0, &what);
                    assert_eq!(said, "", "{what}");
                }
            }
        }
    }
}

/// A box at the front and one at the back of a plate, and a mirror of the blend at the front moved
/// before that blend in the timeline, where it has only the pick to go by: it blends the plate and the
/// box there all the same, as it does after the blend.
/// A design saved by an older version can hold them in that order; today the move has to be allowed.
#[test]
fn a_mirror_before_its_blend_blends_both_solids_too() {
    // the plate's two edges of 40 mm and the foot of each box, 30 mm
    let long = 2.0 * (40.0 + 30.0);
    let blends = [("solid.fillet", "radius", taken(1.0, long)), ("solid.chamfer", "distance", 0.5 * long)];
    for order in 0..3 {
        for (command, size, off) in &blends {
            let mut s = crate::session();
            block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
            block(&mut s, "Q", ([5.0, 0.0, 20.0], [30.0, 10.0, 10.0]));
            block(&mut s, "S", ([5.0, 20.0, 20.0], [30.0, 10.0, 10.0]));
            sew_in_order(&mut s, &["P", "Q", "S"], order);
            let mut p = json!({"body": "Sewn", "edges": [[20, 0, 20]], "name": "Blend"});
            p[*size] = json!(1.0);
            run(&mut s, command, p);
            run(&mut s, "solid.mirror", json!({"features": ["Blend"], "plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}, "name": "Copy"}));
            assert_volume(&mut s, 30_000.0 - off, &format!("{command}, order {order}"));
            run(&mut s, "timeline.reorder", json!({"feature": "Copy", "before": "Blend", "allow_errors": true}));
            assert_volume(&mut s, 30_000.0 - off, &format!("{command}, order {order}, the mirror first"));
        }
    }
}

/// `curvature-round-on-one-of-two-touching-solids-0.79.0.sc`, saved by SolidCraft 0.79.0: a box of 20 x
/// 15 x 10 on a plate of 60 x 30 x 20, one body, and a curvature-continuous round of 1 mm on the edge
/// they share. 0.79.0 rounded the plate only, over the 40 mm up to the box's far side, and left the box
/// sharp. The round isn't made like that now: the design opens as it was saved, says why the round can't
/// be rebuilt, and keeps its shape when everything is computed again.
#[test]
fn a_round_0_79_0_made_on_one_of_two_touching_solids_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/curvature-round-on-one-of-two-touching-solids-0.79.0.sc");
    let mut s = crate::session();
    let opened = run(&mut s, "doc.open", json!({"path": path}));
    let said = opened["warnings"].to_string();
    assert!(said.contains("Fillet1 can't be rebuilt in this version") && said.contains("each of them takes this blend, but"), "{said}");
    // (Combine doesn't join two curvature-continuous rounds along the edge, so the message doesn't say it)
    assert!(said.contains("they then stay bodies of their own") && !said.contains("Combine"), "{said}");
    assert_volume(&mut s, 38_991.415_9, "as saved");
    run(&mut s, "timeline.compute_all", json!({}));
    assert_volume(&mut s, 38_991.415_9, "computed again");
}

/// Builds before sewed both halves as one, and the edges along their common rim then lay between a face
/// of the one and a face of the other. A round saved on an edge of such a name is found on the rim, not
/// on the edge of one of those faces that runs the same way, and it is made on both halves.
#[test]
fn a_round_saved_on_an_edge_between_two_solids_is_found_on_their_rim() {
    let rim = [15.0, 15.0, 20.0];
    let mut s = crate::session();
    block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
    run(&mut s, "solid.split_body", json!({"body": "P", "plane": {"origin": [20, 15, 10], "normal": [1.0, 0.0, 0.5]}}));
    sew(&mut s, &["P", "P (1)"], 12);
    let edges = run(&mut s, "model.edges", json!({"body": "Sewn"}));
    let at_rim: Vec<Vec<String>> = (edges["edges"].as_array().unwrap().iter())
        .filter(|e| (0..3).all(|k| (e["mid"][k].as_f64().unwrap() - rim[k]).abs() < 1e-6))
        .map(|e| e["name"].as_str().unwrap().split('|').map(String::from).collect())
        .collect();
    let [one, other] = at_rim.as_slice() else { panic!("{at_rim:?}") };
    assert!(one.len() == 2 && other.len() == 2, "{at_rim:?}");
    round(&mut s, rim, 1.5);
    let want = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let blend = s.doc.features.last().unwrap().id;
    for a in one {
        for b in other {
            let mut name = [a.as_str(), b.as_str()];
            name.sort_unstable();
            let name = name.join("|");
            s.doc_mut().feature_mut(blend).unwrap().edge_names = vec![name.clone()];
            run(&mut s, "timeline.compute_all", json!({}));
            assert_volume(&mut s, want, &name);
        }
    }
}

/// A weld picked on the rim two halves share, saved by a face of each (sewn as one, the rim lay between
/// those), still finds its edge there: it is neither gone nor read as cut into pieces.
#[test]
fn a_weld_saved_on_an_edge_between_two_solids_is_found_on_their_rim() {
    use solidcraft_doc::weld_follow::{follow_picks, saved_point_on};
    let rim = [15.0, 15.0, 20.0];
    let mut s = crate::session();
    block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
    run(&mut s, "solid.split_body", json!({"body": "P", "plane": {"origin": [20, 15, 10], "normal": [1.0, 0.0, 0.5]}}));
    sew(&mut s, &["P", "P (1)"], 12);
    let edges = run(&mut s, "model.edges", json!({"body": "Sewn"}));
    let at_rim: Vec<Vec<String>> = (edges["edges"].as_array().unwrap().iter())
        .filter(|e| (0..3).all(|k| (e["mid"][k].as_f64().unwrap() - rim[k]).abs() < 1e-6))
        .map(|e| e["name"].as_str().unwrap().split('|').map(String::from).collect())
        .collect();
    let [one, other] = at_rim.as_slice() else { panic!("{at_rim:?}") };
    let world = s.world_state().unwrap();
    let sewn = world.body("Sewn").unwrap();
    for a in one {
        for b in other {
            let mut name = [a.as_str(), b.as_str()];
            name.sort_unstable();
            let name = name.join("|");
            let picks = json!({"line": [{"body": "Sewn", "index": 0, "edge": rim, "name": name}]});
            let weld = json!({"weld_type": "fillet", "size": {"a": 2}, "picks": picks});
            let weld: solidcraft_doc::weld::WeldSettings = serde_json::from_value(weld).unwrap();
            let now = follow_picks(&weld, &[sewn]).unwrap_or_else(|why| panic!("{name}: {why:?}"));
            let pick = &now.picks["line"][0];
            let at = pick.edge.unwrap();
            assert!((0..3).all(|k| (at[k] - rim[k]).abs() < 1e-6), "{name}: {at:?}");
            assert!(saved_point_on(sewn, pick, pick.index.unwrap()), "{name}: {:?}", pick.index);
        }
    }
}

/// Sewn as one, a piece of the rim could be the only edge between its faces and have no number. Now the
/// same two faces meet in two pieces: the name means the one the round was picked on, on both halves.
#[test]
fn a_round_saved_without_a_number_is_found_on_its_piece_of_a_rim() {
    let mut s = crate::session();
    block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
    let pocket = json!({"corner": [15, 25, 7], "length": 10, "width": 5, "height": 6, "operation": "cut", "targets": ["P"]});
    run(&mut s, "solid.box", pocket);
    run(&mut s, "solid.split_body", json!({"body": "P", "plane": {"origin": [20, 15, 10], "normal": [0.1, 0.0, 1.0]}}));
    for name in ["P", "P (1)"] {
        run(&mut s, "surface.unstitch", json!({"body": name}));
    }
    let sheets = run(&mut s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().iter().map(|b| b["name"].clone()).collect::<Vec<_>>();
    run(&mut s, "surface.stitch", json!({"bodies": sheets, "body_name": "Sewn"}));
    let edges = run(&mut s, "model.edges", json!({"body": "Sewn"}));
    let pieces: Vec<(Vec<f64>, String)> = (edges["edges"].as_array().unwrap().iter())
        .map(|e| (e["mid"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>(), e["name"].as_str().unwrap().to_string()))
        .filter(|(mid, name)| (mid[1] - 30.0).abs() < 1e-6 && name.contains('~') && (mid[2] - 10.0).abs() < 1.5)
        .collect();
    assert_eq!(pieces.len(), 4, "{pieces:?}");
    let before = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for (mid, name) in &pieces {
        round(&mut s, [mid[0], mid[1], mid[2]], 1.0);
        let want = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        // the plane leans along the side, not across it: both halves have a square edge there, 15 long in x
        let (long, square) = (15.0 * 1.01f64.sqrt(), 1.0 - std::f64::consts::FRAC_PI_4);
        assert!((before - want - 2.0 * long * square).abs() < 1e-6 * before, "{name}: {before} to {want}");
        let blend = s.doc.features.last().unwrap().id;
        let unnumbered = name.split('~').next().unwrap().to_string();
        s.doc_mut().feature_mut(blend).unwrap().edge_names = vec![unnumbered.clone()];
        run(&mut s, "timeline.compute_all", json!({}));
        assert_volume(&mut s, want, &unnumbered);
        run(&mut s, "edit.undo", json!({}));
        assert_volume(&mut s, before, "without the round");
    }
}

/// The same on the rim of a hole that the cut meets in two arcs, where the hole's wall keeps the name
/// it had before the cut: the name is found by the point. The round goes on over the other arc, so its volume
/// is the same from either.
#[test]
fn a_round_saved_without_a_number_is_found_round_a_hole() {
    let mut s = crate::session();
    block(&mut s, "P", ([0.0; 3], [40.0, 30.0, 20.0]));
    run(&mut s, "solid.cylinder", json!({"base": [20, 15, -1], "radius": 6, "height": 22, "operation": "cut", "targets": ["P"]}));
    run(&mut s, "solid.split_body", json!({"body": "P", "plane": {"origin": [24, 15, 10], "normal": [1.0, 0.0, 0.5]}}));
    for name in ["P", "P (1)"] {
        run(&mut s, "surface.unstitch", json!({"body": name}));
    }
    let sheets = run(&mut s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().iter().map(|b| b["name"].clone()).collect::<Vec<_>>();
    run(&mut s, "surface.stitch", json!({"bodies": sheets, "body_name": "Sewn"}));
    let edges = run(&mut s, "model.edges", json!({"body": "Sewn"}));
    let arcs: Vec<([f64; 3], String)> = (edges["edges"].as_array().unwrap().iter())
        .map(|e| ([0, 1, 2].map(|k| e["mid"][k].as_f64().unwrap()), e["name"].as_str().unwrap().to_string()))
        .filter(|(_, name)| name.starts_with("F2:side|") && name.contains('~'))
        .collect();
    assert_eq!(arcs.len(), 2, "{edges}");
    let before = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    for (mid, name) in &arcs {
        round(&mut s, *mid, 0.5);
        let want = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        assert!(before - want > 0.1, "{name}: {before} to {want}");
        let blend = s.doc.features.last().unwrap().id;
        let unnumbered = name.split('~').next().unwrap().to_string();
        s.doc_mut().feature_mut(blend).unwrap().edge_names = vec![unnumbered.clone()];
        run(&mut s, "timeline.compute_all", json!({}));
        assert_volume(&mut s, want, &unnumbered);
        run(&mut s, "edit.undo", json!({}));
        assert_volume(&mut s, before, "without the round");
    }
}

/// The same where the round is too large for one of the halves only: the message says that another
/// solid takes it, and taking them apart, rounding that one and joining them gives the body it says.
#[test]
fn a_round_too_large_for_one_of_two_stitched_halves_says_how_the_other_takes_it() {
    let (w, h) = (28.482103499375214, 16.90740816508001);
    let plane = json!({"origin": [14.295546328129836, 15.792742280160693, 9.838317485071821], "normal": [-0.9014174913623729, 0.38611907598223216, 0.2619196539105544]});
    let rim = json!([[11.50090274107593, 15.87393481648646, 0.10063434248558445]]);
    let r = 0.5072222449524079;
    let mut s = crate::session();
    block(&mut s, "P", ([0.0; 3], [40.0, w, h]));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [15.312963249444682, w / 2.0, -1], "radius": 4.147060697566782, "height": h + 2.0, "operation": "cut", "targets": ["P"]}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [14.0, 8.544631049812564, 10.144444899048006], "length": 12.0, "width": 8.544631049812564, "height": h, "operation": "cut", "targets": ["P"]}),
    );
    run(&mut s, "solid.split_body", json!({"body": "P", "plane": plane}));
    run(&mut s, "surface.unstitch", json!({"body": "P (1)"}));
    // (the other half is one body yet)
    let mut second: Vec<Extent> = extents(&mut s).into_iter().filter(|(name, _)| name != "P").map(|(_, extent)| extent).collect();
    run(&mut s, "surface.unstitch", json!({"body": "P"}));
    let sheets: Vec<String> = extents(&mut s).into_iter().map(|(name, _)| name).collect();
    run(&mut s, "surface.stitch", json!({"bodies": sheets, "body_name": "Sewn"}));
    let holds = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let was = holds(&mut s);
    let said = s.execute("solid.fillet", &json!({"body": "Sewn", "edges": rim, "radius": r})).unwrap_err().to_string();
    assert!(said.contains("larger than the faces beside its edges allow") && said.contains("another one of them takes this blend"), "{said}");
    // which of the two it is that can't take it
    assert!(said.contains("(this is the solid from ("), "{said}");
    // what it says to do; of the two walls on each other either will do
    assert!(said.contains("unstitch the body, stitch the faces of each solid on their own"), "{said}");
    let alike = |a: &Extent, b: &Extent| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6);
    taken_apart(&mut s, |extent| second.iter().position(|e| alike(e, &extent)).map(|k| second.swap_remove(k)).is_some());
    assert!(second.is_empty(), "every face of the second half is found: {second:?}");
    let on = |body: &str| json!({"body": body, "edges": rim, "radius": r});
    let alone = s.execute("solid.fillet", &on("Other")).unwrap_err().to_string();
    assert!(!alone.contains("another one of them"), "a solid by itself: {alone}");
    run(&mut s, "solid.fillet", on("One"));
    let want = holds(&mut s);
    assert!(was - want > 0.1, "the other solid loses its edge: {was}, {want}");
    run(&mut s, "solid.combine", json!({"target": "Other", "tools": ["One"], "operation": "join"}));
    assert_volume(&mut s, want, "taken apart, rounded and joined");
}

/// A post of radius 5 and height 20 in a ring of radius 15 and height 10, one body of two solids. The
/// post's wall moved out by 1 would stand in the ring, so the move is refused and says why; it used to
/// move in instead, to 7288.49 mm³. In by 1 it leaves a gap: 2500 pi less 9 pi x 20 is 2320 pi.
#[test]
fn a_wall_moved_into_the_solid_round_it_says_what_is_in_the_way() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    for (name, radii, height) in [("Ring", &[15.0, 5.0][..], 10.0), ("Post", &[5.0][..], 20.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": name}));
        for r in radii {
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": name, "distance": height, "operation": "new", "body_name": name}));
    }
    sew(&mut s, &["Ring", "Post"], 7);
    assert_volume(&mut s, 2500.0 * PI, "sewn");
    let wall = |by: f64| json!({"body": "Sewn", "faces": [[5.0, 0.0, 15.0]], "distance": by});
    let e = s.execute("solid.offset_face", &wall(1.0)).unwrap_err().to_string();
    assert!(e.contains("the face goes into another solid of this body; to make them one there, unstitch the body"), "{e}");
    assert_volume(&mut s, 2500.0 * PI, "refused");
    run(&mut s, "solid.offset_face", wall(-1.0));
    assert_volume(&mut s, 2320.0 * PI, "moved in");
    run(&mut s, "edit.undo", json!({}));
    // what it says to do: the post is 6 wide then, and the ring starts there
    taken_apart(&mut s, |[low, high]| high[0] < 5.1 && !(low[2].abs() < 1e-6 && (high[2] - 10.0).abs() < 1e-6));
    run(&mut s, "solid.offset_face", json!({"body": "One", "faces": [[5.0, 0.0, 15.0]], "distance": 1.0}));
    run(&mut s, "solid.combine", json!({"target": "Other", "tools": ["One"], "operation": "join"}));
    assert_volume(&mut s, 36.0 * PI * 20.0 + (225.0 - 36.0) * PI * 10.0, "taken apart, moved and joined");
}
