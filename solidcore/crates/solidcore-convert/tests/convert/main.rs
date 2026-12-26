//! Run the record conversion tests together so the kernel links once for these
//! five modules (#14926). For example, run the B-rep tests with
//! `cargo test -p solidcore-convert --test convert brep::`.
//!
//! Keep `round_trip.rs` in its own executable. It runs a child process with
//! `--exact geometry_depth_is_bounded`, which needs the unqualified test name.

mod brep;
mod corpus;
mod flat_parity;
mod issue_3185_label_margins;
mod order_pieces;
#[path = "../../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;
