//! A join, pattern, or mirror made by this build saves `name_kept_by` (#37253), as cuts do: `[]`
//! until it first keeps pieces of one body apart, then the piece that kept the body's name, its
//! largest. Older designs have no such field on these features and keep naming the pieces by their
//! faces (`lineage::order_lumps`), so no step is needed. The last release opens a design that has
//! the field with a warning about the newer format, ignores it on a join, and may give the name to
//! another piece.
