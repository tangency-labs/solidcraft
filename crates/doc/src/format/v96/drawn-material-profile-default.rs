//! A solid feature made without picking profiles, from a sketch with a loop inside another (a
//! hole) or a gap that crossing loops close off, saves `{"type": "drawn_material"}` instead of
//! the curve ids of the profiles it took, and works its profiles out again from the sketch on
//! every rebuild, so it keeps building after the sketch's outline is drawn again with new curves
//! (#33362). Older designs keep the picks they saved. The last release warns about the newer
//! format number, opens the design and keeps a feature with such a pick as a feature it can't
//! read.
