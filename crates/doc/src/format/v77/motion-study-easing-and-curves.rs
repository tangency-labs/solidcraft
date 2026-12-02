//! A motion study key may store per-segment interpolation curves on `StudyKey` alongside `points`:
//! - `easings`: `[StudyEasing, ...]` (`linear`, `ease_in`, `ease_out`, `ease_in_out`, `step`), parallel
//!   to segments `points[i]..=points[i + 1]`, omitted when all segments are `linear`.
//! - `curves`: `[expr | null, ...]` continuous formula segments evaluated with local `step` and
//!   normalized `t` (`0..=1`) plus design parameters, omitted when no segment uses a formula.
//!
//! Older designs lack these fields, default both to empty (linear interpolation), and need no
//! migration step.
//!
//! The previous release warns about the newer format, opens the design, and interpolates linearly
//! without evaluating easing or curve formulas; saving there drops those fields.
