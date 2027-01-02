//! An Unstitch of a whole body saves, for every face a piece was made from, the face's name and the name
//! the piece got (`pieces_by_face` of a feature, #46046), so a piece keeps its name when a feature
//! before the Unstitch is switched off. A design saved before has none: its pieces are counted, as they
//! were, until the first edit here stores it.
//!
//! The last release warns about the newer format number, opens the design with the names it was saved
//! with (`body_names` holds them as before) and keeps the new field. It counts the pieces: switching a
//! feature off there moves the later ones up a name, as it always did. This build sees that by the
//! names stored, drops the list and counts as well until its next edit.
