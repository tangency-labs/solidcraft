//! `Feature::edge_features` and `Feature::edge_filter` let `Fillet` and `Chamfer` pick upstream
//! features dynamically so their edges track count and topology changes (such as patterned holes,
//! bosses, or cuts) on every rebuild. Older designs omit these fields and default to an empty list
//! and `all`. Older builds warn about the newer format number and ignore the unknown fields.
