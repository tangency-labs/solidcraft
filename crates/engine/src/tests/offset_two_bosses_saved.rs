//! Offset Face on a plate where two bosses stand close together, rounded at their feet (#36575),
//! the offset of a short side between a corner and a hole (#37004), and of a hole that comes back
//! out past the next side (#37123), and the shell of a block with a slot turned a few degrees
//! (#38217, #38859).

use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::PI;

/// The Plate's volume and the names of its faces, sorted.
fn plate(s: &mut Session) -> (f64, Vec<String>) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let faces = run(s, "model.faces", json!({"body": "Plate"}));
    let mut names: Vec<String> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_owned()).collect();
    names.sort();
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), names)
}

/// The area two circles of radius `a` and `b` cover, `d` apart and crossing: both discs less
/// their lens.
fn two_discs(a: f64, b: f64, d: f64) -> f64 {
    let half = |r: f64, q: f64| ((d * d + r * r - q * q) / (2.0 * d * r)).det_acos();
    let (u, v) = (half(a, b), half(b, a));
    PI * (a * a + b * b) - a * a * (u - u.det_sin() * u.det_cos()) - b * b * (v - v.det_sin() * v.det_cos())
}

/// The 80 x 80 x 20 plate's top moved `d` with the two rounds of 0.9 following. Each round keeps
/// its shape and goes up or down with the top, and the bosses' tops stay, so the plate gains the
/// top's area outside the two bosses times `d`. No face comes, goes or changes its name.
///
/// Before, moved out with the small boss along Y it was refused; the other cases came out with
/// split or renamed rounds.
#[test]
fn a_plates_top_beside_two_close_bosses_moves_with_both_rounds() {
    for at in [[0.0, 6.0], [6.0, 0.0]] {
        for d in [0.5, -0.5, 2.0] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [-40, -40, 0], "length": 80, "width": 80, "height": 20, "body_name": "Plate"}));
            run(&mut s, "solid.cylinder", json!({"base": [0, 0, 20], "radius": 8, "height": 10, "operation": "join", "targets": ["Plate"]}));
            run(&mut s, "solid.cylinder", json!({"base": [at[0], at[1], 20], "radius": 3, "height": 10, "operation": "join", "targets": ["Plate"]}));
            run(&mut s, "solid.fillet", json!({"edges": [[-8.0 * at[0] / 6.0, -8.0 * at[1] / 6.0, 20]], "radius": 0.9, "body": "Plate"}));
            let before = plate(&mut s);
            run(&mut s, "solid.offset_face", json!({"faces": [[-39, -39, 20]], "distance": d}));
            let after = plate(&mut s);
            let want = before.0 + d * (6400.0 - two_discs(8.0, 3.0, 6.0));
            assert!(rel(after.0, want) < 1e-7, "{at:?} by {d}: {} against {want}", after.0);
            assert_eq!(after.1, before.1, "{at:?} by {d}");
        }
    }
}

/// `offset-plate-two-bosses-rounds-0.69.0.sc`, saved by SolidCraft 0.69.0: the plate above with the
/// small boss along Y, its top moved out 0.5, and then the bosses' top rims chamfered 0.5. The
/// rebuild is the same body, face names included, with nothing to say or save. Before, the Offset
/// Face was refused.
#[test]
fn two_close_bosses_offset_by_0_69_0_rebuild_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-plate-two-bosses-rounds-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = plate(&mut s);
    let said = s.settle_recheck(true);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    let rebuilt = plate(&mut s);
    assert!(rel(rebuilt.0, saved.0) < 1e-9, "{} against {}", rebuilt.0, saved.0);
    assert_eq!(rebuilt.1, saved.1);
}

