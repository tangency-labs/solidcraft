//! A Surface Loft made since #38790 and #39427 always cuts the last of two equally long curves where
//! an open section has fewer than another, so moving it, or one of its connectors, by a hair no
//! longer gives another surface, and is saved with `steady_halves`. A loft without the field, so
//! every one the last release saved, keeps cutting the one the rounding of their lengths chooses:
//! the other cut can make another shape, and a design saved before would open with its saved body
//! kept and its edits not reaching it. Every edit keeps the field as it is; a loft made again has it.
//! Older designs need no step: the field missing says it. The last release opens a design with this
//! change with a warning about the newer format, keeps the field it cannot read when saving, and
//! cuts such a loft by the rounding.
