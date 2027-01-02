//! A Fillet's tangent chain through a turn of exactly its 2 degrees, in a design saved by
//! SolidCraft 0.76.0.

use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::PI;

/// The Slab's volume and how many rounds (cylinders) it has.
fn slab(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({"bodies": ["Slab"]}));
    let body = &m["bodies"][0];
    (body["volume_mm3"].as_f64().unwrap(), body["face_types"]["cylinder"].as_u64().unwrap_or(0))
}

/// `fillet-chain-floors-two-degrees-0.76.0.sc`, saved by SolidCraft 0.76.0 (#44025): two floors
/// 50 x 60 x 4 and a wall 3 thick and 22 high on the edge between them, the right floor turned
/// down by a = 2 degrees about that edge, combined left, wall, right, then a Midsurface, a Thicken
/// of it by 1, half each way, and a Fillet of r = 0.2 with Tangent Chain on, picked on the front
/// edge of the left floor's underside. That edge and the right floor's turn by exactly a where they
/// meet, the most a chain runs on through. 0.76.0 measured the turn a rounding past a and rounded
/// the left floor alone.
///
/// The slab is 2·50·60 + 60·(21.5 + tan a·(1/2 − tan(a/2)/2)²/2) mm³: the floors mitred about the
/// line they share, and the wall above them, longer under its right half where the turned floor's
/// top falls away from z = 1/2, by tan a·(x − tan(a/2)/2) past the top's crease. Each underside
/// front edge runs L = 50 − tan(a/2)/2 from its floor's end to the mitre, and a round takes
/// A = (1 − π/4) r² from each unit of an edge's length: the left floor's alone, A·L. Rounded on
/// through the mitre, the round is two prisms of section A mitred, whose centroid lies
/// c = r (10 − 3π)/(12 − 3π) in from each face, on the outside of the bend: by Pappus,
/// A·(2L + 2c tan(a/2)).
///
/// The design opens as saved. Its rebuild says the slab came out differently and keeps it as saved,
/// and Undo shows it rebuilt, with both floors rounded.
#[test]
fn a_fillet_chain_through_a_two_degree_turn_saved_by_0_76_0_keeps_its_one_round() {
    let a = 2.0_f64.to_radians();
    let (tan, tan_half) = (a.det_tan(), (a / 2.0).det_tan());
    let under_wall = 0.5 - 0.5 * tan_half;
    let whole = 6000.0 + 60.0 * (21.5 + tan * under_wall * under_wall / 2.0);
    let (r, length) = (0.2, 50.0 - 0.5 * tan_half);
    let section = (1.0 - PI / 4.0) * r * r;
    let centroid = r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI);
    let one = whole - section * length;
    let both = whole - section * (2.0 * length + 2.0 * centroid * tan_half);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-chain-floors-two-degrees-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (saved, rounds) = slab(&mut s);
    assert!(rounds == 1 && rel(saved, one) < 1e-9, "shown as saved: {rounds} rounds, {saved} against {one}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    let (kept, rounds) = slab(&mut s);
    assert!(rounds == 1 && rel(kept, one) < 1e-9, "kept as saved: {rounds} rounds, {kept} against {one}");

    run(&mut s, "edit.undo", json!({}));
    let (rebuilt, rounds) = slab(&mut s);
    assert!(rounds == 2 && rel(rebuilt, both) < 1e-9, "rebuilt: {rounds} rounds, {rebuilt} against {both}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
