//! A body written to `.smb` and read back gives a valid record.
//!
//! A round tube 40 x 3, 600 high, standing at (0, 500), as the app's kernel builds it (a
//! cylinder less a cylinder; `data/tube_d40_at_0_500.record.json`). The read's trim cover
//! bounds each kept trim's distance from its edge, plus a cylinder's distance from its net
//! (`cone_residual`). That residual cuts the sweep direction at the net's knots and the polar
//! circle's, here a ulp apart (94.24777960769374 and ...376 on the outer cylinder): the
//! piece between them is a ulp wide, its middle rounds onto the polar knot, whose span starts
//! there and so does not hold the piece, and the piece took the loose bound (1.22e3). The
//! cover raised the four circle edges to it and `to_record` refused their tolerance. The trims
//! lie within 2e-13 of their edges (MEASURED); the same tube at (0, 0) read back unraised.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test

use solidcore_ops::Body;
use solidcore_record::brep::Brep as Record;

#[test]
fn a_tube_read_back_from_smb_keeps_its_tolerances_and_gives_a_valid_record() {
    let record: Record =
        serde_json::from_str(include_str!("data/tube_d40_at_0_500.record.json")).unwrap();
    let (body, _) = Body::from_record(&record, true).unwrap();
    let read = Body::from_smb(body.to_smb(true).unwrap(), true).unwrap();
    let (back, _) = read.to_record().unwrap();
    back.validate().unwrap();
    let largest = back
        .edges
        .iter()
        .map(|e| e.tolerance)
        .chain(back.vertices.iter().map(|v| v.tolerance))
        .fold(0.0_f64, f64::max);
    assert!(
        largest <= record.tolerance,
        "the read raised a tolerance to {largest:e} (the record's is {:e})",
        record.tolerance
    );
}
