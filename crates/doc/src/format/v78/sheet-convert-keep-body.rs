//! A Convert to Sheet Metal feature (`SheetConvert`, `SheetSurfaceConvert`) can save
//! `keep_body: true`: the body it converts stays beside the sheet as a body of its own, so one
//! body can be the template for several sheets. The sheet is now always a body the conversion
//! makes, its name kept in the feature's `body_names` (a conversion made with the body kept
//! saves `["<body> (2)", "<body>"]`: the sheet's name, then the kept body's), so turning the
//! option off or on later never renames the sheet or its faces. A conversion that does not keep
//! its body saves no `keep_body`, and its sheet has the body's name and the body's face names, as
//! before, so older designs need no step and open with the same bodies and faces. The last
//! release warns about the newer format number, opens what it can read and keeps the rest
//! (`crates/doc/src/newer_file.rs`): it converts the body in place, without a kept body.
