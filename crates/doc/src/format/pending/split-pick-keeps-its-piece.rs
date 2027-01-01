//! A Split Body by one or more planes whose piece is picked by a point (`keep_name_at`, or the `at` of the one
//! piece it keeps) saves in `name_kept_by` which piece was at the point when it was picked (#45358), in this
//! order:
//!
//! - what it had saved without a point, if anything;
//! - `[1, "picked"]`;
//! - its side of the plane, `[1, "piece:0"]` where the normal points and `[1, "piece:1"]` behind, or in a plane
//!   trim its side of each plane, `[1, "sides:+-"]`;
//! - which way each plane looked, in hundredths of its normal in the frame of the body:
//!   `[1, "looks:100,0,0"]`;
//! - where several pieces are on that side, up to eight faces of the body that only this one of them has:
//!   `[1, "F1:+x"]`.
//!
//! That piece is the picked one on every later rebuild, wherever the point lies by then: in it, in another
//! piece, or in none, which fails only where no piece is saved. Where its side is in several pieces by then and
//! the faces don't tell one of them, it is the one of them at the point, and else the first of them, one with any
//! of the faces before the others. (Where the split keeps one piece, it fails then if the point is in none.)
//!
//! While a plane looks the other way than it is saved, and where the piece is gone (none is on that side, or none
//! there has any of the faces), the point decides among all pieces, and the split fails where it is in none. What
//! is saved stays then. When the point is taken away, what is before the `picked` entry holds again.
//!
//! A split by a face (other than by its plane, `tool_plane`), a surface, a solid or sketch curves (other than one
//! line continued past the body) saves nothing of its point: the point decides on every rebuild, as before.
//!
//! An older design doesn't have the `picked` entry: its point decides, as in the build that saved it, and the
//! piece is stored before the design is first edited, so no step is needed. The last release opens a design that
//! has the entry with a warning about the newer format, and there the point decides on every rebuild.
