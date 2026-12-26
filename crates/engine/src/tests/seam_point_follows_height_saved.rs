use super::*;

/// #34998: `seam-point-follows-height-0.69.0.sc`, saved by SolidCraft 0.69.0, is a cylinder of radius 10
/// whose height is the parameter H, 20, with a construction point P a quarter of the way up its seam.
/// The seam is where the round side closes on itself: it bounds that one face twice, so it is no
/// ordinary edge to measure, and a lookup that can't find it again would lose the point.
///
/// The design opens as it was saved with nothing to say, P is at `H / 4`, and it follows H to 30.
#[test]
fn a_point_0_69_0_placed_on_a_cylinders_seam_is_found_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/seam-point-follows-height-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &Session, when: &str, height: f64| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
        let points = crate::view::construction_points(s);
        let p = points.iter().find(|p| p.1 == "P").unwrap_or_else(|| panic!("{when}: no point P")).2;
        assert!((p.z - height / 4.0).abs() < 1e-9 && (p.x * p.x + p.y * p.y - 100.0).abs() < 1e-8, "{when}: {p:?}");
    };
    holds(&s, "shown as saved", 20.0);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&s, "computed again", 20.0);
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "30"}));
    holds(&s, "H = 30", 30.0);
}
