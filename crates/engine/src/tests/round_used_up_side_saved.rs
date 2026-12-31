use super::*;

/// The plate of [`a_round_on_a_side_that_the_round_before_it_used_up_saved_by_0_75_0_rebuilds`] with
/// the first round at radius `r`, and nothing of its short side's top edge left.
///
/// The round of the long side runs on along that side's line, which the short side leaves into the
/// plate at the bend `b`. At the depth `w` behind the line the round takes `r - sqrt(r² - (r - w)²)`
/// off the top, over the length from the end at `x = 50` to the short side or, from the depth
/// `L sin b` on, to the end at `x = -L`: `(50 + w sin b) / cos b` and `min(w / tan b, (L - w sin b) / cos b)`.
/// With `v = r - w`, the integrals of `h = r - sqrt(r² - v²)` and of `v h` from 0 to `v` are elementary.
fn with_the_side_used_up(r: f64) -> f64 {
    let (side, long, rise) = (7.6722, 50.0, 6.139_228_045_145_23);
    let slope = cad_geom::det::hypot(long, rise);
    let (cos, sin) = (long / slope, rise / slope);
    let plate = 30.0 * (60.0 * (side + long) - 0.5 * long * rise);
    let root = |v: f64| (r * r - v * v).max(0.0).sqrt();
    let taken = |v: f64| r * v - 0.5 * (v * root(v) + r * r * (v / r).det_asin());
    let moment = |v: f64| 0.5 * r * v * v + (root(v).powi(3) - r.powi(3)) / 3.0;
    // of the length `at + by w`, between the depths `from` and `to`
    let part = |from: f64, to: f64, at: f64, by: f64| {
        let (near, far) = (r - to, r - from);
        (at + by * r) * (taken(far) - taken(near)) - by * (moment(far) - moment(near))
    };
    let end = side * sin;
    assert!(r > end, "the round leaves some of the side");
    plate - part(0.0, r, long / cos, sin / cos) - part(0.0, end, 0.0, cos / sin) - part(end, r, side / cos, -sin / cos)
}

/// #41815: `round-used-up-side-0.75.0.sc`, saved by SolidCraft 0.75.0, is a plate 30 thick whose front
/// runs from `x = -7.6722` to 0 and on from there at a bend of 7 degrees to `x = 50`. `A1` = 1.2155
/// is the radius of the round on the long side's top edge; a second round of 0.8103 is on the short
/// side's. 0.75.0 ended the first at the bend, so the short side's edge was there for the second.
///
/// A round now runs on over the short side, and one of more than `7.6722 sin 7° = 0.935` uses up its
/// whole edge. The second round then has nothing left to round: it says so, names the first, and the
/// part is the plate with the first round alone. The design opens as saved and says that it came out
/// differently; Undo shows the rebuilt plate, and it is made again at both sizes.
#[test]
fn a_round_on_a_side_that_the_round_before_it_used_up_saved_by_0_75_0_rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-used-up-side-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    assert!(rel(volume(&mut s), 99_188.478_356_346_88) < 1e-9, "kept as 0.75.0 saved it");
    run(&mut s, "edit.undo", json!({}));
    let fillets: Vec<(u64, String)> =
        s.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Fillet { .. })).map(|f| (f.id, f.name.clone())).collect();
    let [(_, first), (second, _)] = fillets.as_slice() else { panic!("{fillets:?}") };
    for r in [1.179, 1.5, 1.2155] {
        run(&mut s, "parameters.change", json!({"name": "A1", "expression": r}));
        assert!(s.model.results.iter().all(|x| x.error.is_none()), "A1 {r}: {:?}", s.model.results);
        let said = s.model.results.iter().find(|x| x.id == *second).and_then(|x| x.warning.clone()).unwrap_or_default();
        assert!(said.contains(&format!("was removed whole by `{first}`, so it is not blended")), "A1 {r}: {said:?}");
        let (got, want) = (volume(&mut s), with_the_side_used_up(r));
        assert!(rel(got, want) < 1e-9, "A1 {r}: {got} against {want}");
    }
}
