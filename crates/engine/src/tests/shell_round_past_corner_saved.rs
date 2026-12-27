use super::*;

/// The one body's volume and number of faces, with every step built and the body valid.
#[track_caller]
fn tray(s: &mut Session, when: &str) -> (f64, usize) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    let state = s.model.state();
    let [body] = state.bodies.as_slice() else { panic!("{when}: {} bodies", state.bodies.len()) };
    assert!(body.body.validity().is_empty(), "{when}: {:?}", body.body.validity());
    let m = run(s, "inspect.measure", json!({}));
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap() as usize)
}

/// #31522: `shell-bottom-round-past-corners-0.69.0.sc`, saved by SolidCraft 0.69.0, is a
/// 60 x 40 x 20 block with its upright edges rounded 4 and its bottom edges 6 (more than the
/// corners they pass), shelled 0.85 with the top open (Wall), a 5 mm hole through the floor
/// (Drain) and a 0.2125 round on the rim (Lip). 0.69.0 built this wall and refused 0.8.
///
/// The design opens and recomputes to the shape it was saved with, and the later steps still
/// find their faces and edges. It was saved with "Certify geometry" off, as the app builds; tests
/// build with it on, where 0.69.0's own volume is 4.3e-5 less, so a rebuild here gives that one.
///
/// The walls stand square on the open top, so a wall `t` has the volume
/// `A t - M t^2 + (2 pi / 3) t^3` (Steiner; `2 pi` is the total curvature of the faces kept). `A`,
/// their area, is the rounded block's less its top, `2400 - (4 - pi) 4^2`. 0.69.0's own wall of
/// 0.85 gives `M`, so the wall of 0.8 it refused is known without building it. Drain then takes
/// `pi 2.5^2 t` and Lip, `r = 0.2125`, takes `(1 - pi/4) r^2` along the rim: 168 of straight and
/// four quarter turns about the corners, its centroid `r (10 - 3 pi) / (12 - 3 pi)` in from them.
#[test]
fn a_shell_with_a_bottom_round_past_its_corners_saved_by_0_69_0_keeps_its_shape() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-bottom-round-past-corners-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let is = |s: &mut Session, when: &str, want: f64| {
        let (volume, faces) = tray(s, when);
        assert!((volume - want).abs() < 1e-5 && faces == 44, "{when}: {volume} against {want}, {faces} faces");
    };
    is(&mut s, "shown as saved", 4707.900595843905);
    // 0.69.0's volumes with "Certify geometry" on.
    let (certified, certified_wall) = (4707.900552922683, 4726.458948688996);
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    assert!(!s.is_dirty());
    is(&mut s, "rebuilt", certified);
    run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"thickness": "0.85"}}));
    is(&mut s, "the wall set to what it was", certified);
    s.model = solidcraft_doc::Model::default();
    s.refresh();
    is(&mut s, "recomputed from nothing", certified);

    let after = |s: &mut Session, step: &str| {
        let at = s.doc.features.iter().position(|f| f.name == step).unwrap();
        run(s, "timeline.roll_to", json!({"position": at + 1}));
        tray(s, step)
    };
    let (saved_wall, _) = after(&mut s, "Wall");
    assert!((saved_wall - certified_wall).abs() < 1e-5, "{saved_wall}");
    after(&mut s, "Bottom");
    let block = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["area_mm2"].as_f64().unwrap();
    let kept = block - (2400.0 - (4.0 - PI) * 16.0);
    let cubic = 2.0 * PI / 3.0;
    let m = (kept * 0.85 + cubic * 0.85 * 0.85 * 0.85 - saved_wall) / (0.85 * 0.85);
    let thinner = kept * 0.8 - m * 0.8 * 0.8 + cubic * 0.8 * 0.8 * 0.8;

    after(&mut s, "Wall");
    run(&mut s, "timeline.edit", json!({"feature": "Wall", "set": {"thickness": "0.8"}}));
    let (volume, faces) = tray(&mut s, "a wall of 0.8");
    assert!((volume - thinner).abs() < 1e-4 && faces == 35, "a wall of 0.8: {volume} against {thinner}, {faces} faces");

    let at = s.doc.features.len();
    run(&mut s, "timeline.roll_to", json!({"position": at}));
    let r = 0.2125;
    let lip = (1.0 - PI / 4.0) * r * r * (168.0 + 2.0 * PI * (4.0 - r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI)));
    let whole = thinner - PI * 2.5 * 2.5 * 0.8 - lip;
    let (volume, faces) = tray(&mut s, "every step on a wall of 0.8");
    assert!((volume - whole).abs() < 1e-4 && faces == 44, "every step on a wall of 0.8: {volume} against {whole}, {faces} faces");
}
