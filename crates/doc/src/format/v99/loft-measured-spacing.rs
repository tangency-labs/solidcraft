//! A Loft or Surface Loft made since #33625 spaces its sections by points on them, so where the
//! loft lies no longer changes its shape, and is saved with `measured_spacing`. A loft without the
//! field, so every one the last release saved, keeps the spacing it was made with (the distances
//! between its sections' homogeneous control points): through three or more sections with arcs,
//! ellipses or conics the other spacing makes a slightly different shape, and a design saved before
//! would open with its saved body kept and its edits not reaching it. Every edit
//! keeps the spacing, of its sections and rails too; a loft made again has the field. Older
//! designs need no step: the field missing says it. The last release opens a design with this
//! change with a warning about the newer format, keeps the field it cannot read when saving, and
//! builds such a loft with the old spacing.
