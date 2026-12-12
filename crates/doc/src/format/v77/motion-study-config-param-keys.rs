//! A motion study may optionally store step-keyed configuration switches and parameter overrides
//! on `MotionStudy`:
//! - `configs`: `[{step, config}]`, omitted when empty.
//! - `params`: `[{step, name, value}]`, omitted when empty.
//!
//! Older designs lack these fields, default both to empty, and need no migration step.
//!
//! The previous release warns about the newer format, opens the design, and ignores keyed
//! configuration/parameter changes during motion playback; saving there drops those fields.
