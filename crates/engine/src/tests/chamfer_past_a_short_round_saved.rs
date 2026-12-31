use super::*;

fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

#[track_caller]
fn holds(s: &mut Session, when: &str, want: f64) {
    let got = volume(s);
    assert!((got - want).abs() < 1e-5, "{when}: {got} against {want}");
}

fn failed(s: &Session) -> Vec<&str> {
    s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.as_str()).collect()
}

/// #45289: `chamfer-past-a-short-round-0.78.0.sc`, saved by SolidCraft 0.78.0, is the plate of the
/// issue with a chamfer of 4, which took 9.14 off the flat side, and a hole of radius 2 after it.
/// It opens as saved and the note says so. Undo shows the chamfer of 4: 3156.433092 by hand (the
/// kernel's `a_chamfer_past_a_short_arc_keeps_its_flat_on_to_the_next_arc`) less the hole.
#[test]
fn a_chamfer_0_78_0_made_too_deep_past_a_short_round_gets_its_size() {
    let mut s = opened("chamfer-past-a-short-round-0.78.0.sc");
    let saved = 2602.360_415_012_142;
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(failed(&s), [""; 0], "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 3156.433_092 - 24.0 * PI);
}

/// #45289: `chamfer-in-a-corner-on-a-round-0.78.0.sc`, saved by SolidCraft 0.78.0, has a chamfer of
/// 4.3221 in the corner between a wall and a round of radius 4.808 that a flat side follows, and a
/// hole of radius 2 after it. 0.78.0 filled 2014.887 where the chamfer has 206.589. No offsets
/// hold it, and it is refused now.
///
/// The design opens as saved and the note says so, and a further hole goes into the body as saved. After
/// Undo of both the chamfer says why it isn't built, and the part is the one without it, with
/// the first hole still there: the block less the outline (its polygon and the arc's segment, 59.92
/// degrees) and the hole.
#[test]
fn a_chamfer_0_78_0_made_wrong_on_a_round_and_refused_now_opens_as_saved() {
    let mut s = opened("chamfer-in-a-corner-on-a-round-0.78.0.sc");
    let (saved, height) = (62_633.958_472_730, 20.659_484_517_2);
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("K came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved);
    let hole = json!({"base": [20, -15, -1], "axis": [0, 0, 1], "radius": 1, "height": 60, "operation": "cut", "targets": ["K"]});
    run(&mut s, "solid.cylinder", hole);
    holds(&mut s, "a hole in the body as saved", saved - PI * height);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(failed(&s), ["Chamfer1"], "{:?}", s.model.results);
    let why = s.model.results.iter().find_map(|r| r.error.as_ref()).map(|e| format!("{e:?}")).unwrap_or_default();
    // (6 mm, which ends past the round, builds: so no largest size is named)
    assert!(why.contains("it ends on a round face, where no offset from that face holds it; it builds at a distance of 3.008 mm"), "{why}");
    holds(&mut s, "rebuilt without the chamfer", 60_619.029_935_867);
}
