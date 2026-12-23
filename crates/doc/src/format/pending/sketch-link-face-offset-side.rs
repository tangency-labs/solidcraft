//! An offset-curve sketch link (`{"type": "face_offset", ...}`, #22414) can save `"side"`:
//! `{"side": "left", "at": [x, y, z]}` (or `"right"`), the side of the sketch curve it is offset
//! from that the link's face point `at` was on when it was picked (before any `flip`), seen along
//! the curve with the normal of the face's surface pointing up, and that face point. The offset
//! stays on that side when the curve moves past `at` (#37146). It is left out from an edge (whose
//! offset always goes into the face), and where `at` is on the left of some pieces of the curve
//! and on the right of others. An older design has no `side`: the side `at` is on now decides, as
//! it did, until the sketch is edited, which saves the side the offset is on then. Nothing is
//! rewritten. The last release warns about the newer format number, does not read `side`, picks
//! the side from `at` as before, and keeps `side` as it was when it saves: once the link's `at` is
//! not the one in `side`, `side` no longer counts.