/// #11377: `spring-outer-wall-offset-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a spring
/// (`Spring`) of a 2 x 2 section between radii 9 and 11, pitch 8, its outer wall moved out 1 (`Move
/// wall`). The parameter Turns took it from 0.4 of a turn to a whole one, whose walls are each two
/// faces that meet at the half turn; 0.69.0 then refused the move and saved the spring as swept.
///
/// A 2 high section between radii r and R sweeps `2 pi (R² - r²)` in one turn, whatever the pitch:
/// `80 pi` as saved and `126 pi` with R = 12. The moved walls lie within 8e-4 mm of the exact ones, over
/// less than 2000 mm² of boundary: 1.6 mm³. The design opens as saved, the note says the spring came
/// out differently, and Undo shows its whole outer wall moved.
#[test]
fn a_springs_wall_offset_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spring-outer-wall-offset-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let refused = |s: &Session| s.model.results.iter().find(|r| r.name == "Move wall").unwrap().error.is_some();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!(rel(saved, 80.0 * PI) < 1e-6, "shown as saved: {saved}");
    assert!(refused(&s), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert!(!refused(&s), "it builds now: {:?}", s.model.results);
    assert!(said.contains("Spring came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 126.0 * PI).abs() < 1.6, "rebuilt: {rebuilt} against {}", 126.0 * PI);
}

/// `shell-short-side-by-a-hole-0.69.0.sc`, saved by SolidCraft 0.69.0: a 60 x 60 x 12 plate with a
/// hole of radius 8 about (-0.3, 3.7) and a rectangular one, x 7.1 to 14.1 and y 0 to 13.1, that
/// runs into it and leaves 0.66 of its left side below it; shelled 3.6 with the top open, then an
/// outer edge chamfered 2. 0.69.0 kept that short side's offset, turned round, and cut 96.137 mm³
/// too much out of the wall beside the hole, down to 0.23 thick (#37004).
///
/// Right is the plate less both holes, less the cavity, less the chamfer's `2 * 2 / 2 * 12`. The
/// cavity is 8.4 high on the 52.8 square less the holes grown by the wall: the disc of radius
/// 11.6 and the 14.2 x 20.3 rectangle, less what they share. Shared is the part of a disc of
/// radius `r` past `a` along x from its axis and above `b` below it: `F(c) - F(a) + b (c - a)`
/// with `c = sqrt(r² - b²)` and `F` the area under the circle, and the segment past `c`.
#[test]
fn a_shell_beside_a_short_side_saved_by_0_69_0_says_it_came_out_differently() {
    let shared = |r: f64, a: f64, b: f64| {
        let under = |x: f64| (x * (r * r - x * x).sqrt() + r * r * (x / r).det_asin()) / 2.0;
        let c = (r * r - b * b).sqrt();
        under(c) - under(a) + b * (c - a) + r * r * (c / r).det_acos() - c * b
    };
    // the disc of radius 8 reaches the rectangle's left side only, from y 0.66 to 6.74
    let half = (64.0_f64 - 7.4 * 7.4).sqrt();
    let bite = 64.0 * (7.4_f64 / 8.0).det_acos() - 7.4 * half;
    let plate = 12.0 * (3600.0 - PI * 64.0 - 7.0 * 13.1 + bite);
    let grown = PI * 11.6 * 11.6 + 14.2 * 20.3 - shared(11.6, 3.8, 7.3);
    let right = plate - 8.4 * (52.8 * 52.8 - grown) - 24.0;

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-short-side-by-a-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 21_198.347_031_516_57;
    assert!((right - saved - 96.137).abs() < 1e-3, "{right}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), right) < 1e-9, "rebuilt: {} against {right}", volume(&mut s));
}

/// The volume of the block `3 x 2.4 x 2` of #38217, its slot shelled 0.2 with the bottom open. The
/// slot, z 0.8 to 1, is the outline's part inside the block. The cavity is the block less 0.2 at
/// each side and at the top, `2.6 x 2 x 1.8`, less the slot grown 0.2 on every side, 0.6 high: the
/// outline with its sides moved out 0.2, cut at x = y = 0.2.
fn block_with_a_turned_slot_shelled(outline: [[f64; 2]; 4]) -> f64 {
    // a line `a x + b y = c`: one side of the outline (it runs counterclockwise), moved out `by`
    let side = |i: usize, by: f64| {
        let ([px, py], [qx, qy]) = (outline[i], outline[(i + 1) % 4]);
        let (dx, dy) = (qx - px, qy - py);
        let l = (dx * dx + dy * dy).sqrt();
        [dy / l, -dx / l, (dy * px - dx * py) / l + by]
    };
    let meet = |[a, b, c]: [f64; 3], [d, e, f]: [f64; 3]| {
        let t = a * e - b * d;
        [(c * e - b * f) / t, (a * f - c * d) / t]
    };
    let area = |p: &[[f64; 2]]| (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()])).map(|(p, q)| p[0] * q[1] - q[0] * p[1]).sum::<f64>() / 2.0;
    let (left, front) = (|at: f64| [1.0, 0.0, at], |at: f64| [0.0, 1.0, at]);
    // the fourth side leaves the block at x = 0 and comes back through y = 0; grown, it is at x < 0
    let slot = area(&[
        meet(side(0, 0.0), front(0.0)),
        meet(side(0, 0.0), side(1, 0.0)),
        meet(side(1, 0.0), left(0.0)),
        meet(side(2, 0.0), left(0.0)),
        meet(side(2, 0.0), front(0.0)),
    ]);
    let grown = area(&[meet(side(0, 0.2), front(0.2)), meet(side(0, 0.2), side(1, 0.2)), meet(side(1, 0.2), left(0.2)), [0.2, 0.2]]);
    3.0 * 2.4 * 2.0 - 0.2 * slot - (2.6 * 2.0 * 1.8 - 0.6 * grown)
}

/// #38217: a slot turned 3.4° in the side of a small block, whose shell was refused. Its long side,
/// moved out by the wall, ends 0.2 along itself from the front wall's inside, `0.2 (sec 3.4° - 1)`
/// = 3.6e-4 short of the front face, and that corner was made one with the point where the side
/// crosses the front face.
#[test]
fn a_block_with_a_slot_turned_a_few_degrees_shells_to_its_closed_form() {
    let outline = [[0.9056939, -1.0182164], [0.7652798, 1.3275957], [-0.0232989, 1.1128643], [0.1071233, -1.0660167]];
    let right = block_with_a_turned_slot_shelled(outline);
    assert!((right - 5.457_352).abs() < 1e-6, "{right}");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 3, "width": 2.4000000000000004, "height": 2, "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0.8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K0"}));
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "K0", "distance": 0.2, "operation": "cut"}));
    run(&mut s, "solid.shell", json!({"faces": [[1.5, 1.2, 0]], "thickness": 0.2}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!((&m["body_count"], &m["bodies"][0]["faces"], &m["bodies"][0]["closed"]), (&json!(1), &json!(20), &json!(true)), "{m}");
    assert!(rel(volume(&mut s), right) < 1e-9, "{} against {right}", volume(&mut s));

    // `turned-slot-shell-0.69.0.sc`: the same steps saved by SolidCraft 0.69.0, which built them
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/turned-slot-shell-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), right) < 1e-9, "as saved: {} against {right}", volume(&mut s));
    s.settle_recheck(true);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), right) < 1e-9, "rebuilt: {} against {right}", volume(&mut s));
}

