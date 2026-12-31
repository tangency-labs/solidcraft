//! A Split Body by a plane trim that keeps every piece saves in `name_kept_by`, after the entry it had, on which
//! sides of the planes the piece is that kept the body's name (#45528), in the form a picked piece has (#45358):
//!
//! - its side of each plane, `[1, "sides:+-"]`;
//! - which way each plane looked, `[1, "looks:100,0,0"]`;
//! - where several pieces are on those sides, up to eight faces of the body that only this one of them has.
//!
//! With `[1, "piece:0"]` alone the piece was known by its place in the list, which changes when the body grows
//! past another plane. Now only a piece on those sides has the name. Where several are and the faces don't tell
//! one of them, it is the one of the first entry if that is among them, and else the first of them. Where no piece
//! is on those sides or has any of the faces, and while a plane looks the other way than it is saved, the first
//! entry decides alone.
//!
//! An older design has the first entry alone. It opens with the names it was saved with, and the sides of the
//! piece that has the name are stored before the design is first edited, so no step is needed. The last release
//! opens a design that has these entries with a warning about the newer format. It reads the first entry only, and
//! names the pieces by it as before.
