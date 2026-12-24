//! A feature's `loose_face_picks`, saved only when it has any: the places in `face_names` of the
//! faces an Offset Surface or an Edit Face was given by a pick a little off them, so the name is
//! that of the face nearest the pick (#37147). When such a name finds no face any more, the feature
//! takes the face nearest the pick and says so, where a pick on its face asks to be made again.
//!
//! An older design has none and needs no transformation: such a pick was saved without a name, and
//! goes on taking the face nearest it. The last release opens a design that has them with its
//! notice that a newer SolidCraft saved it, keeps the field, and asks for the pick to be made again
//! when its name is gone.
