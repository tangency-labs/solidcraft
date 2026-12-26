use super::*;

/// #35840: `inside-out-cavity-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported STEP file: a
/// block 10 x 40.96 mm under a spline lid of 4097 poles, `z = 10 + 4t(1 - t)` along its length, with
/// a 4 mm cube cavity whose faces are written pointing out of the cavity. 0.69.0 couldn't settle
/// which way the outer shell faces, left the cavity as written and added its volume.
///
/// The lid is 10 + 4/6 mm high on average, so the block holds `409.6 * (10 + 2/3)` without the
/// cavity. The design is first shown as saved, 64 mm3 too much; once rebuilt it has the 64 mm3 taken
/// away. Every face lies where it did, only the cavity's face the other way, and the note says so by
/// the two volumes (#37070).
#[test]
fn an_inside_out_cavity_saved_by_0_69_0_is_taken_away_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/inside-out-cavity-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let holds = |s: &mut Session, when: &str, volume: f64| {
        let m = run(s, "inspect.measure", json!({}));
        let block = &m["bodies"][0];
        assert!(m["bodies"].as_array().unwrap().len() == 1 && block["name"] == "lid block", "{when}: {m}");
        assert!(block["closed"] == true && block["faces"] == 12, "{when}: {m}");
        assert!(rel(block["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}, {volume}: {m}");
    };
    let (block, cavity) = (10.0 * 40.96 * (10.0 + 2.0 / 3.0), 64.0);
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", block + cavity);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("lid block came out differently") && said.contains("volume 4433.067 mm³ saved, 4305.067 mm³ rebuilt"), "{said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", block - cavity);
}
