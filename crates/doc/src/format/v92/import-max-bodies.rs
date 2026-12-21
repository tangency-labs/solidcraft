//! An import's saved records part (`*.records`) may now hold up to 100,000 placed bodies
//! (`MAX_BODIES`, raised from 10,000 in #32276) to match the STEP walk limit (`MAX_VISITS`) and
//! the design placement limit (`MAX_PLACEMENTS`). Older designs need no rewrite. The last release
//! opens a design saved by this build with a warning about its newer format number; any import
//! records part exceeding its 10,000-body cap is kept intact as a newer-file feature.
