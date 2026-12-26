use super::*;

/// solidcraft#40473: `corner-of-another-body-0.72.0.sc`, saved by SolidCraft 0.72.0, has a
/// construction point picked on a corner of `A` and a Scale of `K` by 2 about it. With `A`
/// suppressed, 0.72.0 put the point on the corner of `B` at (20, 4, 4) and scaled `K` about that, so
/// that it starts at x = 380. The design opens as saved, the rebuild names the step that asks for a
/// new pick, and Undo shows `K` as the features make it now, not scaled.
#[test]
fn a_part_0_72_0_scaled_about_another_bodys_corner_is_named_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/corner-of-another-body-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let starts_at = |s: &Session| s.model.state().body("K").unwrap().body.exact_bounds().unwrap().min.x;
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((starts_at(&s) - 380.0).abs() < 1e-6, "shown as saved: {}", starts_at(&s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("X can't be rebuilt in this version (") || said.contains("K came out differently"), "{said}");
    assert!((starts_at(&s) - 380.0).abs() < 1e-6, "kept as saved: {}", starts_at(&s));
    run(&mut s, "edit.undo", json!({}));
    assert!((starts_at(&s) - 200.0).abs() < 1e-6, "the rebuild: {}", starts_at(&s));
    let error = |name: &str| s.model.result(s.doc.find_feature(name).unwrap().id).unwrap().error.clone().unwrap_or_default();
    assert!(error("Pt").contains("reselect it"), "{}", error("Pt"));
    assert!(!error("X").is_empty());
}