/// `shell-past-the-next-side-0.69.0.sc`, saved by SolidCraft 0.69.0: a 70 x 70 x 9 plate with a
/// hole of radius 3 about (-1.8, 3.3) running into a rectangular one, x 0 to 7 and y 0 to 6,
/// shelled 4.1 with the top open. 0.69.0 left out the piece of the hole's wall that comes back out
/// past the side y = 6, moved in, and built 4.020 mm³ too little wall (#37123). That piece is not
/// made, so the shell is refused now: the design opens as saved, and a rebuild says why.
#[test]
fn a_shell_saved_by_0_69_0_with_a_thin_wall_past_a_hole_is_kept_and_then_refused() {
    // the disc of radius 3 and the rectangle share the disc's part past x = 0, 1.8 from its axis
    let shared = 9.0 * 0.6_f64.det_acos() - 1.8 * 2.4;
    let plate = 9.0 * (4900.0 - PI * 9.0 - 42.0 + shared);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-past-the-next-side-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 26_077.913_518_278_25;
    assert!(rel(volume(&mut s), saved) < 1e-9, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().any(|r| r.error.is_some()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), plate) < 1e-9, "unshelled: {} against {plate}", volume(&mut s));
}

/// #40746: `shell-short-sides-at-both-ends-0.73.0.sc`, saved by SolidCraft 0.73.0: a plate 52 x 34.7 x 12
/// with a hole of radius 6.5 through the middle of a slot's side, shelled 3.9 with both ends open. The
/// piece of the hole's wall under the slot is missing there, 6.488 mm³. It opens as saved, says that it
/// came out differently, and Undo shows it with the whole wall, 9248.587 mm³ (worked out by hand).
#[test]
fn a_shell_saved_without_a_piece_of_a_holes_wall_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-short-sides-at-both-ends-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let saved = volume(&mut s);
    assert!((saved - 9242.0990).abs() < 1e-3, "opened as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said:?}");
    assert!((volume(&mut s) - saved).abs() < 1e-3, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 9248.5872).abs() < 1e-3, "rebuilt: {rebuilt}");
}

