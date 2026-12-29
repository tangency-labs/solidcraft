use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-7));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #9267: `copied-hole-wall-piece-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate of 60 by 20 by 10 with a
/// hole of radius 5, a pattern that makes a second one, and a chamfer of 1 on the second hole's lower rim.
/// The chamfer's edge name was changed to the one an older kernel gave it, with the hole's wall split at a
/// blend that is gone (`F2:side@F3.1#[F9:blend(...)]`), as in the reporter's design. 0.69.0 didn't find that
/// edge, so the design holds the plate without the chamfer: `60 * 20 * 10 - 2 * 250 pi`.
///
/// Rebuilt, the chamfer is there. It takes a ring of `pi ((6 - z)^2 - 5^2)` at each height `z` up to 1,
/// `16 pi / 3` in all.
#[test]
fn a_chamfer_0_69_0_lost_on_a_copied_holes_rim_is_made() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/copied-hole-wall-piece-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", 12000.0 - 500.0 * PI, 8)];
    holds(&mut s, "shown as saved", &saved);
    let error = |s: &Session| s.model.results.iter().find(|r| r.name == "Chamfer1").unwrap().error.clone();
    assert!(error(&s).is_some(), "0.69.0 refused Chamfer1: {:?}", s.model.results);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Plate", 12000.0 - 500.0 * PI - 16.0 / 3.0 * PI, 9)]);
}

/// #35622: `merged-side-round-38e-9-0.69.0.sc` and its two neighbours, saved by SolidCraft 0.69.0,
/// are an outline 90 by 68.45 with a line up its middle, extruded whole to a height `H` of 6, with a
/// round of 1 on its bottom side's lower edge. The bottom side is two lines whose shared point is
/// 3.8e-8, 1e-6 or 1e-5 off straight, and 0.69.0 named the one side made of them after the
/// middle line (`F2:side:l7`), which is on no side. The side has the name of its own lines now, and
/// the saved edge still finds it when the height changes. In `merged-side-round-both-0.69.0.sc` the top side is
/// two such lines too (both 3.8e-8 off): 0.69.0 named both sides after the middle line and numbered them, and the
/// round is on `F2:side:l7#1`.
#[test]
fn a_round_on_a_side_0_69_0_named_after_the_line_between_its_two_lines_is_rebuilt() {
    for off in ["38e-9", "1e-6", "1e-5", "both"] {
        let file = format!("src/tests/fixtures/merged-side-round-{off}-0.69.0.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        let volume = |height: f64| 90.0 * 68.45 * height - (1.0 - PI / 4.0) * 90.0;
        holds(&mut s, off, &[("Body1", volume(6.0), 7)]);
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "5.5 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{off}: {:?}", s.model.results);
        holds(&mut s, off, &[("Body1", volume(5.5), 7)]);
    }
}

/// #35622: the same designs with a right corner or both moved 1 outward. The middle of a side made of two lines is
/// then on its right line, and the side is guessed to be made from that one (`F2:side:l1`), so the saved edge is
/// lost. In `merged-side-round-both-0.69.0.sc` the side can also lose its number only (`F2:side:l7`), or the top side
/// can keep `l7`. The round is made on the bottom side in each, where it was picked. (On the slanted right side it is
/// 0.0007 mm³ off this volume.)
#[test]
fn a_round_of_0_69_0_on_a_merged_side_is_made_again_when_the_side_is_named_after_another_line() {
    let (low, high) = (json!({"sketch": "S", "point": "l1.start", "to": [46, -43.95]}), json!({"sketch": "S", "point": "l5.end", "to": [46, 24.5]}));
    for off in ["38e-9", "1e-6", "1e-5", "both"] {
        for (moved, area, edge) in [(vec![&low, &high], 91.0 * 68.45, 91.0), (vec![&low], 90.5 * 68.45, 91.0), (vec![&high], 90.5 * 68.45, 90.0)] {
            let file = format!("src/tests/fixtures/merged-side-round-{off}-0.69.0.sc");
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file)}));
            for to in &moved {
                run(&mut s, "sketch.move_point", (*to).clone());
            }
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{off}, {moved:?}: {:?}", s.model.results);
            holds(&mut s, &format!("{off}, {moved:?}"), &[("Body1", area * 6.0 - (1.0 - PI / 4.0) * edge, 7)]);
        }
    }
}

/// A block of 160 by 130 by 20 with a pocket of 40 by `H` = 43.95, 6 deep, and an Offset Face of 1 on the pocket's
/// bottom side, as `merged-side-offset-0.70.0.sc` was made. That side is three lines whose joints, at x = ±20/3,
/// are 3.8e-8 off straight. An `H` of 43.45 turns the right line only, which parts the side at x = 20/3.
fn pocket_with_a_merged_side(s: &mut Session, picked_x: f64) {
    let x = 20.0 / 3.0;
    let (low, high) = ([5.0 + 38e-9, 5.0 - 38e-9], 48.95 - 38e-9);
    let outline = json!([[20, 5], [x, low[0]], [-x, low[1]], [-20, 5], [-20, 48.95], [-x, high], [x, high], [20, 48.95]]);
    for (command, params) in [
        ("parameters.add", json!({"name": "H", "expression": "43.95 mm"})),
        ("solid.box", json!({"length": 160, "width": 130, "height": 20, "corner": [-80, -30, 0], "name": "Block"})),
        ("sketch.create", json!({"plane": "XY", "name": "Outline"})),
        ("sketch.line", json!({"points": outline, "closed": true})),
        ("sketch.line", json!({"points": [[x, low[0]], [x, high]]})),
        ("sketch.line", json!({"points": [[-x, low[1]], [-x, high]]})),
        ("sketch.dimension", json!({"entities": ["l8"], "value": "H"})),
        ("solid.extrude", json!({"profiles": "all", "distance": 6, "operation": "cut", "name": "Pocket"})),
        ("solid.offset_face", json!({"faces": [[picked_x, 5, 3]], "distance": 1})),
    ] {
        run(s, command, params);
    }
}

/// The volume of the only body, and what the features warn of. None may fail.
#[track_caller]
fn volume_and_warnings(s: &mut Session) -> (f64, Vec<String>) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let warnings = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
    (run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap(), warnings)
}

/// Whether all that is said is that the other piece of the parted side is gone. The right piece's plane, 1 up and rising
/// by 0.25 over 13.33 mm, meets the pocket's left wall at y = 6 - 0.5 = 5.5, so it covers the left piece, 26.67 mm by 6,
/// whole. The left piece's plane meets the right wall at y = 6, above the right piece's 5.25, and covers that one.
fn only_the_other_piece_is_gone(warnings: &[String], right_moved: bool) -> bool {
    let place = if right_moved { "near (-20, 5.5, 3)" } else { "near (20, 6, 3)" };
    matches!(warnings, [told] if told.starts_with("The move used up face ") && told.contains(": nothing of it is left") && told.ends_with(place))
}

