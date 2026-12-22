use super::*;

/// The design of `spoke-pattern-split-wheel-0.69.0.sc`: a rim (Wheel, radius 66 less radius 63,
/// 3 thick along Y), a 24 x 24 square hub joined to it (Box1, which touches nothing, so the join
/// separates it as its own piece), a 52 x 2 x 2.5 spoke from the hub's corner into the rim
/// (Box2, joined to Wheel), and Box2 patterned 4 times round Y.
fn split_wheel_with_patterned_spoke(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 66, "height": 3, "axis": "Y", "body_name": "Wheel"}));
    run(s, "solid.cylinder", json!({"radius": 63, "height": 3, "axis": "Y", "operation": "cut", "targets": ["Wheel"]}));
    run(s, "solid.box", json!({"corner": [-12, 0, -12], "length": 24, "width": 3, "height": 24, "operation": "join", "targets": ["Wheel"]}));
    run(s, "solid.box", json!({"corner": [12, 0.5, 12], "length": 52, "width": 2, "height": 2.5, "operation": "join", "targets": ["Wheel"]}));
    run(s, "solid.pattern.circular", json!({"features": ["Box2"], "axis": "Y", "count": 4, "angle": "360 deg"}));
}

/// Each body's volume, smallest first.
fn volumes(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut v: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// #33040: SolidCraft 0.69.0 saved `spoke-pattern-split-wheel-0.69.0.sc` from the design above.
/// The hub's join separated it from the rim, and 0.69.0's pattern did not join the copied
/// spokes to the rim it split off: five bodies, the hub `24 * 24 * 3 = 1728`, the rim with the
/// first spoke `1161 pi + 260 - o`, and three loose copies of `52 * 2 * 2.5 = 260`, where the
/// annulus is `pi (66^2 - 63^2) 3 = 1161 pi` and each spoke overlaps the rim by
/// `o = 2 * integral[12, 14.5] (64 - sqrt(63^2 - z^2)) dz`. This build follows the join's split
/// to the rim for every copy (the revised fingerprints of separate joins and of feature
/// patterns), so the saved bodies are not this build's result: opened, the design is shown as
/// saved, the rebuild says it came out differently and keeps it, and Undo shows it rebuilt as
/// built fresh here: two bodies, the hub and the rim with all four spokes, `1161 pi + 4 (260 - o)`.
#[test]
fn a_spoke_pattern_on_a_split_wheel_saved_by_0_69_0_says_it_came_out_differently() {
    let wall = |z: f64| {
        let r: f64 = 63.0;
        (z * (r * r - z * z).sqrt() + r * r * (z / r).det_asin()) / 2.0
    };
    let overlap = 2.0 * (64.0 * 2.5 - (wall(14.5) - wall(12.0)));
    let annulus = 1161.0 * PI;
    let saved = [260.0, 260.0, 260.0, 1728.0, annulus + 260.0 - overlap];
    let rebuilt = [1728.0, annulus + 4.0 * (260.0 - overlap)];
    let near = |got: Vec<f64>, want: &[f64], what: &str| {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| rel(*g, *w) < 1e-9), "{what}: {got:?} against {want:?}");
    };

    let mut fresh = Session::default();
    split_wheel_with_patterned_spoke(&mut fresh);
    near(volumes(&mut fresh), &rebuilt, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoke-pattern-split-wheel-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(volumes(&mut opened), &saved, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(volumes(&mut opened), &saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(volumes(&mut opened), &rebuilt, "rebuilt as built here");
}

/// The design of `half-rings-joined-offset-0.69.0.sc`: the rectangle 10 to 20 from Z and 5 high
/// revolved 180 degrees each way about Z (`A`, `B`) and joined, then the outer wall offset out by
/// 2, picked on `B`'s half, and back in by 1, picked on `A`'s half.
fn half_rings_joined_then_offset(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    run(s, "sketch.line", json!({"points": [[10, 0], [20, 0], [20, -5], [10, -5]], "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.revolve", json!({"sketch": "P", "axis": "Z", "angle": "180 deg", "body_name": "A"}));
    run(s, "solid.revolve", json!({"sketch": "P", "axis": "Z", "angle": "-180 deg", "body_name": "B"}));
    run(s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
    run(s, "solid.offset_face", json!({"faces": [[0, -20, 2.5]], "distance": 2}));
    run(s, "solid.offset_face", json!({"faces": [[0, 22, 2.5]], "distance": -1}));
}

/// Checks the one body is a closed ring from radius 10 to `outer`, 5 high (`5 pi (outer^2 - 100)`),
/// with this many kernel faces and edges.
fn is_ring(s: &mut Session, outer: f64, faces: u64, edges: u64, what: &str) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{what}: {m}");
    let b = &m["bodies"][0];
    let volume = b["volume_mm3"].as_f64().unwrap();
    let want = 5.0 * PI * (outer * outer - 100.0);
    assert!(b["closed"] == true && rel(volume, want) < 1e-9, "{what}: {volume} against {want}");
    assert_eq!((b["kernel"]["faces"].as_u64(), b["kernel"]["edges"].as_u64()), (Some(faces), Some(edges)), "{what}");
}

/// #14423: 0.69.0 left two half turns joined into a ring with each round wall in two halves (6
/// faces, 12 edges); joined here, each wall is one face with one seam (4 faces, 6 edges: two rims
/// and a seam on each wall). Offset Face moved the whole wall from a pick on either half in
/// 0.69.0, so its saved ring is the one built fresh here, radius 20 + 2 - 1 = 21. The saved offset
/// names `B`'s half, which is part of `A`'s face now: the design opens as saved, the rebuild says
/// it came out differently and keeps the saved body, and that body can still be edited. Undo shows
/// it rebuilt, the first offset asking for its face to be picked again (a merged face answers only
/// to its own name).
#[test]
fn half_rings_joined_and_offset_saved_by_0_69_0_keep_their_shape() {
    let mut fresh = Session::default();
    half_rings_joined_then_offset(&mut fresh);
    is_ring(&mut fresh, 21.0, 4, 6, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/half-rings-joined-offset-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    is_ring(&mut opened, 21.0, 6, 12, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("6 faces saved, 4 rebuilt"), "{said}");
    is_ring(&mut opened, 21.0, 6, 12, "kept as saved");
    run(&mut opened, "solid.offset_face", json!({"faces": [[0, -21, 2.5]], "distance": 1}));
    is_ring(&mut opened, 22.0, 6, 12, "the kept body offset");
    run(&mut opened, "edit.undo", json!({}));
    is_ring(&mut opened, 21.0, 6, 12, "that offset undone");
    run(&mut opened, "edit.undo", json!({}));
    let first = opened.doc.find_feature("OffsetFace1").unwrap().id;
    let error = opened.model.result(first).and_then(|r| r.error.clone()).unwrap_or_default();
    assert_eq!(solidcraft_doc::reselect_parts(&error), Some(("OffsetFace1", "F3:side:l2")), "{error}");
    is_ring(&mut opened, 19.0, 4, 6, "rebuilt: only the second offset, 20 - 1");
}
