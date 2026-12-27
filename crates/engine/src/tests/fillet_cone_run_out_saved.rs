use super::*;

/// The faces of the design's one body that are neither planes, cones nor cylinders, and its
/// kernel face count.
fn other_faces(s: &mut Session) -> (u64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    (body["face_types"]["other"].as_u64().unwrap_or(0), body["kernel"]["faces"].as_u64().unwrap())
}

/// T-7253: `fillet-run-out-onto-cone-frusta-0.67.1.sc` is the reporter's design (a public test
/// case) saved by SolidCraft 0.67.1: two frusta 30 mm apart, radius 10 at the base, narrowing at
/// 5 degrees, joined by a stadium 10 high round them, and the slab's top edge on the -Y side
/// rounded 3, out onto both frusta. 0.67.1 capped each end of the round with a 3-edged spline
/// face lying on the frustum's cone (13 faces in the kernel, 2 of them splines). This build caps
/// it on the cone itself, where it joins the cone face beside it (the blend family's pending
/// result version, `blend-end-patch-on-its-cone.txt`): 11 faces, none a spline, the same solid
/// (the volume is the same to the rounding). Opened, the design is shown as saved, the rebuild
/// says the result came out differently and keeps it, and Undo shows it rebuilt.
#[test]
fn a_round_run_out_onto_cone_frusta_saved_by_0_67_1_is_rebuilt_on_the_cones() {
    let saved_volume = 13320.657255463751;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-run-out-onto-cone-frusta-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(other_faces(&mut opened), (2, 13), "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert_eq!(other_faces(&mut opened), (2, 13), "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(other_faces(&mut opened), (0, 11), "rebuilt on the cones");
    assert!(rel(volume(&mut opened), saved_volume) < 1e-12, "the same solid: {}", volume(&mut opened));
}
