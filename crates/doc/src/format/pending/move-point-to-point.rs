//! A Move can save its From and To references in `point_to_point`. Without them the
//! translation stays as authored. The last release opens a newer design with a warning,
//! uses the captured translation and preserves the fields it cannot read on save.
//! Each pick can retain its occurrence owner. A changed fallback conflicts with
//! the captured offset and needs an explicit choice when opened in this version.
