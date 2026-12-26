//! A Finger Joint may save `"body_features"`: upstream feature ids whose live bodies are joined
//! together with any explicit `"bodies"`, tracked across rebuilds as their body counts change,
//! and `"features_first": true` when a feature pick was selected before explicit bodies so its
//! first live body stays the anchor plate. Only a Finger Joint given feature picks saves them;
//! designs saved before them have neither and keep joining only `"bodies"`. The last release
//! opens a design that has them with a warning about the newer format number, keeps the fields
//! it doesn't read, and joins only `"bodies"`.
