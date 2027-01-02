use super::*;

/// Each body's name, volume and number of faces, in any order.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-5));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// `shell-thin-rounds-tangent-corner-0.69.0.sc`, saved by SolidCraft 0.69.0, is the Centre piece of
/// a puzzle cube: its upright edges rounded 5, its bottom two crossing cylinders of radius 18 with
/// one diagonal crossing rounded 5, and its bottom edges rounded 0.5. Shell1 opens its top with a
/// wall of the parameter `wall`. It was shelled at 0.6 mm in 0.69.0, then `wall` was changed to
/// 1 mm and the design saved. 0.69.0 refused that shell ("Face has Coincident Edges"): the chain of
/// 0.5 rounds, thinner than the wall, runs past a corner where two of the part's faces are tangent,
/// and the inner curve there had no clean end. So Centre was saved solid.
///
/// Rebuilt, the shell builds with a sharp inside corner there: 901.855 mm³, as this part's 1 mm
/// shell measures on this branch's kernel, and 50 faces, as at 0.6 mm (558.469 mm³ in 0.69.0 and
/// here alike). The kernel test `a_shell_past_a_chain_of_thin_rounds_meets_at_the_corner_of_a_tangent_edge`
/// checks that the topology is the same at 0.6, 0.8 and 1 mm: once every 0.5 round is gone the
/// cavity no longer changes shape with the wall.
///
/// The design opens as saved, then shows the shelled part, the note naming the step that builds now,
/// and Undo shows it as saved.
#[test]
fn a_shell_0_69_0_refused_past_thin_rounds_at_a_tangent_edge_builds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-thin-rounds-tangent-corner-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Centre", 2855.624420115141, 32)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Centre");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Centre", 901.855, 50)]);
}

/// #41139: `shell-box-one-upright-rounded-refused-0.73.0.sc`, saved by SolidCraft 0.73.0, is a
/// 60 x 40 x 25 block (Tray) with its upright edge at (0, 0) rounded 4 (Upright), its top edges
/// rounded 2 all the way round (Rim), and a shell that opens its bottom (Hollow) with a wall of the
/// parameter `wall`. It was shelled at 3 mm, then `wall` was changed to 6 mm and the design saved.
/// 0.73.0 refused that shell ("a face's offset collapses onto a line or point"): over the three
/// sharp upright edges the top rounds meet at mitres, and the kernel took a rim of rounds off the
/// cavity only where all its joins were tangent. So Tray was saved solid.
///
/// The outside is `59232 + 64/3 + 184 pi - (1 - pi/4)(1144/3 + 4 pi)` by its level sections (the
/// kernel test `shell_with_only_some_uprights_rounded_under_a_thinner_top_round` derives it), with
/// 12 faces. Rebuilt, the cavity is the box 48 x 28 x 19 with sharp corners, and the tray has 17
/// faces: the bottom gone, the rim under the walls and the cavity's 5 faces added.
///
/// The design opens as saved, then shows the shelled tray, the note naming the step that builds now,
/// and Undo shows it as saved.
#[test]
fn a_shell_0_73_0_refused_on_a_box_with_one_upright_rounded_builds() {
    use std::f64::consts::PI;
    let outside = 59_232.0 + 64.0 / 3.0 + 184.0 * PI - (1.0 - PI / 4.0) * (1144.0 / 3.0 + 4.0 * PI);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-box-one-upright-rounded-refused-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Tray", outside, 12)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Tray");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Tray", outside - 48.0 * 28.0 * 19.0, 17)]);
}
