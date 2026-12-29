//! Fillets with Keep Edges, in designs saved by SolidCraft 0.75.0.

use super::*;
use solidcraft_math::det::DetMath;
use std::f64::consts::PI;

/// Every body's volume, in the order of the bodies.
#[track_caller]
fn hold(s: &mut Session, when: &str, want: &[f64]) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| rel(*g, *w) < 1e-6), "{when}: {got:?}, not {want:?}");
}

fn open(name: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}-0.75.0.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The Fillet's warning.
fn warning(s: &Session) -> String {
    let fillet = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Fillet { .. })).unwrap().id;
    s.model.result(fillet).and_then(|r| r.warning.clone()).unwrap_or_default()
}

/// `fillet-wider-than-its-faces-0.75.0.sc`, saved by SolidCraft 0.75.0: a bar 80 long and 5 x 5 with one
/// edge rounded by 10 with Keep Edges, wider than both its faces. The round's axis is 5 outside the two
/// far sides, so its section is what the circle leaves inside the square, `25 pi / 3 + 25 - 25 sqrt(3)`.
/// 0.75.0 rolled past both far edges and said nothing.
///
/// It opens as saved, and built again it is the same part. Now the Fillet says it couldn't keep the edge.
#[test]
fn a_round_wider_than_its_faces_saved_by_0_75_0_stays_and_says_so() {
    let mut s = open("fillet-wider-than-its-faces");
    let want = [80.0 * (25.0 * PI / 3.0 + 25.0 - 25.0 * 3f64.sqrt())];
    hold(&mut s, "shown as saved", &want);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    hold(&mut s, "checked again", &want);
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    hold(&mut again, "built from nothing", &want);
    assert!(warning(&again).contains("Couldn't keep the edge here"), "{:?}", warning(&again));
}

/// `fillet-over-three-bars-0.75.0.sc`, saved by SolidCraft 0.75.0: one Fillet of 6 with Keep Edges on an
/// edge of each of three bars, 80 long, 10 wide and 5 high. The round's axis is 1 below the bar. Kept,
/// the round ends on the far edge, `sqrt(6^2 - 1)` from its axis. Rolled past, its axis is 6 from the
/// side. Under the round lies `(sqrt(35) + 36 asin(sqrt(35) / 6)) / 2 - sqrt(35)` of the section, and
/// beside it 5 times what is left of the width. 0.75.0 kept the first bar's edge and rolled past the
/// other two.
///
/// It opens as saved, the rebuild says that the bars came out differently and keeps them, and Undo
/// keeps the edge on all three.
#[test]
fn a_fillet_over_three_bars_saved_by_0_75_0_is_kept_and_keeps_every_edge_on_undo() {
    let mut s = open("fillet-over-three-bars");
    let half = 35f64.sqrt();
    let under = (half + 36.0 * (half / 6.0).det_asin()) / 2.0 - half;
    let (kept, past) = (80.0 * (5.0 * (10.0 - half) + under), 80.0 * (5.0 * 4.0 + under));
    hold(&mut s, "shown as saved", &[kept, past, past]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    hold(&mut s, "kept as saved", &[kept, past, past]);
    run(&mut s, "edit.undo", json!({}));
    hold(&mut s, "rebuilt", &[kept; 3]);
    assert_eq!(warning(&s), "");
}
