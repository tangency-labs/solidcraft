//! Non-coplanar face extrusions save all face sketches before their Extrudes.
//! Each linked profile reads the body before the group, while ordinary Join
//! features preserve editable operations and participant scope.
//! Older designs retain their recorded feature order. The last release opens
//! newer designs with a warning and keeps anything it cannot read.