/// #38859: the block of #38217 with a slot whose fourth side leaves it through x = 0, so that a post
/// that thins to nothing is left at the corner x = y = 0. Moved in by the wall, the slot's outline
/// runs out past the inside of the front wall and of the left one at one corner. The first of the two
/// walls to be rebuilt there left its edge in two pieces, under and over the slot, and the
/// second, asking both pieces whether they pass the corner, was carried on past it by strips that lie
/// on one another. Whether the merge got through those was a matter of the last digit of a
/// coordinate: 0.72.0 refuses each outline here, drawn as a sketch or made as a box, and builds the
/// first with 1.3275957 in it.
#[test]
fn a_block_with_a_slot_across_its_corner_shells_to_its_closed_form() {
    let outlines = [
        [
            [0.905_693_899_999_999_9, -1.0182164],
            [0.7652798, 1.327_595_700_000_000_5],
            [-0.023_298_900_000_000_01, 1.1128643],
            [0.1071233, -1.0660167],
        ],
        // turned 8 and 12 degrees
        [[0.99, -1.0], [0.66, 1.3], [-0.11, 1.09], [0.18, -1.0]],
        [[0.985, -1.0], [0.662, 1.301], [-0.11, 1.089], [0.184, -1.0]],
        [[1.057, -1.0], [0.573, 1.277], [-0.184, 1.068], [0.256, -1.0]],
    ];
    for outline in outlines {
        let right = block_with_a_turned_slot_shelled(outline);
        for drawn in [true, false] {
            let mut s = Session::default();
            if drawn {
                run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "B"}));
                run(&mut s, "sketch.line", json!({"points": [[0, 0], [3, 0], [3, 2.4], [0, 2.4]], "closed": true}));
                run(&mut s, "solid.extrude", json!({"sketch": "B", "distance": 2, "operation": "new", "body_name": "P"}));
            } else {
                run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 3, "width": 2.4, "height": 2, "body_name": "P"}));
            }
            run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0.8], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K"}));
            run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
            run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 0.2, "operation": "cut", "targets": ["P"]}));
            run(&mut s, "solid.shell", json!({"body": "P", "faces": [[1.5, 1.2, 0]], "thickness": 0.2}));
            let m = run(&mut s, "inspect.measure", json!({}));
            let body = &m["bodies"][0];
            assert_eq!((&m["body_count"], &body["faces"], &body["closed"]), (&json!(1), &json!(20), &json!(true)), "{outline:?}, drawn {drawn}: {m}");
            assert!(rel(volume(&mut s), right) < 1e-9, "{outline:?}, drawn {drawn}: {} against {right}", volume(&mut s));
        }
    }
}
