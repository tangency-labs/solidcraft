//! A weld's settings may save `expressions`: the expressions its size, span, density, overlap,
//! root gap, root face, root radius and pass height fields were given that name a parameter, by field (`size.a`, `other_side.size.a`, `spans.pitch_mm`, …,
//! #24180 W35). The fields keep their numbers as before, and the weld follows the parameters by
//! evaluating the expressions again. It is left out of the file while empty, so older designs have
//! none and read as before; nothing is rewritten. The last release opens such a design with a
//! warning about the newer format number and keeps what it cannot read
//! (`crates/doc/src/newer_file.rs`); its welds keep the numbers saved.
