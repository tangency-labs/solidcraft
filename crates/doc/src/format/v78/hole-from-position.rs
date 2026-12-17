//! Hole features may store `from_position: true`, measuring tool depths from the given point.
//! A free position is authored in the feature's component frame (`position_in_component`).
//! An older design has neither field and keeps its picked face start. The last release opens a
//! newer design with a warning and preserves what it cannot read (see `crate::newer_file`).
