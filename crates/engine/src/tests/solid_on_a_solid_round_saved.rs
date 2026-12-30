use super::*;

/// The one body has `faces` faces and this volume.
#[track_caller]
fn holds(s: &mut Session, when: &str, faces: u64, want: f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!((m["body_count"].as_u64(), m["total"]["faces"].as_u64()), (Some(1), Some(faces)), "{when}");
    let got = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rel(got, want) < 1e-6, "{when}: {got} against {want}");
}

/// solidcraft#43775: a box of 22.7 x 10.8 x 6.4 standing on one of 40 x 29 x 17.8, both taken
/// apart into faces and stitched to one body, the lower one's front top edge rounded by 0.53 all
/// along. 0.69.0 saved the upper box as a hollow: too small by twice its 1569.024. Opened, the
/// part is shown as saved, the rebuild says it came out differently, and Undo shows both boxes
/// solid, 6 faces each and the round (as saved, two more where the kernel had cut the boxes along each
/// other): their volumes less the round's `(1 - pi / 4) r^2` over the 40 of the edge.
#[test]
fn a_solid_on_a_solid_rounded_by_0_69_0_is_solid_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/solid-on-a-solid-round-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 19_079.301_520_941_87;
    holds(&mut s, "shown as saved", 15, saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", 15, saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let boxes = 40.0 * 29.0 * 17.8 + 22.7 * 10.8 * 6.4;
    holds(&mut s, "rebuilt", 13, boxes - (1.0 - std::f64::consts::FRAC_PI_4) * 0.53 * 0.53 * 40.0);
}