/// #35622: `merged-side-offset-0.70.0.sc`, saved by SolidCraft 0.70.0, is [`pocket_with_a_merged_side`] picked at
/// x = 12. 0.70.0 named the side after its middle line (`F3:side:l2`), which the parted side's left piece is drawn
/// on. The Offset Face stays on the right piece, where it was picked, with the volume 0.70.0 gives.
///
/// Test change: once the side parts, a whole neighbouring face disappears under the moved one, and the user is told;
/// main says nothing. The notice is held to that piece's place, the volume as before.
#[test]
fn a_pick_saved_by_0_70_0_on_a_merged_side_stays_on_its_piece_once_the_side_parts() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/merged-side-offset-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.doc.features.last().unwrap().face_names, ["F3:side:l2"]);
    for (height, want) in [("43.95 mm", 405692.0), ("43.45 mm", 405672.042), ("43.95 mm", 405692.0)] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": height}));
        let (volume, warnings) = volume_and_warnings(&mut s);
        let told = if height == "43.45 mm" { only_the_other_piece_is_gone(&warnings, true) } else { warnings.is_empty() };
        assert!((volume - want).abs() < 2e-3 && told, "{height}: {volume} against {want}, {warnings:?}");
    }
}

/// #35622: a round on that design's merged side, picked at x = 12. The saved name is of a line that ends up in the
/// parted side's left piece, which is not where the round was picked: it is lost, and not made on the left piece
/// unsaid. The pocket is left without it, `160 * 130 * 20 - 6 * 40 * 43.95 + 6 * 0.5 * 20 / 3`.
#[test]
fn a_round_on_a_merged_side_of_0_70_0_is_not_made_on_the_other_piece_once_the_side_parts() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/merged-side-offset-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    run(&mut s, "timeline.delete", json!({"feature": 4}));
    run(&mut s, "solid.fillet", json!({"edges": [[12, 5, 0]], "radius": 1, "tangent_chain": false}));
    let (volume, warnings) = volume_and_warnings(&mut s);
    assert!((volume - 405443.416).abs() < 2e-3 && warnings.is_empty(), "{volume}, {warnings:?}");
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "43.45 mm"}));
    let error = s.model.results.last().unwrap().error.clone().unwrap_or_default();
    let volume = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(error.contains("no longer exists as it was picked") && (volume - 405472.0).abs() < 2e-3, "{volume}, {error}");
}

/// #35622: `merged-side-shared-wall-0.70.0.sc`, saved by SolidCraft 0.70.0, is the left half of a house drawn with a
/// line up its middle, with an Offset Face of 1 on the wall made from that line, picked 5 above the floor. With both
/// halves extruded that wall is gone. The line ends in the middle of the floor, two lines in one side, which is not
/// what was picked: the wall is lost, and the floor is not moved in its place.
#[test]
fn a_pick_on_a_wall_of_0_70_0_that_is_gone_is_not_made_on_the_side_its_line_ends_at() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/merged-side-shared-wall-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.doc.features.last().unwrap().face_names, ["F2:side:l7"]);
    let (volume, warnings) = volume_and_warnings(&mut s);
    assert!((volume - 5302.5).abs() < 2e-3 && warnings.is_empty(), "{volume}, {warnings:?}");
    run(&mut s, "timeline.edit", json!({"feature": "E", "set": {"profiles": "all"}}));
    let error = s.model.results.last().unwrap().error.clone().unwrap_or_default();
    let volume = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(error.contains("no longer exists as it was picked") && (volume - 10000.0).abs() < 2e-3, "{volume}, {error}");
}

/// #35622: drawn in this version, the merged side answers to each of its lines exactly, and a pick on it keeps the
/// name of the line under it, for the face and for its edge. Once the side parts, each stays on the piece it was
/// picked on: the right one 405672.042, as above, the left one 405702.
///
/// Test change: the moved piece covers the other one, a whole neighbouring face that disappears, and the user is told;
/// main says nothing. The notice is held to the place where that piece was, the volumes as before.
#[test]
fn a_new_pick_on_a_merged_side_stays_on_its_piece_once_the_side_parts() {
    // The joint of l1 and l2 is at x = 20/3. A pick 0.1 mm beside it is on the nearer line, and one on a joint on l2, the
    // line at the side's middle.
    let (right, left) = (405672.042, 405702.0);
    let picks = [(12.0, "F3:side:l1", right), (-12.0, "F3:side:l3", left), (6.767, "F3:side:l1", right), (6.567, "F3:side:l2", left)];
    let joints = [(20.0 / 3.0, "F3:side:l2", left), (-20.0 / 3.0, "F3:side:l2", left)];
    for (x, line, want) in picks.into_iter().chain(joints) {
        let mut s = Session::default();
        pocket_with_a_merged_side(&mut s, x);
        let offset = s.doc.features.last().unwrap();
        assert_eq!(offset.face_names, [line], "picked at {x}");
        let before = s.model.state_before(offset.id);
        let called = |name| solidcraft_doc::naming::face_called(&before.bodies[0], name);
        assert!(called(line).is_some() && called(line) == called("F3:side:l1"), "picked at {x}");
        let edge = solidcraft_doc::edge_names_for(&before, &None, &[solidcraft_values::Vec3::new(x, 5.0, 0.0)]);
        assert!(edge.len() == 1 && edge[0].split('|').any(|side| side == line), "edge at {x}: {edge:?}");
        let (volume, warnings) = volume_and_warnings(&mut s);
        assert!((volume - 405692.0).abs() < 2e-3 && warnings.is_empty(), "picked at {x}: {volume}, {warnings:?}");
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "43.45 mm"}));
        let (volume, warnings) = volume_and_warnings(&mut s);
        let told = only_the_other_piece_is_gone(&warnings, want < left);
        assert!((volume - want).abs() < 2e-3 && told, "picked at {x}: {volume} against {want}, {warnings:?}");
    }
    // A round of 1 mm takes 1 - pi/4 mm2 of the edge's 40 mm once, though its two picks are saved as l1 and l3; once the
    // side parts, of the left piece's 80/3 mm, or with both picks of the right piece's 13.336 mm as well. With the left
    // one alone the right piece's edge, a hair off straight to it, stays sharp, and the round says so.
    for (picks, want, sharp) in [(json!([[-12, 5, 0]]), 405466.277, 1), (json!([[12, 5, 0], [-12, 5, 0]]), 405463.415, 0)] {
        let mut s = Session::default();
        pocket_with_a_merged_side(&mut s, 12.0);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "solid.fillet", json!({"edges": picks, "radius": 1, "tangent_chain": false}));
        let (volume, warnings) = volume_and_warnings(&mut s);
        assert!((volume - 405443.416).abs() < 2e-3 && warnings.is_empty(), "{picks}: {volume}, {warnings:?}");
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "43.45 mm"}));
        let (volume, warnings) = volume_and_warnings(&mut s);
        assert!((volume - want).abs() < 5e-3 && warnings.len() == sharp, "{picks}: {volume} against {want}, {warnings:?}");
        assert!(warnings.iter().all(|told| told.contains("is still sharp because tangent_chain: false")), "{picks}: {warnings:?}");
    }
}

