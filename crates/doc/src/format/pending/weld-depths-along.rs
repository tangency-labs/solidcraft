//! Save the depths a partial penetration butt weld has at places along its joint: `depths`, a list of
//! `at` (mm from the weld's start) and `depth` (mm), straight from one place to the next. A weld of one
//! depth saves none, and older designs have none: their depth stays the size `s`. The last release warns
//! about the newer format and preserves the weld data it cannot read when saving.
