//! Nothing new is saved: skipping the unmatched copies of a patterned fillet or chamfer is taken
//! out again (#27935). This file stays because designs saved by a build that had it name it in
//! `format_pending`. No JSON rewrite is needed. The last release warns about the newer format,
//! opens what it can read and preserves what it cannot read.