/// #35622: a 90 x 68 x 6 plate with its long side drawn as two lines that meet at x = 10, 3.8e-8 mm off straight, from
/// the left or from the right. A pick on the joint is on the line at the side's middle, the left one. So is one on the
/// plate made twice as large from its left corner, where x = 30 is over the right line of the sketch but on the left
/// piece: a resized side is not named by its lines. Once the right corner moves up by 3, which parts
/// the side: `6 * (90 * 68 - 35 * 3 / 2)` = 36405, and Offset Face by 1 on the left piece adds `6 * (55 - 35 / 6)`, as
/// the sloped side meets the moved one at x = 10 - 35 / 3; on the plate of twice the size `12 * (110 - 35 / 6)`.
#[test]
fn a_pick_on_the_joint_or_on_a_scaled_merged_side_is_on_its_middle_line_drawn_either_way() {
    let (joint, plate) = (-44.000000038, 36405.0);
    let scaled = json!({"bodies": ["Body1"], "factor": 2, "origin": [-45, -44, 0]});
    let steps = [(10, None, 1.0), (30, Some(("solid.scale", scaled)), 2.0)];
    let from_left = [[-45.0, -44.0], [10.0, joint], [45.0, -44.0], [45.0, 24.0], [10.0, 24.0], [-45.0, 24.0]];
    let from_right = [[-45.0, 24.0], [10.0, 24.0], [45.0, 24.0], [45.0, -44.0], [10.0, joint], [-45.0, -44.0]];
    for (outline, line, corner) in [(from_left, "F2:side:l1", "l2.end"), (from_right, "F2:side:l5", "l3.end")] {
        for (x, step, size) in &steps {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
            run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
            run(&mut s, "sketch.line", json!({"points": [[10, joint], [10, 24]]}));
            run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 6}));
            if let Some((command, params)) = step {
                run(&mut s, command, params.clone());
            }
            run(&mut s, "solid.offset_face", json!({"faces": [[x, -44, 3]], "distance": 1}));
            let names = &s.doc.features.last().unwrap().face_names;
            assert!(names.len() == 1 && names[0].starts_with(line), "at {x}: {names:?} against {line}");
            run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": corner, "to": [45, -41]}));
            let (volume, warnings) = volume_and_warnings(&mut s);
            let want = plate * size * size * size + 6.0 * size * (55.0 * size - 35.0 / 6.0);
            assert!((volume - want).abs() < 2e-3 && warnings.is_empty(), "{line}, at {x}: {volume} against {want}, {warnings:?}");
        }
    }
}

/// #35622: the same plate with that side drawn as more lines, and then its left corner moved up by 3.
/// - Four lines that meet at x = 25, -5 and -30: a pick on the joint at -30 is on the line from there to -5, drawn from
///   the left or from the right, and not on the short one, which parts from the side and leaves
///   `6 * (90 * 68 - 15 * 3 / 2)` = 36585. Offset Face by 1 on the 75 mm left adds `6 * (75 + 70) / 2` = 435.
/// - Three lines that meet at x = 30 and 0, the first of them exactly on the side: a pick at -20 is on the third all the
///   same. `6 * (90 * 68 - 45 * 3 / 2)` = 36315 is left, and Offset Face by 1 on the sloped piece, `h = sqrt(1 + 1 / 225)`
///   down, adds `6 * (45 * h - 7.5 * h * h)`.
#[test]
fn a_pick_on_a_side_merged_from_three_or_four_lines_stays_on_its_piece_once_the_side_parts() {
    let h = (1.0_f64 + 1.0 / 225.0).sqrt();
    let four = [(25.0, 3.8e-8), (-5.0, -3.8e-8), (-30.0, 3.8e-8)];
    let three = [(30.0, 0.0), (0.0, 3.8e-8)];
    for (joints, from_left, x, line, corner, want) in [
        (&four[..], false, -30.0, "F2:side:l3", "l4.end", 37020.0),
        (&four[..], true, -30.0, "F2:side:l7", "l5.end", 37020.0),
        (&three[..], false, -20.0, "F2:side:l3", "l3.end", 36315.0 + 6.0 * (45.0 * h - 7.5 * h * h)),
    ] {
        let mut outline = vec![[45.0, -44.0]];
        outline.extend(joints.iter().map(|(x, off)| [*x, -44.0 - off]));
        outline.extend([[-45.0, -44.0], [-45.0, 24.0]]);
        outline.extend(joints.iter().rev().map(|(x, _)| [*x, 24.0]));
        outline.push([45.0, 24.0]);
        if from_left {
            outline.reverse();
        }
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        for (x, off) in joints {
            run(&mut s, "sketch.line", json!({"points": [[*x, -44.0 - off], [*x, 24.0]]}));
        }
        run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 6}));
        run(&mut s, "solid.offset_face", json!({"faces": [[x, -44, 3]], "distance": 1}));
        assert_eq!(s.doc.features.last().unwrap().face_names, [line], "from left {from_left}");
        run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": corner, "to": [-45, -41]}));
        let (volume, warnings) = volume_and_warnings(&mut s);
        assert!((volume - want).abs() < 2e-3 && warnings.is_empty(), "{line}, from left {from_left}: {volume} against {want}, {warnings:?}");
    }
}

