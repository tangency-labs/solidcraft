//! A `stitch` feature saves `join_solids`, only when true: solids that meet over whole flat faces,
//! as the two halves of a body cut by a plane do, are sewn into one solid without those faces.
//! Older designs need no transformation: without the field each solid keeps its faces, as before.
//! The last release warns about the newer format, leaves the touching solids apart in the one body
//! and keeps the field it cannot read when saving.
