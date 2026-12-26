//! Features may save an optional `suppress_expr` expression that drives `suppressed`
//! from design parameters (`<= 0` suppresses, `> 0` keeps active). Older designs
//! have no `suppress_expr` (`None`) and keep manual suppression only. The last
//! release opens a design with `suppress_expr` with a warning and preserves what it
//! cannot read (`crates/doc/src/newer_file.rs`).
