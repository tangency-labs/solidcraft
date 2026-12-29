use super::*;

/// `curvature-corner-offset-0.69.0.sc`, saved by SolidCraft 0.69.0: a block of 60 x 40 x 20 with a
/// pocket of 30 x 20 x 10, curvature rounds of 2 mm on the three edges at one bottom corner of the
/// pocket, and the outer wall at x 0 moved out by 2 mm with Offset Face. 0.69.0 filled the corner
/// with one fitted patch: 15 faces (11 planes, 3 rounds, the patch), 42048.4526 mm3 before the
/// wall moved. A curvature corner is now solidcore's exact fill of 6 faces (#34784, the blend
/// family's pending `blend-curvature-corner-setback-fill.txt`), so the design is shown as saved,
/// the rebuild says it came out differently and keeps it, and Undo shows it rebuilt with 20 faces,
/// as built fresh here. The wall is far from the corner and its Offset Face still builds: it adds
/// exactly its slab, 2 x 40 x 20, to the exact corner as it did to the patch. The two corners fill
/// the same hole, set back 1.5 x 2 = 3 along each edge, so they differ by less than a cube of 3.
#[test]
fn an_offset_after_a_curvature_corner_saved_by_0_69_0_rebuilds_on_the_exact_corner() {
    let slab = 2.0 * 40.0 * 20.0;
    let mut fresh = Session::default();
    run(&mut fresh, "solid.box", json!({"length": 60, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut fresh, "solid.box", json!({"length": 30, "width": 20, "height": 15, "corner": [15, 10, 10], "body_name": "B"}));
    run(&mut fresh, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"}));
    run(
        &mut fresh,
        "solid.fillet",
        json!({"edges": [[30, 30, 10], [45, 20, 10], [45, 30, 15]], "radius": 2, "type": "curvature", "profile": "equal_area"}),
    );
    let corner = volume(&mut fresh);
    run(&mut fresh, "solid.offset_face", json!({"body": "A", "faces": [[0, 20, 8]], "distance": 2}));
    let now = volume(&mut fresh);
    assert!((now - corner - slab).abs() < 1e-5, "the wall adds its slab: {corner} to {now}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/curvature-corner-offset-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let faces = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["faces"].as_u64().unwrap();
    let saved = volume(&mut s);
    assert!(rel(saved, 43_648.452_578_687_21) < 1e-9, "shown as saved: {saved}");
    assert_eq!(faces(&mut s), 15, "0.69.0's one fitted patch");
    assert!((now - saved).abs() > 1e-6 && (now - saved).abs() < 27.0, "the fill differs, within the corner: {now} vs {saved}");
    let said = s.settle_recheck(true).join(" ");
    eprintln!("fresh {now:.9}, saved {saved:.9}; said: {said}");
    assert!(said.contains("came out differently") && said.contains("15 faces saved, 20 rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {} not {saved}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), now) < 1e-9, "rebuilt: {} not {now}", volume(&mut s));
    assert_eq!(faces(&mut s), 20, "rebuilt: the fill's 6 faces");
}
