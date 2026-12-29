use super::*;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "Q" && bodies[0]["closed"] == true && bodies[0]["faces"] == faces, "{when}: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {m}");
}

/// Opens `fillet-tapered-chain-<name>-0.70.0.sc`, looks at the body it shows, and gives the design and
/// what its check says.
fn opened(name: &str, volume: f64, faces: u64) -> (Session, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/fillet-tapered-chain-{name}-0.70.0.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", volume, faces);
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// #37955: a tapered prism with all nine edges of its end rounded by 1 mm, saved by SolidCraft
/// 0.70.0 with 21 faces and then cut by a box inside it. The same solid now has 19 faces.
///
/// The design opens as saved. Only the division of the surface changes, so the recheck uses the
/// rebuilt solid without reporting a change to Q.
#[test]
fn a_tapered_chain_0_70_0_rounded_into_21_faces_opens_as_saved() {
    let volume = 20354.69928;
    let (mut s, said) = opened("21-faces", volume, 21);
    assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", volume, 19);
}

/// #38625: the 2.5 mm round that used to be refused builds again. The nine edges now
/// make eleven round faces instead of nine. The following 8 mm box cuts 0.52 mm into
/// the end at y = -3.48, removing 33.28 mm³ from the rounded prism.
#[test]
fn a_tapered_chain_0_70_0_rounded_at_2_5_mm_rebuilds_with_the_cut_after_it() {
    let volume = 39_203.537_02 - 8.0 * 8.0 * 0.52;
    let (mut s, said) = opened("refused", volume, 23);
    assert!(said.is_empty(), "{said}");
    for name in ["Fillet3", "Box1"] {
        let result = s.model.results.iter().find(|r| r.name == name).expect("feature in the saved design");
        assert!(result.error.is_none() && result.warning.is_none(), "{result:?}");
    }
    holds(&mut s, "rebuilt", volume, 25);
}
