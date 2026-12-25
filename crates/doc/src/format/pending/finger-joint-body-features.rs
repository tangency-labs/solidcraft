//! A Finger Joint may save `"body_features"`: upstream feature ids whose live bodies are joined
//! together with any explicit `"bodies"`, tracked across rebuilds as their body counts change.
//! Only a Finger Joint given feature picks saves it; designs saved before it have none and keep
//! joining only `"bodies"`. The last release opens a design that has it with a warning about the
//! newer format number, keeps the field it doesn't read, and joins only `"bodies"`.
