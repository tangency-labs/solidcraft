//! A `SurfaceFillet` feature (Surface Fillet) may save a hold line: `"hold": {"sketch": <id>,
//! "curves": [...]}`, a chain of sketch curves (as a sweep's guide rail saves them) on the first
//! surface that the round meets it along, its radius varying to do so (#30367). A design saved
//! before has no `hold`, and its fillets keep their one radius. The last release warns about the
//! newer format number, opens what it can read and keeps the rest.
