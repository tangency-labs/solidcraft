use super::*;

/// #42019: `offset-curve-past-a-seam-0.74.0.sc`, saved by SolidCraft 0.74.0, is a circle of radius
/// 10 extruded 20 as a surface (`T`, its seam the ruling at (10, 0)), the ruling at 15 degrees from
/// z = 5 to 15 (`Src`), and in `Off` an Offset Curve of that ruling on the tube, toward the seam, by
/// 2.61807 within 1e-6.
///
/// The seam is `10 · 15π/180 = 2.6179939` from the ruling along the tube, and the geodesics square to
/// a ruling are the tube's circles, so the offset is the ruling `15π/180 − 2.61807/10 = −7.6e-6`
/// radians round: 0.0000761 past the seam. At so small an angle `10 sin a = 10 a` (to 1e-15) and
/// `10 cos a = 10` (to 3e-10), so the offset runs at x = 10, `y = 10 · π/12 − 2.61807`. 0.74.0 left it
/// on the seam (y = 0) and saved it so.
///
/// The design is first shown as saved. Rebuilt, the offset lies past the seam.
#[test]
fn an_offset_curve_saved_by_0_74_0_on_a_tubes_seam_is_rebuilt_past_it() {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-curve-past-a-seam-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    // Nine points along the offset, read from its exact curve as features after the sketch read it.
    let offset = |s: &Session| {
        let st = s.model.state();
        let sk = &st.sketch(s.doc.find_feature("Off").unwrap().id).unwrap().sketch;
        assert!(sk.links.iter().all(|l| !l.lost), "no link lost");
        let [wire] = sk.wires.as_slice() else { panic!("one wire: {}", sk.wires.len()) };
        let [piece] = wire.exact.as_slice() else { panic!("one piece: {}", wire.exact.len()) };
        let curve = solidcraft_kernel::record_curve(&piece.curve).unwrap();
        let [t0, t1] = piece.interval;
        (0..=8).map(|k| curve.point(t0 + (t1 - t0) * f64::from(k) / 8.).unwrap()).collect::<Vec<_>>()
    };
    let saved = offset(&s);
    assert!(saved.iter().all(|p| (p.x - 10.).abs() < 1e-9 && p.y.abs() < 1e-9), "shown as saved, on the seam: {saved:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{said}: {:?}", s.model.results);
    let rebuilt = offset(&s);
    let y = 10. * PI / 12. - 2.61807;
    assert!(rebuilt.iter().all(|p| (p.x - 10.).abs() < 1e-6 && (p.y - y).abs() < 1e-6), "past the seam at y = {y} ({said}): {rebuilt:?}");
    let (lo, hi) = rebuilt.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.z), h.max(p.z)));
    assert!((lo - 5.).abs() < 1e-6 && (hi - 15.).abs() < 1e-6, "the ruling's whole length: {lo}..{hi}");
}