/// #35622: the same plate with that side drawn as two lines that meet at x = 10, picked at x = 40 as drawn and after
/// the design was saved and opened. Once a corner moves up by 3, the Offset Face is on the piece it is on in a plate drawn
/// so from the start: extruded (`36405 + 6 * (35 h - 35 h * h / 6)`, `h = sqrt(1 + 9 / 1225)`), then joined to a block as
/// the block's tool, or drafted by 5 degrees, which leans the side off its lines; and turned by 90 degrees, where the side
/// is not named by its lines. On the plate joined to its mirror image, a pick at x = 90 is on the image's piece.
#[test]
fn a_pick_on_a_merged_side_of_an_opened_joined_drafted_turned_or_mirrored_plate_stays_on_its_piece() {
    let joint = -44.000000038;
    let built = |ends: [f64; 2], kind: &str, opened: bool| {
        let mut s = Session::default();
        if kind == "joined" {
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [-10, 20, -5], "operation": "new"}));
        }
        let outline = json!([[45, ends[0]], [10, joint], [-45, ends[1]], [-45, 24], [10, 24], [45, 24]]);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[10, joint], [10, 24]]}));
        if kind == "turned" {
            run(&mut s, "solid.revolve", json!({"profiles": "all", "axis": {"origin": [0, 100, 0], "dir": [1, 0, 0]}, "angle": 90}));
        } else {
            let taper = if kind == "drafted" { 5 } else { 0 };
            run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 6, "taper": taper, "operation": "new"}));
        }
        if kind == "joined" {
            run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Body2"], "operation": "join"}));
        }
        if kind == "mirrored" {
            let plane = json!({"origin": [45, 0, 0], "normal": [1, 0, 0]});
            run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": plane, "combine": true}));
        }
        if opened {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("plate.sc");
            run(&mut s, "file.save", json!({"path": path}));
            s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
        }
        let slope = (joint - ends[0]) / 35.0;
        let y = ends[0] + 5.0 * slope;
        let turned = (100.0 - y) * 0.5_f64.sqrt();
        let at = match kind {
            "turned" => [40.0, 100.0 - turned, turned],
            "drafted" => [40.0, y - 3.0 * 0.08748866352592401 * (1.0 + slope * slope).sqrt(), 3.0],
            "mirrored" => [90.0, joint, 3.0],
            _ => [40.0, y, 3.0],
        };
        run(&mut s, "solid.offset_face", json!({"faces": [at], "distance": 1}));
        s
    };
    let h = (1.0 + 9.0 / 1225.0_f64).sqrt();
    let extruded = 36405.0 + 6.0 * (35.0 * h - 35.0 * h * h / 6.0);
    for (kind, corner, ends) in [
        ("extruded", "l1.start", [-41.0, -44.0]),
        ("joined", "l1.start", [-41.0, -44.0]),
        ("drafted", "l1.start", [-41.0, -44.0]),
        ("mirrored", "l1.start", [-41.0, -44.0]),
        ("turned", "l2.end", [-44.0, -41.0]),
    ] {
        let (want, _) = volume_and_warnings(&mut built(ends, kind, false));
        assert!(kind != "extruded" || (want - extruded).abs() < 2e-3, "{want} against {extruded}");
        for opened in [false, true] {
            let mut s = built([-44.0, -44.0], kind, opened);
            let to = if kind == "turned" { [-45, -41] } else { [45, -41] };
            run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": corner, "to": to}));
            let (volume, warnings) = volume_and_warnings(&mut s);
            assert!(rel(volume, want) < 1e-7 && warnings.is_empty(), "{kind}, opened {opened}: {volume} against {want}, {warnings:?}");
        }
    }
}

/// The plate of 90 x 68 x 6 with its long side drawn as two lines that meet at x = 10, 3.8e-8 mm off straight, and
/// its right corner at `y`; then `steps`.
fn plate_with_a_merged_side(y: f64, steps: &[(&str, Value)]) -> Session {
    let joint = -44.000000038;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let outline = json!([[45, y], [10, joint], [-45, -44], [-45, 24], [10, 24], [45, 24]]);
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[10, joint], [10, 24]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": "all", "distance": 6, "operation": "new"}));
    for (command, params) in steps {
        run(&mut s, command, params.clone());
    }
    s
}

/// The volume, area and centre of each body, in order.
fn measured(s: &mut Session) -> Vec<[f64; 5]> {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let bodies = run(s, "inspect.measure", json!({}))["bodies"].clone();
    let number = |v: &Value| v.as_f64().unwrap_or(0.0);
    let of = |b: &Value| {
        let at = &b["center_of_mass"];
        [number(&b["volume_mm3"]), number(&b["area_mm2"]), number(&at[0]), number(&at[1]), number(&at[2])]
    };
    bodies.as_array().unwrap().iter().map(of).collect()
}

/// #35622: that plate moved, copied, turned, mirrored or patterned, and that side then picked right and left of the
/// joint, for an Offset Face and for a round. Once a corner moves up by 3, which parts the side, all is as in a plate
/// drawn so from the start: the pick stays on its piece, also when the design was saved and opened before the change.
#[test]
fn a_pick_on_a_merged_side_of_a_moved_copied_mirrored_or_patterned_plate_stays_on_its_piece() {
    let body = json!(["Body1"]);
    let mirror = json!({"bodies": body, "plane": {"origin": [0, 120, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}});
    let circle = json!({"bodies": body, "axis": {"origin": [150, 0, 0], "dir": [0, 0, 1]}, "count": 2, "angle": "180 deg"});
    type Place = fn([f64; 3]) -> [f64; 3];
    let cases: [(&str, Value, Place); 5] = [
        ("solid.move", json!({"bodies": body, "translate": [7, 90, 3]}), |[x, y, z]| [x + 7.0, y + 90.0, z + 3.0]),
        ("solid.move", json!({"bodies": body, "translate": [0, 90, 0], "copy": true}), |[x, y, z]| [x, y + 90.0, z]),
        ("solid.mirror", mirror, |[x, y, z]| [x, 240.0 - y, z]),
        ("solid.pattern.rectangular", json!({"bodies": body, "dir1": [0, 1, 0], "count1": 3, "spacing1": 90}), |[x, y, z]| [x, y + 180.0, z]),
        ("solid.pattern.circular", circle, |[x, y, z]| [300.0 - x, -y, z]),
    ];
    for (command, params, place) in cases {
        for x in [40.0, -20.0] {
            let picked = |y: f64| {
                let on = if x > 10.0 { -44.0 + (y + 44.0) * (x - 10.0) / 35.0 } else { -44.0 };
                let offset = ("solid.offset_face", json!({"faces": [place([x, on, 3.0])], "distance": 1}));
                let round = ("solid.fillet", json!({"edges": [place([x, on, 6.0])], "radius": 1, "tangent_chain": false}));
                [offset, round].map(|pick| plate_with_a_merged_side(y, &[(command, params.clone()), pick]))
            };
            for (mut s, mut drawn_so) in picked(-44.0).into_iter().zip(picked(-41.0)) {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("plate.sc");
                run(&mut s, "file.save", json!({"path": path}));
                let mut opened = Session::default();
                run(&mut opened, "doc.open", json!({"path": path}));
                let want = measured(&mut drawn_so);
                for s in [&mut s, &mut opened] {
                    run(s, "sketch.move_point", json!({"sketch": "S", "point": "l1.start", "to": [45, -41]}));
                    let got = measured(s);
                    let same = got.len() == want.len() && got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-3);
                    assert!(same, "{command} {params}, picked at {x}: {got:?} against {want:?}");
                }
            }
        }
    }
}

