use super::*;

/// Each body's name and volume, in the order of the names.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let mut got: Vec<(&str, f64)> =
        m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap())).collect();
    got.sort_by_key(|b| b.0);
    let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.0 == w.0 && rel(g.1, w.1) < 1e-9);
    assert!(same, "{when}: {got:?} against {want:?}");
}

const PIN: f64 = std::f64::consts::PI * 4.0 * 10.0;

/// #40668: `split-passed-by-copy-removed-0.72.0.sc`, saved by SolidCraft 0.72.0, is a body of two
/// parts that do not touch, 20 x 10 x 10 and 30 x 10 x 10, split by a ring of radius 2 in the longer
/// one. 0.72.0 gave the shorter part twice, as `Two` and `Two (2)`, and a Remove took `Two (2)`
/// away. Built again, and after an edit of the split, the design still has its three pieces.
#[test]
fn a_design_saved_by_0_72_0_with_the_second_copy_removed_keeps_its_three_pieces() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-passed-by-copy-removed-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Two", 2000.0), ("Two (1)", 3000.0 - PIN), ("Two (3)", PIN)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty() && !s.is_dirty(), "{said}");
    holds(&mut s, "built again", &saved);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": 4, "command": "solid.split_body", "params": {"body": "Two", "sketch": 3, "line": "ring", "extend": false}}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "after an edit of the split", &saved);
}

/// A split by a plane has no copy to keep, so one saved before and now given a ring gives the part
/// the ring passes by once: a plane, one straight sketch line, and the plane of a face.
#[test]
fn a_plane_split_saved_before_and_given_a_ring_gives_the_part_passed_by_once() {
    for tool in [
        json!({"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}),
        json!({"sketch": 3, "line": "across"}),
        json!({"tool": {"body": "Block", "point": [40, 5, 5]}, "tool_plane": true}),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Two"}));
        run(&mut s, "solid.box", json!({"length": 30, "width": 10, "height": 10, "corner": [0, 20, 0], "operation": "join", "targets": ["Two"]}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [15, 25], "radius": 2, "id": "ring"}));
        run(&mut s, "sketch.line", json!({"points": [[10, -5], [10, 35]], "ids": ["across"]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [35, 0, 0], "operation": "new", "body_name": "Block"}));
        let mut params = tool.clone();
        params["body"] = json!("Two");
        let split = run(&mut s, "solid.split_body", params)["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::Split { passed_by_once, .. } = &mut s.doc_mut().feature_mut(split).unwrap().kind else { panic!("a split") };
        *passed_by_once = false;
        run(
            &mut s,
            "timeline.redefine",
            json!({"feature": split, "command": "solid.split_body", "params": {"body": "Two", "sketch": 3, "line": "ring"}}),
        );
        let got = volumes_of(&s, "Two");
        assert!(got.len() == 3 && got.iter().zip([PIN, 2000.0, 3000.0 - PIN]).all(|(a, b)| rel(*a, b) < 1e-9), "{tool}: {got:?}");
    }
}

/// tangency-labs/solidcore#3700: `flat-top-turned-foot-0.78.0.sc`, saved by SolidCraft 0.78.0, is a
/// mesh converted to a body, a slab 20 x 20 x 10 with a five-sided tower 5 high, split on the plane
/// z = 0 of the slab's top. The top is flat but for one corner 0.000014 above the plane, and the
/// tower's foot turns by 0.06 degrees where the raised facets meet it. 0.78.0 drew the crossing of
/// those facets beside the foot once more and left a sliver face in the slab: 7 faces, and one more
/// corner in the piece between the plane and the raised facets.
///
/// The slab is 4000 mm³, the tower on its foot of 54.96 mm² is 274.8, and the raised facets, 140.07
/// mm² seen from above, hold 140.07 * 0.000014 / 3; the converted facets lie within 1e-7 of the
/// mesh's. The design opens as saved. Built again, the slab has its six faces; the piece whose
/// corner is gone is kept as saved, and the note names it; Undo shows it without that corner.
#[test]
fn a_mesh_split_on_its_flat_top_saved_by_0_78_0_loses_the_sliver_beside_the_foot() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/flat-top-turned-foot-0.78.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let holds = |s: &mut Session, when: &str, slab: [u64; 2], piece: [u64; 2]| {
        let m = run(s, "inspect.measure", json!({}));
        let wedge = 140.07 * 0.000014 / 3.0;
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 3, "{when}: {m}");
        for (name, volume, counts) in [("Tower", 4000.0, slab), ("Tower (1)", wedge, piece), ("Tower (2)", 274.8, [7, 10])] {
            let b = bodies.iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{when}, no {name}: {m}"));
            assert!((b["volume_mm3"].as_f64().unwrap() - volume).abs() < 1e-7 * 89.97, "{when}, {name}, not {volume}: {b}");
            let kernel = &b["kernel"];
            assert_eq!([&kernel["faces"], &kernel["vertices"]], counts, "{when}, {name}: {b}");
        }
    };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", [7, 11], [5, 7]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Tower (1) came out differently") && !said.contains("Tower came"), "{said}");
    holds(&mut s, "built again", [6, 8], [5, 7]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "after Undo", [6, 8], [5, 6]);
}
