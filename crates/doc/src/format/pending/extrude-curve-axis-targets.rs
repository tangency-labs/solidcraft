//! Extrude To / From Object (including the second side) can save vertices, edges, sketch
//! curves and axes in the existing `to_ref`, `from_ref` and `to2_ref` fields. The matching
//! point field retains the picked side for a curve crossing the profile plane. These
//! references are resolved on every rebuild, so the extent follows the target geometry.
//! Older designs without these references keep their existing point/face/plane behaviour;
//! no migration or default change is needed. The last release warns about the newer format,
//! opens what it understands and preserves the unread data when saving.
