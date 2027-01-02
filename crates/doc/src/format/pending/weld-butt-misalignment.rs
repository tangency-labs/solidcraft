//! A saved groove weld notice (`WeldNote`) for butt-weld linear misalignment can carry an optional
//! `high_low` field (`by`, `thickness`, and `tube`) alongside its `text`, so Weld Check grades from
//! the exact model numbers instead of parsing rounded text (#46543). Notes without `high_low`
//! serialize identically to before. Older saved beads have no `high_low` and need no migration step:
//! their misalignment notices continue to grade through the text-parsing fallback until rebuilt.
//!
//! The last release (v0.80.0) opens a design saved with this field with the newer-format warning and
//! reads all welds cleanly (the weld records themselves are unchanged). In its saved bead cache,
//! `WeldNote`, `WeldNotice` and `BeadRecord` do not forbid unknown fields, so v0.80.0 deserializes
//! the saved bead and its `WeldNote` by ignoring `high_low`, keeps `text` and `warning`, and grades
//! the saved notice using its text parser until rebuilt. Re-saving the design in v0.80.0 drops
//! `high_low` from the cached bead until a newer build rebuilds the weld.
