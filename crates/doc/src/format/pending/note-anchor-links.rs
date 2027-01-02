//! Save what each note's anchor is linked to (`link`, #34414, RFC 0025 section 4.1): a face, an edge or a
//! corner by persistent name, or a body, a construction plane or a feature, so the note follows the
//! model. It is left out for a note at a point in space. Older designs' notes have none and open
//! exactly as before, each at its saved point, and nothing is rewritten. The last release warns
//! about the newer format, shows each note at its saved anchor, the place it was last found, and
//! keeps the link it cannot read when saving. An anchor moved there goes back to what the note is
//! linked to when this version opens the design: the link decides, and `anchor` is only its last place.
//!
//! The model cache keeps with each body what its Aligns did to the frame a note's place is kept in
//! (`aligned`), and marks a cache of a design with an Align that holds them (`align_records`).
//! Without the mark, such a design is evaluated again as it opens; every other one is adopted as
//! before. The frame a Form's support is saved in stays without them, so Forms build as they did.
