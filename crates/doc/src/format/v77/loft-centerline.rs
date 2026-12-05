//! A solid loft (`Loft`) takes a `centerline`: one `{sketch, curves}` chain of lines and arcs, as
//! a guide rail is saved. The loft follows it between its sections like a sweep along its path.
//! It defaults to none, so older designs read unchanged. The last release opens a design that
//! has one with a warning about the newer format, and keeps the field it cannot read.
