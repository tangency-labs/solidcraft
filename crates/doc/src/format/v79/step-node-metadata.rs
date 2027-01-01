//! A STEP import's product tree (`FeatureKind::Import`'s `components`) may store each product's
//! metadata (`StepNode.metadata`: part number, description, revision, material, finish and free
//! properties). An older design has no such field and keeps its tree as it was; a design with it
//! opens in the last release with a warning about the newer format number and keeps what it can
//! read.
