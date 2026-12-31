//! Frame Member can now store a custom cross-section imported from an external DXF or SolidCraft
//! design/part file (`MemberProfile::Custom` with `"source": "custom"`, carrying embedded exact
//! `Region2` geometry, its label, and optional `origin` provenance metadata). Older designs need
//! no rewrite: they hold only `library` and `sketch` member profiles, which keep their exact
//! meaning. The last release opens a design saved by this build with a warning about its newer
//! format number; it cannot read the new `"custom"` profile variant, so it keeps the feature data
//! intact as a newer-file entry.
//!
//! A Frame Member made by this build also saves `section_whole_sides: true`: its section makes
//! one wall of each smooth run of free-form segments (splines, ellipses meeting tangent), as
//! `solid.extrude` does. One saved without it, every older design, keeps a face per segment, so
//! the faces its later features picked keep their names; no step is needed. The last release
//! ignores the field and builds such a member with a face per segment.
