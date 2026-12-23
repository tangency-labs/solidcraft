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

/// #32351: `boss-round-beside-bore-refused-0.69.0.sc`, saved by SolidCraft 0.69.0: a plate of radius
/// 40 and height 8, on it a cone boss 24 high from radius 20 to 14.6, a bore through both, the
/// boss's top edge rounded 3 and its foot rounded 4. The top round ends on the top face at the
/// radius 12.2, and the bore's radius is 12.19997. 0.69.0 refused the top round there and saved the
/// boss without it.
///
/// By hand: the plate holds `1600 pi 8` and the boss `pi 24 (20² + 20 14.6 + 14.6²) / 3`. A round is
/// an arc in the half plane through the axis, and what it takes or adds is the ring between that
/// arc and the boss's side, `pi` times the difference of their squared radii, integrated over the
/// height. The top round takes 100.5388152642 and the foot's adds 258.6663748266, so without the
/// bore, `pi 12.19997² 32`, the part holds 63119.6655760984.
///
/// The design opens as saved, the note says Boss came out differently, and Undo shows the round.
#[test]
fn a_top_round_beside_a_bore_refused_by_0_69_0_builds_when_opened() {
    let rebuilt = 63_119.665_576_098_4 - PI * 12.19997 * 12.19997 * 32.0;
    let saved = rebuilt + 100.538_815_264_2;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boss-round-beside-bore-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Boss came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), rebuilt) < 1e-9, "rebuilt: {} against {rebuilt}", volume(&mut s));
}
