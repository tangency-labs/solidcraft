//! A STEP import's product tree (`FeatureKind::Import`'s `components`) may store the name of the
//! occurrence that places each product in its parent (`StepNode.occurrence`: the name of the
//! file's assembly usage, else its id, such as a board's reference designator `R1`). An older
//! design has no such field and keeps its tree and its occurrences' names as they were; a design
//! with it opens in the last release with a warning about the newer format number and keeps what
//! it can read.
