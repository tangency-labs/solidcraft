//! Offset Faces that picks every piece of a face split into pieces (the strips a pattern of cuts
//! leaves on a round side) now saves the face's own name for those picks, not each piece's name,
//! and a rebuild offsets every piece the face has then (#29170): a pattern count that changes no
//! longer leaves picks of strips that are gone or renamed. Nothing is rewritten: a design saved
//! before this keeps its piece names and rebuilds as before. The last release warns about the
//! newer format number, opens what it can read and keeps the rest; it reads such a face's own
//! name as a pick of one piece, so that Offset Faces asks for its faces to be picked again.
