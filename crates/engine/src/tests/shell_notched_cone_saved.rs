use super::*;

/// The one body's volume.
fn part(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #38794: SolidCraft 0.70.0 saved `shell-notched-cone-0.70.0.sc`: a cone, radius 18 at the foot
/// and 10 at the top, 20 high, with an upright round notch of radius 2.5 cut into its rim from
/// z = 12 up, shelled 0.8 inward open at its foot. Its walls between the notch and the slanted
/// side came out too thin without a message: 1738.2931 where the wall takes 1739.5558, the cone
/// less its notch less the same with every wall moved in by 0.8 (integrated over the height from
/// the lens a disc of the cone shares with the notch's; the kernel's own test works it out).
///
/// Opened, the design is shown as saved; the rebuild says it came out differently and keeps it,
/// and Undo shows the right one.
#[test]
fn a_shelled_cone_with_a_notch_saved_by_0_70_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-notched-cone-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = part(&mut opened);
    assert!((saved - 1738.2931).abs() < 1e-4, "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = part(&mut opened);
    assert!((kept - saved).abs() < 1e-9, "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let got = part(&mut opened);
    assert!((got - 1739.5558).abs() < 1e-4, "rebuilt right: {got}");
}
