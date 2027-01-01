//! The `name_kept_by` of a Split Body by several sketch curves that do not join (#28993) can have a
//! second entry, the place of the piece beside the face name that finds it:
//! `[[id, "F1:-x"], [id, "piece:1"]]`. Older designs have no such split, so no step is needed. The last
//! release refuses curves that do not join.
