//! A single drawing dimension can carry a tolerance or ISO 286 fit code (`tolerance`, #26390):
//! `{plus, minus}` deviations, `{upper, lower}` limits (saved in internal model millimetres, or
//! radians for an angle), or `{fit: "H7"}`. Older drawings have none (`None`, no tolerance).
//! The last release has no `tolerance` field on a dimension: it warns about the newer format number,
//! opens the rest of the drawing and keeps the dimension's tolerance as it was.
