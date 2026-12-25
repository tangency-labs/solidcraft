//! An Endplate Connector can cut off the parts of its plates that have nothing underneath at any
//! end: `trim_unsupported` on a `frame_end_plate` feature, saved only when on. Only the setting is
//! saved; the cut is worked out from the model. Older designs have none and need no migration:
//! their plates stay whole. The last release warns about the newer format and builds the plates
//! whole.
