//! A long arch trimmed to a floor with Extend, in a design saved by SolidCraft 0.76.0.

use super::*;

/// Each body's area, smallest first.
fn areas(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut a: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["area_mm2"].as_f64().unwrap()).collect();
    a.sort_by(f64::total_cmp);
    a
}

/// #43240: `long-arch-trimmed-to-floor-0.76.0.sc`, saved by SolidCraft 0.76.0: an open arch, the
/// circle of radius 2 about the line x = z = 0 from 60° over the top to 120°, 100 long (y 0 to
/// −100), trimmed with Extend by the floor z = 0, x −15…15, y −110…10. Both ends stop √3 above the
/// floor, 60° round the circle from it. 0.76.0 brought one end down and left the other: the arch
/// 2 (π/3 + π/3) × 100. The two ends grown together share the 300° the arch leaves open, and
/// 0.76.0 held the second to what the first left of it once it had moved all of its first length,
/// which doesn't reach. This build brings both down (the split family's pending result version,
/// `split-arch-ends-share-their-turn.txt`): the half circle, 2π × 100. The floor loses the strip
/// x −2…2 under the arch along all of its 120 either way: 30 × 120 − 4 × 120 = 3120. Opened, the
/// design is shown as saved, the rebuild says it came out differently and keeps it, and Undo shows
/// it rebuilt as built fresh here.
#[test]
fn a_long_arch_trimmed_to_a_floor_saved_by_0_76_0_says_it_came_out_differently() {
    let saved = [400.0 * PI / 3.0, 3120.0];
    let rebuilt = [200.0 * PI, 3120.0];
    let near = |got: Vec<f64>, want: &[f64], what: &str| {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| rel(*g, *w) < 1e-6), "{what}: {got:?} against {want:?}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/long-arch-trimmed-to-floor-0.76.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(areas(&mut opened), &saved, "shown as 0.76.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(areas(&mut opened), &saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(areas(&mut opened), &rebuilt, "rebuilt as built here");
}
