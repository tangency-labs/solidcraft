use super::*;
use std::f64::consts::PI;

/// Checks the areas of the two sheets, Moved (two faces, in `shells` shells) and Later (one face).
#[track_caller]
fn check(s: &mut Session, when: &str, shells: u64, moved: f64, later: f64) {
    let m = run(s, "inspect.measure", json!({"bodies": ["Moved", "Later"]}));
    assert_eq!(m["body_count"], 2, "{when}: {m}");
    for (name, faces, shells, area) in [("Moved", 2, shells, moved), ("Later", 1, 1, later)] {
        let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap();
        let kernel = &b["kernel"];
        assert_eq!((kernel["faces"].as_u64(), kernel["shells"].as_u64()), (Some(faces), Some(shells)), "{when}: {b}");
        assert!(rel(b["area_mm2"].as_f64().unwrap(), area) < 1e-9, "{when}: {b} against {area}");
    }
}

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// Opens `file`, whose two moved faces 0.70.0 left apart: it is shown and kept as saved, the rebuild
/// says that both sheets came out differently, and Undo shows them joined. `apart` and `joined` are
/// the areas of Moved and Later.
fn left_apart_is_kept_and_joins_on_undo(file: &str, apart: (f64, f64), joined: (f64, f64)) {
    let mut s = open(file);
    check(&mut s, "shown as saved", 2, apart.0, apart.1);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Moved") && said.contains("Later") && said.contains("Undo"), "{said}");
    check(&mut s, "kept as saved", 2, apart.0, apart.1);
    run(&mut s, "edit.undo", json!({}));
    check(&mut s, "rebuilt", 1, joined.0, joined.1);
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
}

/// #36774: `surface-offset-far-cylinder-apart-0.70.0.sc` and `surface-offset-cylinder-at-550-apart-0.70.0.sc`,
/// saved by SolidCraft 0.70.0: a cylinder of radius 12, 25 high, 13 m out in the one and at x = 550 in
/// the other, its side and top offset together by 3 (Moved), then the moved top offset by 5 (Later).
/// 0.70.0 left the side (2π 15 · 25) and the top (π 12²) apart. Joined, both reach their common rim:
/// 2π 15 · 28 and π 15², and Later has that larger top.
#[test]
fn a_far_cylinders_faces_0_70_0_left_apart_are_kept_and_join_when_rebuilt() {
    let apart = (2.0 * PI * 15.0 * 25.0 + PI * 144.0, PI * 144.0);
    let joined = (2.0 * PI * 15.0 * 28.0 + PI * 225.0, PI * 225.0);
    for file in ["surface-offset-far-cylinder-apart-0.70.0.sc", "surface-offset-cylinder-at-550-apart-0.70.0.sc"] {
        left_apart_is_kept_and_joins_on_undo(file, apart, joined);
    }
}

/// #36774: the same design 8.8 m out, at a place where 0.70.0 did join the two faces. It opens and
/// rebuilds as saved, with nothing said.
#[test]
fn a_far_cylinders_faces_0_70_0_joined_open_and_rebuild_as_saved() {
    let mut s = open("surface-offset-far-cylinder-joined-0.70.0.sc");
    let joined = (2.0 * PI * 15.0 * 28.0 + PI * 225.0, PI * 225.0);
    check(&mut s, "shown as saved", 1, joined.0, joined.1);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    check(&mut s, "rebuilt", 1, joined.0, joined.1);
}

/// #37853: `surface-offset-far-hole-apart-0.70.0.sc`, saved by SolidCraft 0.70.0: a cylinder of
/// radius 16, 25 high, 13 m out, with a hole of radius 10, the hole's wall and the ring round its mouth
/// offset together by 2 (Moved), then the moved ring offset by 5 (Later). 0.70.0 left the wall
/// (2π 8 · 25) and the ring (π (16² - 10²)) apart. Joined, they reach their common rim: 2π 8 · 27
/// and π (16² - 8²).
#[test]
fn a_far_holes_wall_and_mouth_0_70_0_left_apart_are_kept_and_join_when_rebuilt() {
    let apart = (2.0 * PI * 8.0 * 25.0 + PI * 156.0, PI * 156.0);
    let joined = (2.0 * PI * 8.0 * 27.0 + PI * 192.0, PI * 192.0);
    left_apart_is_kept_and_joins_on_undo("surface-offset-far-hole-apart-0.70.0.sc", apart, joined);
}
