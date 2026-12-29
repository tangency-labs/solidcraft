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
/// The design opens as saved, the note says Centre came out differently, and Undo shows the shelled
/// part.
#[test]
fn a_shell_0_69_0_refused_past_thin_rounds_at_a_tangent_edge_builds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-thin-rounds-tangent-corner-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Centre", 2855.624420115141, 32)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Centre came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(
        s.model.results.iter().all(|r| r.error.is_none()),
        "{:?}",
        s.model.results.iter().map(|r| (&r.name, &r.error, &r.warning)).collect::<Vec<_>>()
    );
    holds(&mut s, "rebuilt", &[("Centre", 901.855, 50)]);
}