/// #35622: that plate joined to its mirror image or to a copy 30 further right, and that side then picked at x = 30, where
/// its right piece and the copy's left piece lie on each other. A corner moves up by 3. When that takes the plate's right
/// piece away from there, the pick stays on the copy's. The mirror image's pieces have the plate's own names, so there it
/// comes with a note to check it; the pieces of the pattern's copy have names of their own, and nothing is to check.
/// Offset Face by 1 then adds `6 * 90` to the mirrored plate's `6 * 90 * 68` = 36720. To the patterned one's
/// `6 * 120 * 68 - 6 * 35 * 3 / 2` = 48645 it adds `6 * (85 + 85 - 35 / 3) / 2`, as the side ends at a sloped one at
/// x = 40. A plane midway to y = 0 stays at y = -22.
/// When the left corner moves up, the pick stays on the plate's right piece, 35 long, beside a notch of `6 * 60 / 11`
/// that the two sloped sides leave. Nothing is to check then.
#[test]
fn a_pick_where_two_pieces_of_a_merged_side_lie_on_each_other_stays_on_the_one_that_is_left() {
    let body = json!(["Body1"]);
    let mirror = ("solid.mirror", json!({"bodies": body, "plane": "YZ", "combine": true}));
    let pattern = ("solid.pattern.rectangular", json!({"bodies": body, "dir1": [1, 0, 0], "count1": 2, "spacing1": 30, "join": true}));
    let offset = vec![("solid.offset_face", json!({"faces": [[30, -44, 3]], "distance": 1}))];
    let middle = json!({"a": {"face": [30, -44, 3]}, "b": "XZ", "name": "Middle"});
    let disc = vec![
        ("construct.plane.midplane", middle),
        ("sketch.create", json!({"plane": "Middle", "name": "T"})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 1})),
        ("solid.extrude", json!({"sketch": "T", "profiles": "all", "distance": 2, "operation": "new"})),
    ];
    let (right, left) = (("l1.start", [45, -41]), ("l2.end", [-45, -41]));
    let notched = 36720.0 - 6.0 * 60.0 / 11.0;
    let sloped = 48645.0 + 6.0 * (85.0 + 85.0 - 35.0 / 3.0) / 2.0;
    for (copy, steps, (corner, to), volume, disc_at, noted) in [
        (&mirror, &offset, right, 37260.0, None, true),
        (&mirror, &offset, left, notched + 6.0 * (35.0 + 50.0 / 3.0) / 2.0, None, false),
        (&pattern, &offset, right, sloped, None, false),
        (&mirror, &disc, right, 36720.0, Some(-21.0), true),
        (&mirror, &disc, left, notched, Some(-21.0), false),
    ] {
        for saved in [false, true] {
            let mut s = plate_with_a_merged_side(-44.0, &[&[copy.clone()][..], steps].concat());
            if saved {
                let dir = tempfile::tempdir().unwrap();
                let path = dir.path().join("plate.sc");
                run(&mut s, "file.save", json!({"path": path}));
                s = Session::default();
                run(&mut s, "doc.open", json!({"path": path}));
            }
            run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": corner, "to": to}));
            let (bodies, (_, warnings)) = (measured(&mut s), volume_and_warnings(&mut s));
            let when = format!("{}, {corner} moved, saved {saved}: {bodies:?}, {warnings:?}", copy.0);
            assert!((bodies[0][0] - volume).abs() < 1e-3, "{volume} wanted, {when}");
            assert_eq!(bodies.get(1).map(|disc| (disc[3] * 1e6).round() / 1e6), disc_at, "{when}");
            let check = "face `F2:side:l1` was found by geometry, not exact history; check it";
            assert_eq!(warnings, if noted { vec![check.to_string()] } else { Vec::new() }, "{when}");
        }
    }
}

/// #35622: that side of the plate picked right of the joint for something other than a change to the body: a plane midway
/// to the far side, a turn about its edge, the plate's outline projected into a sketch, a joint, and the length of its edge
/// in a drawing. Once the corner moves up by 3, each is where it is in a plate drawn so from the start: on the sloped
/// piece, `sqrt(35 * 35 + 3 * 3)` = 35.128 long. Each was put on the other piece, 55 long, without a word.
#[test]
fn a_plane_a_projection_a_joint_and_a_dimension_on_a_merged_side_stay_on_the_piece_picked() {
    let built = |y: f64, kind: &str| {
        let on = |z: f64| json!([40.0, -44.0 + (y + 44.0) * 30.0 / 35.0, z]);
        let round = |plane: &str| {
            [
                ("sketch.create", json!({"plane": plane, "name": "T"})),
                ("sketch.circle.center", json!({"center": [0, 0], "radius": 1})),
                ("solid.extrude", json!({"sketch": "T", "profiles": "all", "distance": 2, "operation": "new"})),
            ]
        };
        let project =
            |plane: &str, pick: Value| [("sketch.create", json!({"plane": plane, "name": "T"})), ("sketch.project", json!({"refs": [pick]}))];
        let steps = match kind {
            "plane" => {
                let between = json!({"a": {"face": on(3.0)}, "b": {"face": [40, 24, 3]}, "name": "Middle"});
                [vec![("construct.plane.midplane", between)], round("Middle").to_vec()].concat()
            }
            "turn" => vec![
                ("sketch.create", json!({"plane": "XY", "name": "T"})),
                ("sketch.circle.center", json!({"center": [0, -120], "radius": 3})),
                ("solid.revolve", json!({"sketch": "T", "profiles": "all", "axis": {"edge": on(0.0)}, "angle": 90, "operation": "new"})),
            ],
            "projected face" => {
                let extrude = json!({"sketch": "T", "profiles": "all", "distance": 2, "operation": "new"});
                [project("XZ", json!({"face": on(3.0)})).to_vec(), vec![("solid.extrude", extrude)]].concat()
            }
            "projected edge" => {
                let extrude = json!({"sketch": "T", "curves": ["l1"], "distance": 5});
                [project("XY", json!({"edge": on(0.0)})).to_vec(), vec![("sketch.finish", json!({})), ("surface.extrude", extrude)]].concat()
            }
            "joint" => vec![
                ("component.create", json!({"name": "G", "activate": true, "grounded": false})),
                ("solid.box", json!({"length": 4, "width": 5, "height": 6, "corner": [0, -190, 0], "operation": "new"})),
                ("component.activate", json!({"component": "root"})),
                ("joint.create", json!({"type": "rigid", "a": {"face": on(3.0)}, "b": {"face": [2, -187.5, 6]}, "name": "J"})),
            ],
            _ => vec![
                ("drawing.create", json!({})),
                ("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "1:1"})),
                ("drawing.dimension.add", json!({"view": "Top", "kind": {"length": {"edge": on(6.0)}}})),
            ],
        };
        plate_with_a_merged_side(y, &steps)
    };
    for kind in ["plane", "turn", "projected face", "projected edge", "joint", "dimension"] {
        let (mut s, mut drawn_so) = (built(-44.0, kind), built(-41.0, kind));
        run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": "l1.start", "to": [45, -41]}));
        let (got, want) = (measured(&mut s), measured(&mut drawn_so));
        let same = got.len() == want.len() && got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-3);
        assert!(same, "{kind}: {got:?} against {want:?}");
        if kind == "dimension" {
            for s in [&mut s, &mut drawn_so] {
                run(s, "drawing.update", json!({}));
                let dimension = run(s, "drawing.status", json!({}))["dimensions"][0].clone();
                let text = run(s, "drawing.scene", json!({"sheet": "Sheet 1"})).to_string();
                assert!(dimension["status"] == "ok" && text.contains("\"35.13\""), "{dimension}: {text}");
            }
        }
    }
}

