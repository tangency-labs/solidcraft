//! A Surface Match made since #36287 leaves the body's other faces in it, sewn to the rebuilt one,
//! and saves `keep_other_faces`. Of several faces on one plane or one cylinder it rebuilds the
//! picked one. A match without the field, so every one the last release saved, still gives the
//! rebuilt face alone, of several on one surface the first, as it was saved, and says so in its
//! warning: with the others kept, a feature made on the match could be refused (an Edit Face that
//! moved a side another face then shares) or come out differently (a Thicken takes the whole body).
//! An edit keeps the field as it is, `timeline.redefine` (also the OK of the Match Surface window)
//! as well as `timeline.edit`, unless it gives `keep_other_faces`.
//! Older designs need no step: the field missing says it. The last release opens a design with this
//! change with a warning about the newer format, gives the rebuilt face alone, and keeps the field
//! it cannot read when saving, but not in a copy it pastes.
