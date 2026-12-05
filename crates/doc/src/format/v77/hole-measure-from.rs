//! A Hole feature can save `"measure_from": "position"` (#21556): its `depth` and a counterbore's
//! `cb_depth` are measured from the hole's `position` along its axis instead of from the face it
//! enters (with `to`, the hole ends at the To Object and only `cb_depth` is measured from the
//! position). A hole measured from its entry face, as every hole was, saves no `measure_from`, so
//! an older design needs no step and saves the same bytes. The last release (0.53.0) warns about
//! the newer format number and names this change among those it doesn't know
//! (`crates/doc/src/newer_file.rs`). Its typed reading leaves the field out, so it measures the
//! depths from the entry face (a hole that started above or inside the material comes out deeper or
//! shallower by that distance), and saving puts `measure_from` and the format number back as they
//! came.
