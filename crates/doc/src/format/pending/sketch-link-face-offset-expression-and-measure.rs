//! An offset curve's link (`face_offset`, `surface.offset_curve`) can save two more fields
//! (#34047): `distance_expr`, the expression its `distance` was typed as when it names a
//! parameter (the document evaluates it into `distance` before the link is read, so the curve
//! follows the parameter), and `measure: "straight"` for a distance measured in a straight line
//! instead of along the face. Older designs have neither: their offset curves keep the distance
//! saved and are measured along the face, as before, so nothing in them is rewritten. The last
//! release opens a design that has them with a warning about the newer format naming the fields
//! it does not know; it reads the link without them (its curve keeps the distance last saved and
//! is measured along the face) and saves them back as they came (`crates/doc/src/newer_file.rs`).
