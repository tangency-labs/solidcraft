//! A text parameter can save `built: true` (#26038): its `text` is then a words expression built
//! from parameters (`'STRIP-' + number(k, 0)`), and the parameter reads what that expression comes
//! to now. Older designs have no flag and need no step: every text parameter in them stays a text
//! as typed. The last release opens a design saved with this change with a warning about the
//! newer format (`crates/doc/src/newer_file.rs`); it does not read the flag, so it shows such a
//! parameter's expression as its literal text. A save by it keeps the flag: the field it doesn't
//! know goes back into the file as it came (`restore`), unless the design changed around it there,
//! which the save's reply names (`not_kept`).