/// #35622: Press Pull by 2 on that side, picked right and left of the joint at x = 10 in a plate just drawn, in one saved
/// and opened before the pick, and in one saved and opened after it. Once the corner at the other end moves up by 3, the
/// pull adds `12` times the length of the piece picked. When the piece picked slopes itself, the pull asks for a new pick,
/// as no line ran exactly along the side it was put on.
///
/// Test change: a gap thinner than the model's resolution was closed where the lines are a hair off straight, and that
/// must not happen in silence. Exactly that notice is allowed, the volume as before.
#[test]
fn a_pull_on_a_merged_side_stays_on_the_piece_picked() {
    let joint = -44.000000038;
    let reopened = |s: &mut Session| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plate.sc");
        run(s, "file.save", json!({"path": path}));
        *s = Session::default();
        run(s, "doc.open", json!({"path": path}));
    };
    for (saved, x, corner, ends) in ["never", "before", "after"].into_iter().flat_map(|saved| {
        [(30.0, "l1.start", [-44.0, -41.0]), (-30.0, "l1.start", [-44.0, -41.0]), (30.0, "l2.end", [-41.0, -44.0]), (-30.0, "l2.end", [-41.0, -44.0])]
            .map(|(x, corner, ends)| (saved, x, corner, ends))
    }) {
        let [left, right] = ends;
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let outline = json!([[45, -44], [10, joint], [-45, -44], [-45, 24], [10, 24], [45, 24]]);
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[10, joint], [10, 24]]}));
        run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 6}));
        if saved == "before" {
            reopened(&mut s);
        }
        run(&mut s, "solid.press_pull", json!({"face": [x, -44, 3], "distance": 2}));
        if saved == "after" {
            reopened(&mut s);
        }
        let to = if corner == "l1.start" { [45.0, right] } else { [-45.0, left] };
        run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": corner, "to": to}));
        let when = format!("saved {saved}, picked at {x}, {corner} moved");
        if (x > 0.0) == (corner == "l1.start") {
            let errors: Vec<&String> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
            assert!(errors.iter().any(|error| error.contains("no longer exists as it was picked; reselect it")), "{when}: {errors:?}");
            continue;
        }
        let (length, sloped) = if x > 0.0 { (35.0, 55.0) } else { (55.0, 35.0) };
        let (volume, warnings) = volume_and_warnings(&mut s);
        let wanted = 6.0 * (90.0 * 68.0 - 3.0 * sloped / 2.0) + 12.0 * length;
        let told = warnings.iter().all(|told| told.starts_with("a gap thinner than the model's resolution was closed"));
        assert!((volume - wanted).abs() < 2e-3 && told, "{when}: {volume}, {warnings:?}");
    }
}

/// #35622: a 90 x 68 x 6 plate with its long side drawn as three lines that meet at x = 20 and x = -15, 3.8e-8 and
/// 3e-8 mm off straight, and a slot 4 wide and 6 deep in it at x = 20. An extrusion of the face left of the slot by 4,
/// picked on the middle line, stays on that line's piece (-15 to 18, `4 * 6 * 33` = 792) once the left corner moves up by
/// 3, which parts the side at x = -15, and does not take in the piece right of the slot. A sheet of the face, picked on
/// the left line, is `6 * 63` before the right corner moves up, which ends the straight side at x = 20, in the slot, and
/// after it, when the side is one piece again.
#[test]
fn a_face_beside_a_slot_in_a_side_merged_from_three_lines_stays_the_piece_picked() {
    let plate = |s: &mut Session| {
        let (right, left) = (-44.000000038, -43.99999997);
        run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let outline = json!([[45, -44], [20, right], [-15, left], [-45, -44], [-45, 24], [-15, 24], [20, 24], [45, 24]]);
        run(s, "sketch.line", json!({"points": outline, "closed": true}));
        run(s, "sketch.line", json!({"points": [[20, right], [20, 24]]}));
        run(s, "sketch.line", json!({"points": [[-15, left], [-15, 24]]}));
        run(s, "solid.extrude", json!({"profiles": "all", "distance": 6}));
        run(s, "solid.box", json!({"length": 4, "width": 12, "height": 20, "corner": [18, -50, -5], "operation": "cut"}));
    };
    let second = |s: &mut Session, what: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
        run(s, "inspect.measure", json!({}))["bodies"][1][what].as_f64().unwrap()
    };
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "solid.extrude", json!({"face": [0, -44, 3], "distance": 4, "operation": "new"}));
    assert!((second(&mut s, "volume_mm3") - 24.0 * 63.0).abs() < 1e-3);
    run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": "l3.end", "to": [-45, -41]}));
    let volume = second(&mut s, "volume_mm3");
    assert!((volume - 792.0).abs() < 1e-3, "{volume}");

    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "surface.offset", json!({"faces": [[-30, -44, 3]], "distance": 0}));
    assert!((second(&mut s, "area_mm2") - 6.0 * 63.0).abs() < 1e-3);
    run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": "l1.start", "to": [45, -41]}));
    let area = second(&mut s, "area_mm2");
    assert!((area - 6.0 * 63.0).abs() < 1e-3, "{area}");
}

