//! A `sheet.perforate` feature can keep `cut`: `"model"` when its holes are cut into the solid too,
//! each one that lies on a flat panel clear of every bend (#732), else `"annotate"`, as no `cut`
//! says: the holes are in the flat pattern, its DXF and the measured mass only.
//!
//! An older design is not rewritten: without `cut` a field stays in the flat pattern only, as
//! before. The last release opens a design that has it with a warning about the newer format,
//! builds the field in the flat pattern only, and keeps what it cannot read.
