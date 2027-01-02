//! A sketch link projecting a closed control-point spline saves `closed_control_spline: true`
//! (`Link::closed_control_spline`) so the projection stays closed across parallel and tilted
//! planes and uses the curve's true extent when viewed edge-on (#41738). Older designs need no
//! step: a link without `closed_control_spline` opens as `false` and keeps the previous open
//! reading (including edge-on), so saved curves and downstream features built from them continue
//! to follow edits. The last release warns about the newer format number, opens what it can read
//! and keeps what it cannot (`newer_file.rs`); it ignores `closed_control_spline` and projects
//! such a link as an open spline, so editing downstream features on a newly projected closed
//! control-point spline there can restore the saved body until reopened here.
