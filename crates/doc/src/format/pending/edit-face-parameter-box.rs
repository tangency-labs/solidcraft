//! An Edit Face saves the parameter box of its face's surface when the edit was made, `domain` in
//! `made_on`: `[[u0, u1], [v0, v1]]`. scx turns a face over (Reverse Normal, Stitch) by running its
//! surface the other way along one direction, which negates that direction's interval and renumbers
//! the control points, so the box tells a face an earlier feature turned over since, and the edit is
//! refused with the words it had on solidcore, not made at another point (behaviour decision 205).
//!
//! An older design has no box: its edits are followed as before, by the face's sense alone, until
//! they are made again. The last release warns about the newer format number, opens what it can read
//! and keeps the rest: it ignores the box, and tells a turned face by its sense.
