use super::*;

/// #43998: `chamfer-past-slanted-end-0.77.0.sc`, saved by the 0.77.0 release CLI. A block 30 mm high on the
/// outline (0, 2), (0, -10), (20, -10), (20, 0), (2, 0): 202 mm^2, 6,060 mm^3. A chamfer of 5 mm runs along
/// the bottom edge at x = 0, which ends on the slanted face from (0, 2) to (2, 0).
///
/// By hand the chamfer cuts 5 - x high at x. The 10 mm of it before the back face lose 10 * 5^2 / 2 = 125,
/// and the lip past that face, 2 - x long, loses the integral of (2 - x)(5 - x) from 0 to 2 = 26 / 3:
/// 5,926.3333 mm^3 stay. 0.77.0 carried the slanted face's plane on into the block, and left the same
/// integral from 2 to 5 behind it, 3^3 / 6 = 4.5 mm^3.
#[test]
fn a_chamfer_0_77_0_stopped_at_a_slanted_face_takes_the_material_behind_it() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-past-slanted-end-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 5_930.833_333;
    measured(&mut s, saved, 1e-5, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-5, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 5_926.333_333, 1e-5, "rebuilt");
}
