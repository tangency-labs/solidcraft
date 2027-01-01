use super::*;

/// #36481: `coil-touching-rod-joined-0.69.0.sc`, saved by SolidCraft 0.69.0: a round wire of
/// radius 1 coiled at radius 12, 0.2 turns at pitch 4, joined to a rod of radius 11 and length
/// 4.8 that it touches from outside along one helix, and the rod's top rim rounded by 0.5. The
/// two meet only along a line, so the join leaves them two bodies. The contact is now that helix
/// in closed form (the families' pending result versions,
/// `*-coil-touches-its-rod.txt`). Opened, the part is shown as saved and rebuilt once as the same
/// solids, with nothing said and nothing unsaved, and the round still finds its edge.
///
/// By hand: the wire's section square to the axis rises 0.8, so the wire holds `0.8 pi`; the round takes
/// the corner outside a quarter circle, `r^2 (1 - pi / 4)`, once round the axis at its centroid,
/// `r (10 - 3 pi) / (3 (4 - pi))` in from the rim.
#[test]
fn a_coil_joined_to_the_rod_it_touches_saved_by_0_69_0_reopens_as_the_same_solids() {
    let r: f64 = 0.5;
    let corner = r * r * (1.0 - PI / 4.0) * 2.0 * PI * (11.0 - r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)));
    let want = [(PI * 121.0 * 4.8 - corner, 4), (0.8 * PI, 3)];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/coil-touching-rod-joined-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let is = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let mut got: Vec<(f64, u64)> =
            m["bodies"].as_array().unwrap().iter().map(|b| (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())).collect();
        got.sort_by(|a, b| b.0.total_cmp(&a.0));
        assert!(got.len() == 2 && got.iter().zip(&want).all(|(g, w)| (g.0 - w.0).abs() < 1e-7 && g.1 == w.1), "{when}: {got:?} against {want:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    };
    is(&mut opened, "shown as saved");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    is(&mut opened, "rebuilt");
}

/// #36481: `coil-touching-rod-cut-0.69.0.sc`, saved by SolidCraft 0.69.0: one turn of a round wire
/// (radius 0.6509045038526445, middle at radius 12.3530954961473555, pitch 2.2842258871978993) cut
/// out of a rod of radius 13.004 that it touches from inside, and the rod's top rim rounded by
/// 0.3. The check refuses what the contact's exact helix gives here, so the cut is built as it was
/// before. Opened and rebuilt it is the saved solid, and the round still finds its edge.
///
/// By hand: the wire's section square to the axis rises one pitch, and the round takes the corner
/// as in the join above.
#[test]
fn a_coil_cut_out_of_the_rod_it_touches_saved_by_0_69_0_reopens_as_the_same_solid() {
    let (rod, height, wire, pitch): (f64, f64, f64, f64) = (13.004, 5.586034894903189, 0.6509045038526445, 2.2842258871978993);
    let r: f64 = 0.3;
    let corner = r * r * (1.0 - PI / 4.0) * 2.0 * PI * (rod - r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI)));
    let want = PI * (rod * rod * height - wire * wire * pitch) - corner;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/coil-touching-rod-cut-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let is = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}");
        let (volume, faces) = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
        assert!((volume - want).abs() < 1e-5 && faces == 7, "{when}: {volume} in {faces} faces, want {want} in 7");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    };
    is(&mut opened, "shown as saved");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    is(&mut opened, "rebuilt");
}