/// #35622: the plate of two lines that meet at x = 10, 3.8e-8 mm off straight, also mirrored at its left side or at the
/// YZ plane and joined to its copy. No line runs along its long side exactly, and a change to the sketch can part the
/// side: an attached sketch and a print face are refused, as before, and a sketch with a fixed plane is not. A pull on the left line of the
/// plate joined at YZ, where the copy's side runs on in it, is lost once the left corner moves, and not made on what is
/// left of the side.
#[test]
fn a_sketch_on_a_merged_side_no_line_runs_exactly_along_is_refused_unless_fixed() {
    let joint = -44.000000038;
    let plate = |mirrored: Option<serde_json::Value>| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let outline = json!([[45, -44], [10, joint], [-45, -44], [-45, 24], [10, 24], [45, 24]]);
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[10, joint], [10, 24]]}));
        run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 6}));
        if let Some(plane) = mirrored {
            run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": plane, "combine": true}));
        }
        s
    };
    for mirrored in [None, Some(json!({"origin": [-45, 0, 0], "normal": [1, 0, 0]})), Some(json!("YZ"))] {
        let mut s = plate(mirrored.clone());
        for x in [30.0, -30.0] {
            let refused = s.execute("sketch.create", &json!({"plane": {"face": [x, -44, 3]}})).unwrap_err().to_string();
            assert!(refused.contains("can't keep an attachment"), "{mirrored:?}, picked at {x}: {refused}");
        }
        let refused = s.execute("body.print_face", &json!({"body": "Body1", "point": [30, -44, 3]})).unwrap_err().to_string();
        assert!(refused.contains("can't be the print face"), "{mirrored:?}: {refused}");
        run(&mut s, "sketch.create", json!({"plane": {"face": [30, -44, 3], "fixed": true}}));
    }
    let mut s = plate(Some(json!("YZ")));
    run(&mut s, "solid.extrude", json!({"face": [-30, -44, 3], "distance": 4, "operation": "new"}));
    run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": "l2.end", "to": [-45, -41]}));
    assert!(s.model.results.iter().any(|r| r.error.as_ref().is_some_and(|e| e.contains("no longer exists"))), "{:?}", s.model.results);
}

/// #35622: that side drawn as three lines, the right one exactly along it, the others 4e-8 mm off it where they meet at
/// x = -15. A sketch on it is accepted, as before. Its left corner moves up by 3, which parts the side there and leaves
/// two lines that meet a hair off straight, none exactly along what is left. A sketch picked on the left line goes with
/// that line's piece. One picked on the right line is lost, as before, and so is one on the left line where a box or the
/// mirrored copy runs on in the side: the line picked is not known there, and the sketch is not put on what is left.
#[test]
fn a_sketch_on_a_side_whose_lines_a_change_leaves_off_straight_is_not_put_on_another_piece() {
    let on_the_box = ("solid.box", json!({"length": 20, "width": 10, "height": 6, "corner": [45, -44, 0], "operation": "join"}));
    let mirrored = ("solid.mirror", json!({"bodies": ["Body1"], "plane": {"origin": [-45, 0, 0], "normal": [1, 0, 0]}, "combine": true}));
    for (joined, x, kept) in [(None, -30.0, true), (None, 30.0, false), (Some(on_the_box), -30.0, false), (Some(mirrored), -30.0, false)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let left = -43.99999996;
        let outline = json!([[45, -44], [10, -44], [-15, left], [-45, -44], [-45, 24], [-15, 24], [10, 24], [45, 24]]);
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[10, -44], [10, 24]]}));
        run(&mut s, "sketch.line", json!({"points": [[-15, left], [-15, 24]]}));
        run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 6}));
        if let Some((command, params)) = &joined {
            run(&mut s, command, params.clone());
        }
        run(&mut s, "sketch.create", json!({"plane": {"face": [x, -44, 3]}, "name": "T"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "T", "profiles": "all", "distance": 2, "operation": "new"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{joined:?}, picked at {x}: {:?}", s.model.results);
        run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": "l3.end", "to": [-45, -41]}));
        let lost = s.model.results.iter().any(|r| r.error.as_ref().is_some_and(|e| e.contains("history is not exact")));
        assert_eq!(lost, !kept, "{joined:?}, picked at {x}: {:?}", s.model.results);
        if kept {
            let pin = run(&mut s, "inspect.measure", json!({}))["bodies"][1]["center_of_mass"].clone();
            let (x, y) = (pin[0].as_f64().unwrap(), pin[1].as_f64().unwrap());
            // One out from the line from (-15, -44) to (-45, -41): y + 44 = -(x + 15) / 10.
            let out = -((y + 44.0) + (x + 15.0) / 10.0) / 1.01_f64.sqrt();
            assert!((out - 1.0).abs() < 1e-6, "{pin}");
        }
    }
}

/// #35622: a side drawn as three lines, exactly straight or meeting 3.8e-8 mm off straight, is painted on one of them, and
/// the body is mirrored; then its right or its left corner moves up by 3, which parts it. The paint is on the piece it was
/// put on, on the mirrored copy too, also when the design was saved and opened before the change.
#[test]
fn paint_on_a_merged_side_stays_on_its_piece_once_the_side_parts() {
    let right = ("l1.start", [45, -41]);
    let left = ("l3.end", [-45, -41]);
    for off in [0.0, 3.8e-8] {
        for (x, (corner, to), want) in [
            (30.0, right, [30.0, -42.5, 3.0]),
            (2.0, right, [-15.0, -44.0, 3.0]),
            (-30.0, right, [-15.0, -44.0, 3.0]),
            (30.0, left, [15.0, -44.0, 3.0]),
            (2.0, left, [15.0, -44.0, 3.0]),
            (-30.0, left, [-30.0, -42.5, 3.0]),
        ] {
            for saved in [false, true] {
                let mut s = Session::default();
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
                let y = -44.0 - off;
                let outline = json!([[45, -44], [15, y], [-15, y], [-45, -44], [-45, 24], [-15, 24], [15, 24], [45, 24]]);
                run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
                run(&mut s, "sketch.line", json!({"points": [[15, y], [15, 24]]}));
                run(&mut s, "sketch.line", json!({"points": [[-15, y], [-15, 24]]}));
                run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 6}));
                run(&mut s, "appearance.assign", json!({"body": "Body1", "faces": [[x, y, 3]], "color": "#ff0000"}));
                let below = json!({"origin": [0, 0, -10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0], "normal": [0, 0, 1]});
                run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": below}));
                if saved {
                    let dir = tempfile::tempdir().unwrap();
                    let path = dir.path().join("plate.sc");
                    run(&mut s, "file.save", json!({"path": path}));
                    s = Session::default();
                    run(&mut s, "doc.open", json!({"path": path}));
                }
                run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": corner, "to": to}));
                let state = s.model.state();
                for (name, z) in [("Body1", want[2]), ("Body1 (2)", -20.0 - want[2])] {
                    let body = state.body(name).unwrap();
                    let painted: Vec<usize> = s.doc.face_colors(body).into_iter().map(|(face, _)| face).collect();
                    let at = solidcraft_values::Vec3::new(want[0], want[1], z);
                    let piece = solidcraft_doc::appearance::face_index_at(body, at).unwrap();
                    assert_eq!(painted, [piece], "off {off}, painted at {x}, {corner} moved, saved {saved}, {name}");
                }
            }
        }
    }
}

