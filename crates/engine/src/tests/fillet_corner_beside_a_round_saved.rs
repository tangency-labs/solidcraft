use super::*;

/// #45899: `fillet-corner-beside-a-round-0.79.0.sc`, saved by SolidCraft 0.79.0, is a 20.1 x 35.676 x 25
/// block with an upright edge rounded at 2.025 (Fillet1), and a fillet (Fillet2) of 35.676 and 20.099975
/// on the two top edges that meet at the opposite corner. The second radius is 0.000025 short of the other
/// edge's length. At the depth t both rounds are c = r - sqrt(r² - (r - t)²) off their sides, and what is
/// left of the section with its rounded corner, summed over the 25, is 11194.11392 mm³.
///
/// The design opens as saved. Built again, it is the same, or the note says that Fillet2 can't be
/// rebuilt and which edge would miss its round; the body stays as saved, and Undo shows it without Fillet2.
#[test]
fn a_corner_beside_a_round_saved_by_0_79_0_is_kept_and_says_why_it_is_refused() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-corner-beside-a-round-0.79.0.sc");
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or_default();
    let saved = 11_194.113_92;
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-6, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(rel(volume(&mut s), saved) < 1e-6, "kept as saved: {}", volume(&mut s));
    if said.is_empty() {
        return;
    }
    assert!(said.contains("Fillet2 can't be rebuilt in this version (") && said.contains("would be left without its round"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let without = 25.0 * (20.1 * 35.676 - (1.0 - PI / 4.0) * 2.025 * 2.025);
    assert!(rel(volume(&mut s), without) < 1e-7, "rebuilt without the fillet: {}", volume(&mut s));
}
