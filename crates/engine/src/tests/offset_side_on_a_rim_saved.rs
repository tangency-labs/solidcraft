//! Offset Face on the side of a boss whose corners lie on the rim of the disc it stands on
//! (#23150).

use super::*;

/// A disc of radius 50, 1 thick, with a hexagon of circumradius `r` joined 1 high on its top, its
/// first corner on the x axis.
fn boss(s: &mut Session, r: f64) {
    let h = r * 3f64.sqrt() / 2.0;
    run(s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 50, "height": 1}));
    run(s, "sketch.create", json!({"plane": {"origin": [0, 0, 1], "normal": [0, 0, 1], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Hex"}));
    run(s, "sketch.line", json!({"points": [[r, 0], [r / 2.0, h], [-r / 2.0, h], [-r, 0], [-r / 2.0, -h], [r / 2.0, -h], [r, 0]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Hex", "distance": 1, "operation": "join"}));
}

/// The side between the first two corners of [`boss`] moved in `d`.
fn side_in(s: &mut Session, r: f64, d: f64) {
    run(s, "solid.offset_face", json!({"faces": [[0.75 * r, r * 3f64.sqrt() / 4.0, 1.5]], "distance": -d}));
}

/// The volume of [`boss`] with that side moved in `d`: the disc is π 50² and the hexagon
/// 3√3 r² / 2, each 1 thick. Its sides beside the moved one lean outward from it at 60 degrees to
/// its normal, so the strip the move takes off, `d` wide, grows from the side's length `r` by
/// d / √3 at each end: r d + d² / √3.
fn moved_in(r: f64, d: f64) -> f64 {
    let s3 = 3f64.sqrt();
    std::f64::consts::PI * 2500.0 + 1.5 * s3 * r * r - (r * d + d * d / s3)
}

/// The only body's volume and number of faces.
fn disc(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
}

/// With the corners on the rim the disc's top is six pieces that meet only at the corners. A side
/// moved in runs the pieces beside it and beyond it into one: 4 pieces, so with the 6 sides, the
/// boss's top, the wall and the bottom, 13 faces. Before, this was refused. A boss a little inside
/// the rim has one ring of top, 10 faces, and builds as before.
#[test]
fn a_side_of_a_boss_with_its_corners_on_the_rim_moves_in() {
    for (r, d, faces) in [(50.0, 1.0, 13), (50.0, 4.0, 13), (45.0, 4.0, 10)] {
        let mut s = Session::default();
        boss(&mut s, r);
        side_in(&mut s, r, d);
        let (volume, count) = disc(&mut s);
        let want = moved_in(r, d);
        assert!(rel(volume, want) < 1e-6 && count == faces, "{r} moved in {d}: {volume} with {count} faces, against {want}");
        let state = s.model.state();
        let b = &state.body("Body1").unwrap().body;
        assert_eq!(b.shell_count(), 1);
        assert!(b.validity().is_empty(), "{r} moved in {d}: {:?}", b.validity());
    }
}

/// `offset-corner-on-the-rim-0.69.0.sc`, saved by SolidCraft 0.69.0: the disc under that boss was
/// given radius 55, its side moved in 4, and the radius then set to 50, where 0.69.0 refused the
/// Offset Face and kept the boss unmoved: π 50² + 3√3 50² / 2. This build moves the side, so the
/// design is opened as saved, the rebuild says the body came out differently, and Undo shows it
/// rebuilt.
#[test]
fn a_side_moved_at_the_rim_that_0_69_0_refused_says_it_came_out_differently() {
    let saved_volume = std::f64::consts::PI * 2500.0 + 1.5 * 3f64.sqrt() * 2500.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-corner-on-the-rim-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved_volume) < 1e-6, "shown as 0.69.0 saved it at first");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved_volume) < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let want = moved_in(50.0, 4.0);
    assert!(rel(volume(&mut s), want) < 1e-6, "rebuilt: {} vs {want}", volume(&mut s));
}
