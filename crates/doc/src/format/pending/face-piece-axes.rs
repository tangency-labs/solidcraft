//! A feature whose faces fall into pieces only a number tells apart (`F8:top#2`) saves
//! `piece_axes`: for each such name a feature refers to, the directions its pieces are counted
//! along and the way up to three flat faces of the body pointed then (#38805). The numbers then
//! stay when a dimension makes the pieces spread further along another axis. An older design has
//! none and needs no step: as it opens, the directions are read from the numbers its pieces have,
//! so every reference keeps its piece. The last release warns about the newer format number, keeps
//! the field and numbers the pieces along the axis they spread furthest along, as it always did.
