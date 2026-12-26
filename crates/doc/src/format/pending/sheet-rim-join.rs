//! New untapered joins from a linked face save `sheet_rim_join: true` (#4713). A pull on
//! a free sheet edge can then extend the panel and its flat pattern. Without the flag,
//! the join keeps the former solid geometry and cap names that later features reference.
//! The last release warns about the newer format, uses its existing join and keeps the
//! unknown field when saving.
