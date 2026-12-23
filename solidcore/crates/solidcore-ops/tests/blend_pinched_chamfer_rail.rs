//! T-7758: two pipes r 12.5 in a T, the vertical one's joint rounded and chamfered 5, then the
//! chamfer's rail on the vertical pipe rounded r 1. Where the pipes meet tangentially the
//! chamfer pinches out (its boundary there collapses to a point), so the round fades out at both
//! ends of its edge. It was refused, first as "limits the radius to 0 mm", then as a failed
//! surface. The edge is concave (the faces beside it meet inside the material), so a round of
//! it adds material, and a bigger ball sweeps a bigger section: the volume grows with the size.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test helpers

use serde_json::Value;
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::{session, Body, CheckLevel};
use solidcore_record::brep::Brep as Record;
use std::io::Read as _;

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

mod common;

use common::edge_at;

/// The reported body (the ticket's model, kept with the reporter's consent).
fn body() -> Body {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let gz = std::fs::File::open(format!(
        "{}/tests/data/t7758_round_on_pinched_chamfer.bodies.json.gz",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let mut records: Value = serde_json::from_str(&text).unwrap();
    let record: Record = serde_json::from_value(records["b898"].take()).unwrap();
    Body::from_record(&record, true).unwrap().0
}

/// The faces of `b`.
fn faces(b: &Body) -> usize {
    b.to_record().unwrap().0.faces.len()
}

#[test]
fn a_round_on_a_chamfer_rail_that_pinches_out_at_both_ends_builds() {
    let given = body();
    let (v0, f0) = (given.volume(1e-8).unwrap(), faces(&given));
    let edge = edge_at(&given, [-12.5, 0.0, 17.5]);
    let mut added = Vec::new();
    for r in [1.0, 2.0, 3.0] {
        let b = given.copy().unwrap();
        blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e}"));
        b.check_solid().unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        // one round face in place of the edge
        assert_eq!(faces(&b), f0 + 1, "r {r}: faces");
        added.push(b.volume(1e-8).unwrap() - v0);
    }
    assert!(
        added[0] > 0.0 && added[0] < added[1] && added[1] < added[2],
        "volume added by r 1, 2, 3: {added:?}"
    );
}
