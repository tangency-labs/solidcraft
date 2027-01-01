use super::*;

/// `round-reduced-over-two-holes-0.69.0.sc`, saved by SolidCraft 0.69.0, is a block 20 mm high with
/// an arc of radius 20 for one side, 75 degrees to each side of its middle, and two holes close
/// behind the arc. The arc's top edge is rounded with 12 mm and "reduce to fit", which 0.69.0 made
/// 7 mm, and the block is shelled 0.5 mm.
///
/// Rounds over a hole beside a long arc build in more cases since #36005, and on this part a new
/// round fits at 7.8 mm, where the shell fails. The saved round keeps its 7 mm, so the design opens
/// with nothing to say and exactly as it was saved: 2029.0696687 mm3, as 0.69.0 measures it.
#[test]
fn a_round_reduced_by_0_69_0_over_two_holes_keeps_its_size_and_its_shell() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-reduced-over-two-holes-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let block = &m["bodies"][0];
        assert!(m["bodies"].as_array().unwrap().len() == 1 && block["name"] == "A", "{when}: {m}");
        assert!(block["closed"] == true && block["faces"] == 25, "{when}: {m}");
        // The app measures 0.69.0's own body here too, so only the integral's rounding differs.
        assert!(rel(block["volume_mm3"].as_f64().unwrap(), 2029.0696687116113) < 1e-7, "{when}: {m}");
    };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
}
