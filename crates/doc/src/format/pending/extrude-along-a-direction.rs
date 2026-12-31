//! An extrude can run along a line at an angle to its sketch (#3764): `extent.along`, a unitless
//! vector or the reference to an edge, a sketch line or an axis, found again on each rebuild.
//! Older designs have none and run square to their sketch, as before. The last release warns
//! about the newer format, keeps the field on save, and builds the extrude square to the sketch.
