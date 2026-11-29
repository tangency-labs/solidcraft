//! A weld's settings may save `easter_egg: true` (fillet, butt, edge and tack welds, with no
//! `process`): "I know a guy" typed in the weld panel's process field, drawn as the booger weld and
//! named in the symbol's tail. It is left out of the file while false, so older designs have none
//! and read as before; nothing is rewritten. The last release opens such a design with a warning
//! about the newer format number and keeps what it cannot read (`crates/doc/src/newer_file.rs`).
