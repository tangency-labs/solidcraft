//! A Split Body made by this build saves `name_kept_by` (#39553), as cuts and joins do: `[]` until it
//! first splits its body, then the piece that kept the body's name, its largest. The piece is saved as
//! its place among the pieces the tool gives (`[[id, "piece:1"]]`, `id` the feature that made the
//! body) or, of more than two pieces, as a face name the body had that only that piece holds. It stays
//! `[]` where `keep_name_at` or a whole solid as the tool says which piece keeps the name. Older
//! designs have no such field on a Split Body, and their pieces keep the names they have, so no step
//! is needed. The last release opens a design that has the field with a warning about the newer
//! format, ignores the field and may give the name to another piece.
