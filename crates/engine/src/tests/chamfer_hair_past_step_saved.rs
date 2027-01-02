use super::*;

/// The block of both designs: 14.177 high, its front set back by 0.8 from x = 11.526 on.
const BLOCK: f64 = (18.197 * 21.282 - (18.197 - 11.526) * 0.8) * 14.177;

/// The block with a chamfer of 0.80011 on its top front edge, a hair larger than the step beside it
/// (#40957): `d^2 / 2` less along the edge.
const CHAMFERED: f64 = BLOCK - 0.5 * 0.800_113_461_157_395_9 * 0.800_113_461_157_395_9 * 11.526;

fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

fn is_chamfered(s: &mut Session, when: &str) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    let got = volume(s);
    assert!((got - CHAMFERED).abs() < 2e-6, "{when}: {got}");
}

/// Saved by SolidCraft 0.72.0, which made the chamfer; 0.73.0 refused it when the design was
/// opened. It opens as saved, checks as the same part, and builds again.
#[test]
fn a_chamfer_0_72_0_made_a_hair_larger_than_the_step_beside_it_still_builds() {
    let mut s = opened("chamfer-hair-past-step-0.72.0.sc");
    is_chamfered(&mut s, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    is_chamfered(&mut s, "checked");
    run(&mut s, "timeline.compute_all", json!({}));
    is_chamfered(&mut s, "computed again");
}

/// Saved by SolidCraft 0.73.0 with the chamfer refused (its size is the parameter `c`, made larger
/// after the chamfer): it opens as saved, the note says that it came out differently, and Undo
/// shows it with its chamfer.
#[test]
fn a_chamfer_0_73_0_refused_as_larger_than_the_step_builds_on_opening() {
    let mut s = opened("chamfer-hair-past-step-refused-0.73.0.sc");
    assert!((volume(&mut s) - BLOCK).abs() < 2e-6, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    is_chamfered(&mut s, "rebuilt");
}
