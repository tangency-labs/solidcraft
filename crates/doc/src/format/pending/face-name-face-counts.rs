//! A feature saves `face_name_face_counts` beside `face_names`: for each face name in turn, how
//! many faces of its body were named after the feature's stem (`F2:face:41` -> faces named
//! `F2:...`) when the name was saved, trailing zeros trimmed. A later lookup compares that count
//! to tell whether the feature's faces were renumbered since the name was saved: only then may
//! the saved pick move a numbered face; while the count is the same, the number keeps its face
//! and a pick that moved onto another face is reported unverified. An older design has no counts,
//! so a lookup falls back to the saved pick as it always did. The last release opens a design
//! saved by this build with a warning about its newer format number, ignores the counts and keeps
//! them, as it keeps the fields it does not know.
