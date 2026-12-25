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

/// #35622: `merged-side-offset-0.70.0.sc`, saved by SolidCraft 0.70.0, is [`pocket_with_a_merged_side`] picked at
/// x = 12. 0.70.0 named the side after its middle line (`F3:side:l2`), which the parted side's left piece is drawn
/// on. The Offset Face stays on the right piece, where it was picked, with the volume 0.70.0 gives.
#[test]
fn a_pick_saved_by_0_70_0_on_a_merged_side_stays_on_its_piece_once_the_side_parts() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/merged-side-offset-0.70.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.doc.features.last().unwrap().face_names, ["F3:side:l2"]);
    for (height, want) in [("43.95 mm", 405692.0), ("43.45 mm", 405672.042), ("43.95 mm", 405692.0)] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": height}));
        let (volume, warnings) = volume_and_warnings(&mut s);
        assert!((volume - want).abs() < 2e-3 && warnings.is_empty(), "{height}: {volume} against {want}, {warnings:?}");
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
/// picked on, unwarned: the right one 405672.042, as above, the left one 405702.
#[test]
fn a_new_pick_on_a_merged_side_stays_on_its_piece_once_the_side_parts() {
    for (x, line, want) in [(12.0, "F3:side:l1", 405672.042), (-12.0, "F3:side:l3", 405702.0)] {
        let mut s = Session::default();
        pocket_with_a_merged_side(&mut s, x);
        let offset = s.doc.features.last().unwrap();
        assert_eq!(offset.face_names, [line], "picked at {x}");
        let before = s.model.state_before(offset.id);
        let called = |name| solidcraft_doc::naming::face_called(&before.bodies[0], name);
        assert!(called(line).is_some() && called(line) == called("F3:side:l1"), "picked at {x}");
        let edge = solidcraft_doc::edge_names_for(&before, &None, &[cad_values::Vec3::new(x, 5.0, 0.0)]);
        assert!(edge.len() == 1 && edge[0].split('|').any(|side| side == line), "edge at {x}: {edge:?}");
        let (volume, warnings) = volume_and_warnings(&mut s);
        assert!((volume - 405692.0).abs() < 2e-3 && warnings.is_empty(), "picked at {x}: {volume}, {warnings:?}");
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "43.45 mm"}));
        let (volume, warnings) = volume_and_warnings(&mut s);
        assert!((volume - want).abs() < 2e-3 && warnings.is_empty(), "picked at {x}: {volume} against {want}, {warnings:?}");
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
