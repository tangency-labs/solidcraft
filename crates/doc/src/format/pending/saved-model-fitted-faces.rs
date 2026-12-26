//! A saved model's body may name the faces its record holds as a net fitted to an offset the
//! kernel did not keep as its definition (`fitted_faces`: `[face, tolerance]` pairs, the face's
//! index in that body's face order and the tolerance its net is fitted to; #32919): an offset
//! face whose offset has no certified sheet it can keep (a crease inside its base, or a knot where the
//! base is only C0, unless it is a face of revolution), or one of a Surface Offset saved without
//! `keeps_definition` (`offset-keeps-definition.rs`). Every other offset face keeps its offset in the record.
//! Older designs need no transformation: a saved model without the field names no fitted face,
//! and the face reads as the plain spline it is until the design is evaluated again. The last
//! release warns about the newer format number and keeps what it can't read
//! (`crates/doc/src/newer_file.rs`).
