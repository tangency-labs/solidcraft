use super::*;

/// Volume and number of faces of P and of Q, the only bodies.
#[track_caller]
fn parts(s: &mut Session) -> [(f64, u64); 2] {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 2, "{m}");
    ["P", "Q"].map(|name| {
        let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no {name}: {m}"));
        assert_eq!(b["closed"], true, "{b}");
        (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
    })
}

/// #33638: `boss-on-cut-corner-0.69.0.sc`, saved by SolidCraft 0.69.0, holds two blocks of 20 x 20 x 10, P and
/// Q, each with a boss of 1 x 1 x 5 on top, 0.5 from two sides. P's upright edge there has a chamfer of 5 and
/// Q's a round of 6. Both cut away all the material the boss stands on, and 0.69.0 lost the boss without a word.
/// Then each block gets a hole of diameter 2 and depth 5 (`5 pi`) in its top, away from that corner.
///
/// 0.69.0 saved `4000 - 5^2 / 2 * 10` = 3875 for P and `4000 - (1 - pi / 4) * 6^2 * 10` for Q, less the holes.
/// The design opens like that and the note names both parts. After Undo the chamfer and the round are refused, so
/// each part is the block with its boss, `4000 + 5`, and the hole is still in its top.
#[test]
fn bosses_0_69_0_lost_under_a_chamfer_and_a_round_are_shown_as_saved_and_come_back_with_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boss-on-cut-corner-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let hole = 5.0 * PI;
    let holds = |s: &mut Session, when: &str, want: [(f64, u64); 2]| {
        let got = parts(s);
        assert!(got.iter().zip(&want).all(|(g, w)| rel(g.0, w.0) < 1e-9 && g.1 == w.1), "{when}: {got:?} against {want:?}");
    };
    // six sides, the chamfer or round, and the hole's wall and floor
    let saved = [(3875.0 - hole, 9), (4000.0 - (1.0 - PI / 4.0) * 360.0 - hole, 9)];
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    for name in ["P", "Q"] {
        assert!(said.contains(&format!("{name} came out differently")), "{said}");
    }
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    let failed: Vec<&str> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.as_str()).collect();
    assert_eq!(failed, ["Chamfer", "Round"], "{:?}", s.model.results);
    // six sides, the boss's five, and the hole's two
    holds(&mut s, "rebuilt", [(4005.0 - hole, 13); 2]);
}
