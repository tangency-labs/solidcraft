//! A cut made by this build that first splits one body saves a second entry for the body in
//! `name_kept_by` (#43524), after the face the cut made on the piece that kept the body's name: the
//! least name of a face the body had that only that piece holds (`[[id, "F3:side:l4"], [id,
//! "F1:-x"]]`), where there is one. The piece is found by it only where no piece has the face the
//! cut made any more, as after the cut's outline is drawn anew. Older designs have one entry for the
//! body, and their cuts find the piece as they did, so no step is needed. The last release opens a
//! design that has the second entry with a warning about the newer format and finds no piece by it:
//! it finds the piece by the first entry as this build does, and where no piece has that face any
//! more it names the pieces by their faces, as it does in its own designs.
