//! A Move can save its From and To references in `point_to_point`. Without them the
//! translation stays as authored. The last release opens a newer design with a warning,
//! uses the captured translation and preserves the fields it cannot read on save.
//! Each pick can retain its occurrence owner. A changed fallback conflicts with
//! the captured offset and needs an explicit choice when opened in this version.
//! A fixed point (`"type": "point"`) is in the frame of the first body the Move moves, so it goes
//! along with that body's part. A corner that its edges do not name, such as a cone's tip, is saved
//! as one. `placement` lists the occurrence ids, from the design down, of the
//! placement the picks were made in: the moved body's part, or for a copy the part it is made in.
//! It is left out for the first placement.
//! `copied` says for a copy which of the Move's `bodies`, counted from 0, From and To are on
//! (`null` for neither). Such a pick is read where `copy_frames` took that body from, not where the
//! body's part is now. It is left out where neither is on a copied body.
