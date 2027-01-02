use super::*;

/// The design of `shell-outward-sealed-void-0.69.0.sc`: the 20 mm cube `[0, 20]^3` (Block), the
/// cube `[7, 13]^3` cut from inside it so it leaves a sealed void (Void), and a shell 1 outward
/// open at the top `z = 20` (Outward), as in solidcraft#33622.
fn hollow_block_shelled_outward(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "name": "Block"}));
    run(s, "solid.box", json!({"corner": [7, 7, 7], "length": 6, "width": 6, "height": 6, "operation": "cut", "name": "Void"}));
    run(s, "solid.shell", json!({"faces": [[10, 10, 20]], "thickness": 1, "direction": "outside", "name": "Outward"}));
}

/// Each body's volume, by name, in name order.
fn body_volumes(s: &mut Session) -> Vec<(String, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    let mut v: Vec<(String, f64)> =
        m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap())).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// solidcraft#33622: SolidCraft 0.69.0 saved `shell-outward-sealed-void-0.69.0.sc` from the
/// design above. The outward shell grows each wall away from the material, so the void's walls
/// grow 1 into it: the cup is `22 x 22 x 21 - 20^3 = 2164` and the void keeps a skin
/// `6^3 - 4^3 = 152` round a `4^3` void, two bodies. 0.69.0's app shell already built that
/// (its CLI measured Body1 2164 and Body1 (1) 152 when saving the fixture), even though
/// #33622 measured solidcore's single-pass executive filling the void (2380). This build
/// shells sealed voids outward shell by shell (the offset family's pending result version,
/// `offset-outward-shell-keeps-sealed-voids.txt`), so the saved shell is rebuilt once on open.
/// The rebuild is the same two bodies, so the open says nothing, leaves nothing unsaved, and
/// the design built fresh here has the same closed-form volumes.
#[test]
fn an_outward_shell_of_a_sealed_void_saved_by_0_69_0_keeps_the_void_hollow() {
    let want = [("Body1".to_string(), 2164.0), ("Body1 (1)".to_string(), 152.0)];
    let near = |got: &[(String, f64)], what: &str| {
        assert_eq!(got.len(), want.len(), "{what}: {got:?}");
        for ((n, v), (wn, wv)) in got.iter().zip(&want) {
            assert!(n == wn && rel(*v, *wv) < 1e-9, "{what}: {got:?} against {want:?}");
        }
    };
    let mut fresh = Session::default();
    hollow_block_shelled_outward(&mut fresh);
    near(&body_volumes(&mut fresh), "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-outward-sealed-void-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(&body_volumes(&mut opened), "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same two bodies: {said:?}");
    near(&body_volumes(&mut opened), "rebuilt");
}
