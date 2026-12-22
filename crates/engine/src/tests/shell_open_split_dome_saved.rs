use super::*;

/// The design of `shell-open-split-dome-0.69.0.sc`: a capsule (Capsule), the cylinder r 5 from
/// z = 0 to 10 joined to the ball r 5 about (0, 0, 10). Its dome is split by the plane z = 12
/// into a band and a cap, and it is shelled 1 inward with both open.
fn capsule_open_at_its_split_dome(s: &mut Session) {
    run(s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 5, "height": 10, "axis": "Z", "operation": "new", "body_name": "Capsule"}));
    run(s, "solid.sphere", json!({"center": [0, 0, 10], "radius": 5, "operation": "join", "targets": ["Capsule"]}));
    run(s, "solid.split_face", json!({"faces": [[0, -4, 13]], "body": "Capsule", "plane": {"origin": [0, 0, 12], "normal": [0, 0, 1]}}));
    run(s, "solid.shell", json!({"faces": [[4.8, 0, 11.4], [0, 0, 15]], "thickness": 1, "body": "Capsule"}));
}

/// The one body's volume.
fn part(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #33991: SolidCraft 0.69.0 saved `shell-open-split-dome-0.69.0.sc` from the design above. Its
/// shell cut the dome off flat where the dome begins, at z = 10, and said nothing. That leaves
/// the base, 25 pi, and the side's wall, pi (25 - 16) 9 = 81 pi: 106 pi. Its CLI measured
/// 333.0088 after the shell when saving the fixture.
///
/// The side's inner wall, r 4, meets the dome's sphere at z = 13, on the cap. This build joins
/// the band and the cap on the copy the cavity is made from (the offset family's pending result
/// version, `offset-open-faces-split-on-one-surface.txt`). So the wall keeps the dome's rim up to
/// z = 13: the ring outside r 4, integral[0, 3] pi (9 - u^2) du = 18 pi. That is 124 pi in all,
/// as with the dome in one face.
///
/// Opened, the design is shown as saved. The rebuild says it came out differently and keeps it,
/// and Undo shows it rebuilt as built fresh here.
#[test]
fn a_capsule_shelled_open_at_its_split_dome_saved_by_0_69_0_says_it_came_out_differently() {
    let (flat, rebuilt) = (106.0 * PI, 124.0 * PI);
    assert!((flat - 333.0088).abs() < 1e-4, "{flat}");

    let mut fresh = Session::default();
    capsule_open_at_its_split_dome(&mut fresh);
    let built = part(&mut fresh);
    assert!(rel(built, rebuilt) < 1e-9, "built here: {built} against {rebuilt}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-open-split-dome-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = part(&mut opened);
    assert!(rel(saved, flat) < 1e-9, "shown as 0.69.0 saved it at first: {saved} against {flat}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = part(&mut opened);
    assert!((kept - saved).abs() < 1e-9, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let got = part(&mut opened);
    assert!(rel(got, rebuilt) < 1e-9 && (got - built).abs() < 1e-9, "rebuilt as built here: {got} against {rebuilt}, fresh {built}");
}
