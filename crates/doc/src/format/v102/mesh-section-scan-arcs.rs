//! A sketch link to a flat-shaded mesh section saves `scan_fit: true` (`Link::scan_fit`) so its
//! loose fit keeps rounded corners as arcs on noisy meshes (#34018). Older designs need no step:
//! a link without `scan_fit` opens as `false` and keeps the previous fit, so saved curves and
//! downstream features built from them continue to follow edits. The last release warns about the
//! newer format number, opens what it can read and keeps what it cannot (`newer_file.rs`); it
//! ignores `scan_fit` and fits such a link with the old fitter, so editing downstream features on
//! a newly linked noisy section there can restore the saved body until reopened here.
