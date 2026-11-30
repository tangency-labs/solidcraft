//! The sheet_perforate_bends feature: cuts along bends of a sheet metal part. It saves the bends
//! by the persistent names of their inside faces, whose feature ids follow copies, and how they are
//! perforated as a `style` with its own length expressions. One style is written, `slots`: a
//! row of slots along each bend, and a relief at either end unless `reliefs` is false. A missing
//! `relief_depth` follows the entry radius, and missing `ends` are rounded.
//!
//! The cuts themselves are never saved: each build lays them out along the bends.
//!
//! Older designs have no such feature and need no rewrite. The last release opens a design that
//! has one with a warning and keeps the feature it cannot read.
