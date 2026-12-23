use super::*;

/// The volume and face count of the design's one body.
fn measured(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap())
}

/// `box-near-rounded-bore-0.69.0.sc`, saved by the 0.69.0 release CLI: a tube (radius 15, bore
/// 7.5, z -27.5 to 0) with both rims of the bore rounded by 1, less a box over the bottom rim
/// whose side y = 7.49999998 stops 2e-8 short of the bore. The box leaves the bore there, so it
/// takes two separate pieces out of the tube, one on each side of x = 0. 0.69.0 took out only one
/// of them, without an error.
///
/// The volume, with R(z) the bore's radius at the height z: 7.5, and on the round
/// 8.5 - sqrt(1 - t^2) at t from 0 to 1 into it. The tube is
/// `27.5 pi (15^2 - 7.5^2) - 2 (integral of pi (R^2 - 7.5^2) dt)` = 14558.125290355, and the box
/// takes the integral over its height, from the tube's bottom to z = -24.183373468777877, of the
/// part of its rectangle outside the circle R(z), 57.503976953.
///
/// Opened, the saved body is shown, the rebuild says it came out differently and keeps it, and
/// after Undo the body has both pieces taken out.
#[test]
fn a_cut_beside_a_rounded_bore_saved_by_0_69_0_takes_out_both_pieces() {
    let (saved, right) = (14504.099264390, 14500.621313402);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/box-near-rounded-bore-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let shown = measured(&mut opened);
    assert!(rel(shown.0, saved) < 1e-9 && shown.1 == 10, "shown as 0.69.0 saved it: {shown:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let kept = measured(&mut opened);
    assert!(rel(kept.0, saved) < 1e-9 && kept.1 == 10, "kept as saved: {kept:?}");
    run(&mut opened, "edit.undo", json!({}));
    let now = measured(&mut opened);
    assert!(rel(now.0, right) < 1e-9 && now.1 == 12, "{now:?} against {right}: {said}");
}
