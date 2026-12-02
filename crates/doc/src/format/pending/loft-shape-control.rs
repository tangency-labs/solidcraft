//! A loft's shape control (#16528). A solid loft (`Loft`) and a surface loft (`SurfaceLoft`) save
//! `connectors`: a list of `{points: [...]}`, one point on every section in section order, each
//! `{curve: <sketch curve id>, at: <fraction of the curve's own parameter>}` (or `{edge: <index
//! into the section's edges>, at}`); the loft's walls join those points. Both also save `leave`:
//! two entries, the first section's and the last's, each `null` or `{angle: <degrees>,
//! strength}`, how the loft leaves its first section and arrives at its last. Both fields are
//! left out when empty, so a loft without them saves exactly as before, and an older design reads
//! as the loft it always was.
//!
//! The last release opens a design that has them with a warning about the newer format. Its typed
//! reading skips the two fields it does not know (the feature types do not refuse unknown
//! fields), so its lofts build as they did before shape control; it notices the skipped fields by
//! comparing the file with what it read, names them in the warning, and writes them back when the
//! design is saved (`crate::newer_file`). No rewrite step: there is nothing to change in older
//! designs.