/// #35622: a 90 x 68 x 6 plate with its long side drawn as two lines that meet at x = 0, 3.8e-8 mm off straight. A slot
/// from x = -22 to -18, 10 deep, splits that side, and then its right corner moves up by 3, which parts it at x = 0:
/// `6 * (90 * 68 - 4 * 10 - 45 * 3 / 2)` = 36075. A pick left of the slot is on the second line only, and one between
/// slot and joint too: Offset Face by 1 adds `6 * 23` there, and `6 * (18 + 3) / 2` here, as the sloped side meets the
/// moved one at x = -15. A round of 1 takes `(1 - pi / 4) * 23`. Right of the joint the piece picked is a whole side
/// now, which is not what was picked: the feature is lost, and not made on another piece unsaid.
#[test]
fn a_new_pick_on_a_merged_side_split_by_a_cut_stays_on_its_piece_once_the_side_parts() {
    let round = (1.0 - PI / 4.0) * 23.0;
    for (x, face, line, before, want) in [
        (-35.0, true, "F2:side:l2#[", 36618.0, Some(36213.0)),
        (-10.0, true, "F2:side:l2#[", 36858.0, Some(36138.0)),
        (35.0, true, "F2:side:l1#[", 36858.0, None),
        (-35.0, false, "F2:side:l2#[", 36480.0 - round, Some(36075.0 - round)),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let outline = json!([[45, -44], [0, -44.000000038], [-45, -44], [-45, 24], [0, 24], [45, 24]]);
        run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
        run(&mut s, "sketch.line", json!({"points": [[0, -44.000000038], [0, 24]]}));
        run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 6}));
        run(&mut s, "solid.box", json!({"length": 4, "width": 20, "height": 20, "corner": [-22, -54, -5], "operation": "cut"}));
        if face {
            run(&mut s, "solid.offset_face", json!({"faces": [[x, -44, 3]], "distance": 1}));
        } else {
            run(&mut s, "solid.fillet", json!({"edges": [[x, -44, 0]], "radius": 1, "tangent_chain": false}));
        }
        let made = s.doc.features.last().unwrap();
        let names = if face { &made.face_names } else { &made.edge_names };
        assert!(names.len() == 1 && names[0].contains(line), "picked at {x}: {names:?}");
        let (volume, warnings) = volume_and_warnings(&mut s);
        assert!((volume - before).abs() < 2e-3 && warnings.is_empty(), "picked at {x}: {volume} against {before}, {warnings:?}");
        run(&mut s, "sketch.move_point", json!({"sketch": "S", "point": "l1.start", "to": [45, -41]}));
        if let Some(want) = want {
            let (volume, warnings) = volume_and_warnings(&mut s);
            assert!((volume - want).abs() < 2e-3 && warnings.is_empty(), "picked at {x}: {volume} against {want}, {warnings:?}");
        } else {
            let error = s.model.results.last().unwrap().error.clone().unwrap_or_default();
            let volume = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
            assert!(error.contains("no longer exists as it was picked") && (volume - 36075.0).abs() < 2e-3, "{volume}, {error}");
        }
    }
}

/// #35622: a round with a radius per edge, picked on the second line of a merged side, is saved under that line's name.
/// Press Pull on the round finds the edge by it and changes that radius only.
#[test]
fn press_pull_finds_the_round_picked_on_the_second_line_of_a_merged_side() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let outline = json!([[-20, 0], [0, 0], [20, 0], [20, 30], [0, 30], [-20, 30]]);
    run(&mut s, "sketch.line", json!({"points": outline, "closed": true}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 30]]}));
    run(&mut s, "solid.extrude", json!({"profiles": "all", "distance": 10}));
    let edges = json!([[10, 0, 10], [10, 0, 0]]);
    run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 1, "edge_radii": [1, 3], "tangent_chain": false}));
    let volume = |a: f64, b: f64| 12000.0 - (1.0 - PI / 4.0) * (a * a + b * b) * 40.0;
    holds(&mut s, "rounds", &[("Body1", volume(1.0, 3.0), 8)]);
    assert!(s.doc.features.last().unwrap().edge_names.iter().all(|edge| edge.contains("F2:side:l2")));
    let off = 3.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    run(&mut s, "solid.press_pull", json!({"face": [10.0, off, off], "distance": 1}));
    holds(&mut s, "pressed", &[("Body1", volume(1.0, 4.0), 8)]);
}

/// #35622: the sketch of an older design is marked to keep the guessed names of its sides, also saved and opened
/// again. A sketch added to that design is not.
#[test]
fn only_the_older_sketches_of_a_design_keep_guessed_side_names() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/merged-side-offset-0.70.0.sc");
    let marks = |s: &Session| -> Vec<(String, bool, bool)> {
        let solved = s.model.state();
        let of = |id| s.doc.features.iter().find(|f| f.id == id).unwrap().guessed_side_names;
        solved.sketches.iter().map(|k| (k.name.clone(), of(k.feature), k.guessed_side_names)).collect()
    };
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(marks(&s), [("Outline".to_string(), true, true)]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Added"}));
    run(&mut s, "sketch.line", json!({"points": [[50, 0], [60, 0], [60, 10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let both = [("Outline".to_string(), true, true), ("Added".to_string(), false, false)];
    assert_eq!(marks(&s), both);
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.sc");
    run(&mut s, "file.save_as", json!({"path": again}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": again}));
    assert_eq!(marks(&s), both, "opened again");
}
